use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use serde_json::Value;

use super::channel::{Call, Desk, Replied, Reply, Stamp, parse_reply, request_line};
use super::commands_tests::state_scratch;
use super::exercise::{
    Ended, Exercise, Scene, USAGE, check, clean, end_record, end_status, fill, in_host_time,
    last_start, named_below, open_record, opening, preceding, preceding_in, record_name,
    serial_held, start_reading, start_record, started, tenure_record,
};
use super::inputs::Base;
use super::ledger::{Book, Header, LEDGER, Ledger};
use super::ops::{Local, Op, Ops, Outcome, Request};
use super::owner::{Opened, Shape, Storages, clean_stop, open, stop};
use super::owner_tests::Scratch;
use super::pattern::{DEFAULT_KEYS, Fate};
use super::rules::{Arm, Event, Opening, Peer, filled, unjudged};
use super::rules_tests::{KEYS, SEED, STALE, classes, pattern};
use super::sim::Sim;
use super::state;
use crate::storage::device::sim::QuiesceMode;
use crate::storage::test_platform::TestPlatform;

const BOOT: &str = "boot-a";
const STEP_US: u64 = 1_000;
const CHECK_US: u64 = 500_000;

/// Each send reads the shared `clock` as its other holders left it. Each receipt advances `clock` by `CHECK_US` and then reads it.
fn at_a_send_then_at_its_receipt(clock: Rc<Cell<u64>>) -> impl FnMut() -> Option<u64> {
    let mut sending = false;
    move || {
        sending = !sending;
        if !sending {
            clock.set(clock.get() + CHECK_US);
        }
        Some(clock.get())
    }
}

pub(crate) fn shape() -> Shape {
    Shape {
        bytes: 64 << 20,
        keys: 2 * KEYS,
        classes: classes(),
        concurrency: 1,
        record: None,
        cpus: None,
    }
}

pub(crate) fn base(dir: &Path) -> Base {
    Base {
        run: "made-run-1".to_owned(),
        cycle: 4,
        device: "/dev/nvme1n1".into(),
        bytes: shape().bytes,
        state: dir.to_owned(),
        limit_s: 60,
        wc_manifest: "/etc/kestrike/wc.json".into(),
        launch: None,
    }
}

fn beside<'p>(open: &'p Opening, ledger: &'p Ledger) -> Option<Peer<'p>> {
    Some(Peer {
        open,
        ledger,
        base: 1,
    })
}

fn header(base: &Base) -> Header {
    Header::new(&base.run, base.cycle, SEED, KEYS)
}

struct Direct<'d, 't, 's, 'a> {
    desk: Desk,
    ops: &'d mut Local<'t, 's, 'a, Sim<'a>>,
    base: Base,
    next: u64,
    clock: Rc<Cell<u64>>,
    ahead: Option<u64>,
}

impl Call for Direct<'_, '_, '_, '_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let id = self.next;
        self.next += 1;
        let line = request_line(id, &self.base.run, self.base.cycle, request);
        let mut ended = Vec::new();
        let reply = match self.desk.request(line.trim_end(), self.ops)? {
            Some(reply) => reply,
            None => loop {
                self.ops.step(&mut ended);
                if let Some((_, outcome)) = ended.pop() {
                    let verified = self.ops.verified.take();
                    self.clock.set(self.clock.get() + STEP_US);
                    let stamp = Stamp {
                        at_us: self.clock.get() + self.ahead.unwrap_or(0),
                        host_time: self.ahead.is_none(),
                    };
                    break self.desk.ended(outcome, verified, Some(stamp));
                }
            },
        };
        parse_reply(reply.trim_end(), id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Clean,
    Dropped,
}

struct Cycle {
    scratch: Scratch,
    base: Base,
    clock: Rc<Cell<u64>>,
    ahead: Cell<(Option<u64>, Option<u64>)>,
    pattern: super::pattern::Pattern,
    _quiet: Option<super::binding::Quiet>,
}

impl Cycle {
    fn new() -> Self {
        Self::under(Scratch::new())
    }

    fn under(scratch: Scratch) -> Self {
        Self {
            _quiet: Some(super::binding::spawn_quiet()),
            ..Self::made(scratch)
        }
    }

    fn beside() -> Self {
        Self::made(Scratch::new())
    }

    fn made(scratch: Scratch) -> Self {
        let base = base(scratch.path());
        let line = super::record::identity(&base, super::sim::SERIAL, "nvme1n1");
        state::publish(
            &scratch.anchored(),
            super::record::IDENTITY,
            line.as_bytes(),
        )
        .unwrap();
        Self {
            scratch,
            base,
            clock: Rc::new(Cell::new(1_000_000)),
            ahead: Cell::new((None, None)),
            pattern: pattern(),
            _quiet: None,
        }
    }

    fn based(base: u64) -> Self {
        Self {
            pattern: pattern().starting_at(base).unwrap(),
            ..Self::beside()
        }
    }

    fn dir(&self) -> &Path {
        self.scratch.path()
    }

    fn held(&self) -> std::path::PathBuf {
        self.scratch.anchored()
    }

    fn publish(&self, kind: &str, ordinal: u64, line: &str) {
        let held = self.held();
        if kind == "open" {
            let entry = tenure_record(&self.base, ordinal);
            state::publish(&held, &record_name("tenure", ordinal), entry.as_bytes()).unwrap();
        }
        state::publish(&held, &record_name(kind, ordinal), line.as_bytes()).unwrap();
    }

    fn tenure<'a, T>(
        &self,
        rig: &mut Sim<'a>,
        end: End,
        body: impl FnOnce(Option<&mut dyn Call>) -> T,
    ) -> (Opening, T) {
        let (dir, shape) = (self.dir(), shape());
        let ordinal = last_start(dir).unwrap() + 1;
        let (start_ahead, owner_ahead) = self.ahead.get();
        let clocks = (self.clock.get() + start_ahead.unwrap_or(0), None, None);
        let line = start_record(&self.base, ordinal, BOOT, clocks, start_ahead.is_none());
        self.publish("start", ordinal, &line);
        let storages = Storages::default();
        let (record, tenure) = open(rig, dir, &shape, &storages, &mut || Ok(()));
        self.publish("open", ordinal, &open_record(&self.base, ordinal, &record));
        let (noted, _) = opening(dir, ordinal, &self.base).unwrap().unwrap();
        let Some(mut tenure) = tenure else {
            self.publish(
                "end",
                ordinal,
                &end_record(&self.base, ordinal, Ended::Failed),
            );
            return (noted, body(None));
        };
        let desk = Desk::new(&self.base.run, self.base.cycle, tenure.volume().session());
        let mut ops = Local::new(rig, &mut tenure, SEED, &shape.classes).unwrap();
        ops.keep_hits = true;
        let mut direct = Direct {
            desk,
            ops: &mut ops,
            base: self.base.clone(),
            next: 0,
            clock: Rc::clone(&self.clock),
            ahead: owner_ahead,
        };
        let out = body(Some(&mut direct));
        drop(ops);
        match end {
            End::Clean => {
                clean_stop(rig, tenure, &mut || Ok(())).unwrap();
                self.publish(
                    "end",
                    ordinal,
                    &end_record(&self.base, ordinal, Ended::Clean),
                );
            }
            End::Dropped => stop(rig, tenure).unwrap(),
        }
        (noted, out)
    }

    fn filled(&self, rig: &mut Sim<'_>, end: End) -> Opening {
        let (opening, filled) = self.tenure(rig, end, |call| {
            fill(
                call.unwrap(),
                self.dir(),
                (&header(&self.base), self.session()),
                &self.pattern,
            )
        });
        filled.unwrap();
        opening
    }

    fn noted(&self) -> Opening {
        let last = last_start(self.dir()).unwrap();
        opening(self.dir(), last, &self.base).unwrap().unwrap().0
    }

    fn session(&self) -> u64 {
        self.noted().session.unwrap()
    }

    fn ledger(&self) -> (Ledger, Book) {
        Book::open(self.dir(), &header(&self.base))
            .unwrap()
            .unwrap()
    }

    fn checked<'a>(
        &self,
        rig: &mut Sim<'a>,
        event: Event,
        peer: Option<(&Opening, &Ledger)>,
        plant: impl FnOnce(&mut dyn Call) -> Box<dyn Call + '_>,
    ) -> (Opening, Result<Value, String>) {
        self.tenure(rig, End::Clean, |call| match call.map(plant) {
            Some(mut planted) => self.judged(event, peer, Some(&mut *planted)),
            None => self.judged(event, peer, None),
        })
    }

    /// `check_here` reuses `call` so two `Event::Plain` checks can share a tenure.
    fn check_here(&self, call: &mut dyn Call) -> Result<Value, String> {
        self.judged(Event::Plain, None, Some(call))
    }

    fn judged_under(&self, event: Event, arm: Arm) -> Result<Value, String> {
        let pattern = self.pattern.clone();
        let dir = self.dir();
        let last = last_start(dir).unwrap();
        let noted = self.noted();
        let scene = Scene {
            pattern: &pattern,
            open: &noted,
            clean: clean(dir, last, &noted, &self.base).unwrap(),
            event,
            peer: None,
            start_us: None,
        };
        let (ledger, mut book) = self.ledger();
        let held = (ledger, &mut book);
        super::exercise::judged_under(&scene, None, held, None, &mut || None, arm)
            .map(|(result, ..)| result)
    }

    fn judged(
        &self,
        event: Event,
        peer: Option<(&Opening, &Ledger)>,
        call: Option<&mut dyn Call>,
    ) -> Result<Value, String> {
        let mut now = at_a_send_then_at_its_receipt(Rc::clone(&self.clock));
        self.judged_by(event, peer, call, &mut now)
    }

    fn judged_by(
        &self,
        event: Event,
        peer: Option<(&Opening, &Ledger)>,
        call: Option<&mut dyn Call>,
        now: &mut dyn FnMut() -> Option<u64>,
    ) -> Result<Value, String> {
        let pattern = self.pattern.clone();
        let dir = self.dir();
        let last = last_start(dir).unwrap();
        let noted = self.noted();
        let start = started(dir, last, &self.base).unwrap();
        let scene = Scene {
            pattern: &pattern,
            open: &noted,
            clean: clean(dir, last, &noted, &self.base).unwrap(),
            event,
            peer: peer.and_then(|(open, ledger)| beside(open, ledger)),
            start_us: start_reading(&start, Some(BOOT), true),
        };
        let (ledger, mut book) = self.ledger();
        check(&scene, (ledger, &mut book), call, now)
    }
}

fn plain(call: &mut dyn Call) -> Box<dyn Call + '_> {
    Box::new(Relay(call))
}

struct Relay<'c>(&'c mut dyn Call);

impl Call for Relay<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.0.call(request)
    }
}

struct Planted<'c, F: FnMut(&Request, &mut Reply)> {
    inner: &'c mut dyn Call,
    plant: F,
}

impl<F: FnMut(&Request, &mut Reply)> Call for Planted<'_, F> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.inner.call(request)?;
        (self.plant)(&request, &mut reply);
        Ok(reply)
    }
}

fn rig<'a>(arena: &'a crate::storage::BufferArena<TestPlatform>) -> Sim<'a> {
    Sim::new(arena, shape().bytes)
}

fn key_of(fate: Fate) -> u64 {
    let pattern = pattern();
    (0..KEYS).find(|&key| pattern.fate(key) == fate).unwrap()
}

fn verdict(result: &Result<Value, String>) -> (bool, String) {
    let value = result.as_ref().unwrap();
    (
        value["ok"].as_bool().unwrap(),
        value["reason_code"].as_str().unwrap().to_owned(),
    )
}

type Arena = crate::storage::BufferArena<TestPlatform>;

fn arena() -> Arena {
    shape().arena(TestPlatform::heap(4096))
}

#[test]
fn a_clean_stop_then_check_reads_ok_with_the_opens_code_and_its_first_hit_time() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    let first = cycle.filled(&mut rig, End::Clean);
    assert_eq!((first.open, first.owner_file), (Opened::Cold, false));
    cycle.clock.set(3_000_000);
    let seen = Rc::new(Cell::new((0u64, 0u64)));
    let count = Rc::clone(&seen);
    let (open, result) = cycle.checked(&mut rig, Event::Plain, None, |call| {
        cycle.clock.set(7_500_000);
        Box::new(Planted {
            inner: call,
            plant: move |_: &Request, reply: &mut Reply| match reply.replied {
                Replied::Hit { .. } => count.set((count.get().0 + 1, count.get().1)),
                Replied::Miss => count.set((count.get().0, count.get().1 + 1)),
                _ => {}
            },
        })
    });
    assert_eq!((open.open, open.owner_file), (Opened::Warm, true));
    let pattern = pattern();
    let first = 1;
    let misses_ahead = (0..KEYS)
        .take_while(|&key| pattern.fate(key) == Fate::Invalidated)
        .count() as u64;
    let value = result.unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "ok": true,
            "open": "warm",
            "reason_code": open.reason_code,
            "format_version": crate::storage::recovery::BLOCK_VERSION,
            "first_hit_ms": 4500 + first + misses_ahead * CHECK_US / 1_000,
            "refill_s": null,
        })
    );
    let invalidated = (0..KEYS)
        .filter(|&key| pattern.fate(key) == Fate::Invalidated)
        .count();
    assert_eq!(seen.get(), (KEYS - invalidated as u64, invalidated as u64));
}

fn untimed(call: &mut dyn Call) -> Box<dyn Call + '_> {
    Box::new(Planted {
        inner: call,
        plant: |_: &Request, reply: &mut Reply| {
            if let Replied::Hit { at_us, .. } = &mut reply.replied {
                *at_us = None;
            }
        },
    })
}

#[test]
fn a_hit_with_no_owner_reading_is_judged_by_its_bytes_and_leaves_the_times_null() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let (open, result) = cycle.checked(&mut rig, Event::Plain, None, untimed);
    assert_eq!(open.open, Opened::Warm);
    let value = result.unwrap();
    assert_eq!(
        verdict(&Ok(value.clone())),
        (true, open.reason_code.clone())
    );
    assert!(value["first_hit_ms"].is_null() && value["refill_s"].is_null());

    let key = key_of(Fate::Once);
    let (_, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| {
                if let Replied::Hit { at_us, bytes, .. } = &mut reply.replied {
                    *at_us = None;
                    if request.key == key {
                        bytes[0] ^= 1;
                    }
                }
            },
        })
    });
    assert_eq!(verdict(&result), (false, "check:1".to_owned()));
}

#[test]
fn check_judges_a_hit_by_its_bytes_and_by_the_owner_s_own_verdict_on_it() {
    let key = key_of(Fate::Once);
    for (owner_error, flipped, ok) in [
        (true, false, false),
        (true, true, false),
        (false, true, false),
        (false, false, true),
    ] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        cycle.filled(&mut rig, End::Clean);
        let (open, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
            Box::new(Planted {
                inner: call,
                plant: move |request: &Request, reply: &mut Reply| {
                    if let Replied::Hit {
                        bytes,
                        judged_error,
                        ..
                    } = &mut reply.replied
                    {
                        *judged_error = owner_error;
                        if flipped && request.key == key {
                            bytes[0] ^= 1;
                        }
                    }
                },
            })
        });
        assert_eq!(open.open, Opened::Warm);
        let value = result.unwrap();
        let reason = match ok {
            true => open.reason_code,
            false => "check:1".to_owned(),
        };
        assert_eq!(
            verdict(&Ok(value.clone())),
            (ok, reason),
            "{owner_error} {flipped}"
        );
        assert_eq!(value["first_hit_ms"].is_u64(), !owner_error, "{value}");
    }
}

struct Hitting {
    reads: u64,
    others: u64,
    session: u64,
    versions: Vec<Option<u64>>,
}

impl Call for Hitting {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if request.op != Op::Get {
            self.others += 1;
            return Ok(Reply {
                session: self.session,
                replied: Replied::Acked,
            });
        }
        self.reads += 1;
        let replied = match self.versions[request.key as usize] {
            Some(version) => Replied::Hit {
                version,
                bytes: pattern().content(request.key, version),
                at_us: Some(0),
                judged_error: false,
            },
            None => Replied::Miss,
        };
        Ok(Reply {
            session: self.session,
            replied,
        })
    }
}

#[test]
fn a_refused_return_reads_every_key_where_an_owner_answers_and_a_hit_fails_rule_5() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    superseded_by_a_later_generation(&cycle, &mut rig, End::Clean);
    let (returned, result) = cycle.checked(&mut rig, Event::Return, None, plain);
    assert_eq!(
        (returned.open, returned.reason_code.as_str()),
        (Opened::Refused, STALE)
    );
    assert_eq!(verdict(&result), (true, STALE.to_owned()));
    let pattern = pattern();
    let scene = Scene {
        pattern: &pattern,
        open: &returned,
        clean: true,
        event: Event::Return,
        peer: None,
        start_us: Some(0),
    };
    let (ledger, mut book) = cycle.ledger();
    let absent = check(&scene, (ledger, &mut book), None, &mut || Some(9));
    assert_eq!(verdict(&absent), (true, STALE.to_owned()));
    drop(book);

    let (ledger, mut book) = cycle.ledger();
    let mut owner = Hitting {
        reads: 0,
        others: 0,
        session: 1,
        versions: (0..KEYS).map(|key| filled(&ledger, key)).collect(),
    };
    let lines = ledger.lines.len();
    let answered = check(&scene, (ledger, &mut book), Some(&mut owner), &mut || {
        Some(9)
    });
    assert_eq!(verdict(&answered), (false, "check:5".to_owned()));
    assert_eq!(
        (owner.reads, owner.others),
        (KEYS, 0),
        "reads alone, no refill"
    );
    let value = answered.unwrap();
    assert!(value["first_hit_ms"].is_null() && value["refill_s"].is_null());
    drop(book);
    assert_eq!(cycle.ledger().0.lines.len(), lines);
}

#[test]
fn a_hit_of_other_bytes_or_of_a_stale_version_fails_rule_1() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let (once, twice) = (key_of(Fate::Once), key_of(Fate::Twice));
    let pattern = pattern();
    let stale = pattern.content(twice, 1);
    let unissued = pattern.content(once, 2);
    type Plant = Box<dyn FnMut(&Request, &mut Reply)>;
    let plants: [Plant; 3] = [
        Box::new(move |request, reply| {
            if let (true, Replied::Hit { bytes, .. }) = (request.key == once, &mut reply.replied) {
                bytes[9] ^= 1;
            }
        }),
        Box::new(move |request, reply| {
            if let (true, Replied::Hit { version, bytes, .. }) =
                (request.key == once, &mut reply.replied)
            {
                (*version, *bytes) = (2, unissued.clone());
            }
        }),
        Box::new(move |request, reply| {
            if let (true, Replied::Hit { version, bytes, .. }) =
                (request.key == twice, &mut reply.replied)
            {
                (*version, *bytes) = (1, stale.clone());
            }
        }),
    ];
    for plant in plants {
        let (_, result) = cycle.checked(&mut rig, Event::Plain, None, |call| {
            Box::new(Planted { inner: call, plant })
        });
        assert_eq!(verdict(&result), (false, "check:1".to_owned()));
    }
}

#[test]
fn a_hit_at_an_invalidated_version_fails_rule_2() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let key = key_of(Fate::Invalidated);
    let bytes = pattern().content(key, 1);
    let (_, result) = cycle.checked(&mut rig, Event::Plain, None, |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| {
                if request.key == key {
                    assert_eq!(reply.replied, Replied::Miss);
                    reply.replied = Replied::Hit {
                        version: 1,
                        bytes: bytes.clone(),
                        at_us: Some(0),
                        judged_error: false,
                    };
                }
            },
        })
    });
    assert_eq!(verdict(&result), (false, "check:2".to_owned()));
}

#[test]
fn rule_3_holds_a_clean_stop_to_a_warm_open_and_admits_a_cold_open_behind_a_dropped_tenure() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let media = rig.media.borrow().clone();
    let layout = shape().layout().unwrap();
    let unit = crate::storage::IO_UNIT;
    for byte in &mut rig.media.borrow_mut()[2 * unit..layout.units as usize * unit] {
        *byte ^= 0x5a;
    }
    let (refused, result) = cycle.checked(&mut rig, Event::Plain, None, plain);
    assert_eq!((refused.open, refused.owner_file), (Opened::Cold, true));
    let line = state::read(cycle.dir(), &record_name("open", 2))
        .unwrap()
        .unwrap();
    assert!(line.contains("\"fallback\":\"harness\""), "{line}");
    let value = result.unwrap();
    assert_eq!(
        (value["ok"].as_bool(), value["reason_code"].as_str()),
        (Some(false), Some("check:3"))
    );
    assert!(value["first_hit_ms"].is_null() && value["refill_s"].is_null());

    *rig.media.borrow_mut() = media;
    state::remove(cycle.dir(), state::OWNER).unwrap();
    let (cold, result) = cycle.checked(&mut rig, Event::Plain, None, plain);
    assert_eq!((cold.open, cold.owner_file), (Opened::Cold, false));
    assert_eq!(end_status(cycle.dir(), 2, &cycle.base).unwrap(), Some(0));
    assert_eq!(verdict(&result), (false, "check:3".to_owned()));

    let (dropped, ()) = cycle.tenure(&mut rig, End::Dropped, |_| ());
    assert_eq!(dropped.open, Opened::Warm);
    state::remove(cycle.dir(), state::OWNER).unwrap();
    assert_eq!(end_status(cycle.dir(), 4, &cycle.base).unwrap(), None);
    cycle.clock.set(10_000_000);
    let before = cycle.ledger().0;
    let lines = before.lines.len();
    let (admitted, result) = cycle.checked(&mut rig, Event::Plain, None, |call| {
        cycle.clock.set(12_250_000);
        plain(call)
    });
    assert_eq!((admitted.open, admitted.owner_file), (Opened::Cold, false));
    let value = result.unwrap();
    assert_eq!(
        verdict(&Ok(value.clone())),
        (true, admitted.reason_code.clone())
    );
    let (ledger, _) = cycle.ledger();
    let pattern = pattern();
    let refilled = (0..KEYS)
        .filter(|&key| pattern.fate(key) != Fate::Invalidated)
        .count();
    let (first, last) = (refilled as u64 + 1, 2 * refilled as u64);
    assert_eq!(
        (value["first_hit_ms"].as_u64(), value["refill_s"].as_f64()),
        (
            Some(2250 + first + KEYS * CHECK_US / 1_000),
            Some((2_250_000 + 1_000 * last + (KEYS + refilled as u64) * CHECK_US) as f64 / 1e6)
        )
    );
    assert_eq!(ledger.lines.len(), lines + refilled);
    let appended: Vec<(Op, u64, u64, Option<u64>)> = (ledger.lines[lines..].iter())
        .map(|line| (line.op, line.key, line.version, Some(line.session)))
        .collect();
    let expected: Vec<(Op, u64, u64, Option<u64>)> = (0..KEYS)
        .filter_map(|key| Some((Op::Fill, key, filled(&before, key)?, admitted.session)))
        .collect();
    assert_eq!(appended, expected);
}

#[test]
fn an_act_whose_ledger_line_is_lost_is_unjudged() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    let pattern = pattern();
    let key = key_of(Fate::Invalidated);
    let lost = (pattern.acts().iter())
        .position(|act| (act.op, act.key) == (Op::Invalidate, key))
        .unwrap();
    struct Cut<'c>(&'c mut dyn Call, usize);
    impl Call for Cut<'_> {
        fn call(&mut self, request: Request) -> Result<Reply, String> {
            let reply = self.0.call(request)?;
            self.1 = self.1.checked_sub(1).ok_or("the channel ended")?;
            Ok(reply)
        }
    }
    let (_, cut) = cycle.tenure(&mut rig, End::Clean, |call| {
        let mut cut = Cut(call.unwrap(), lost);
        fill(
            &mut cut,
            cycle.dir(),
            (&header(&cycle.base), cycle.session()),
            &pattern,
        )
    });
    assert_eq!(cut, Err("the channel ended".to_owned()));
    let (ledger, book) = cycle.ledger();
    drop(book);
    assert_eq!(ledger.lines.len(), lost);
    assert_eq!(
        (unjudged(&pattern, &ledger), filled(&ledger, key)),
        (Some(key), Some(1))
    );
    let path = cycle.dir().join(LEDGER);
    let whole = std::fs::read(&path).unwrap();
    let mut torn = whole.clone();
    torn.extend_from_slice(b"{\"seq\":");
    std::fs::write(&path, &torn).unwrap();
    let (_, result) = cycle.checked(&mut rig, Event::Plain, None, |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| {
                if request.key == key {
                    assert_eq!(reply.replied, Replied::Miss);
                }
            },
        })
    });
    assert!(verdict(&result).0);
    assert_eq!(std::fs::read(&path).unwrap(), whole);
}

#[test]
fn replace_wants_a_higher_generation_and_cut_the_ledgers_own() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let (warm, result) = cycle.checked(&mut rig, Event::Cut, None, plain);
    assert_eq!(verdict(&result), (true, warm.reason_code.clone()));
    let (same, result) = cycle.checked(&mut rig, Event::Replace, None, plain);
    assert_eq!(same.open, Opened::Warm);
    assert_eq!(verdict(&result), (false, "check:4".to_owned()));

    let replaced = self::arena();
    let mut replacement = self::rig(&replaced);
    (replacement.generation, replacement.serial) = (4, "vol0replaced".to_owned());
    let (cold, result) = cycle.checked(&mut replacement, Event::Replace, None, plain);
    assert_eq!((cold.open, cold.owner_file), (Opened::Cold, true));
    assert_eq!(cold.generation, Some(4));
    assert_eq!(verdict(&result), (true, cold.reason_code.clone()));
    let (raised, result) = cycle.checked(&mut replacement, Event::Cut, None, plain);
    assert_eq!(raised.open, Opened::Warm);
    assert_eq!(verdict(&result), (true, raised.reason_code.clone()));
    let (dropped, ()) = cycle.tenure(&mut replacement, End::Dropped, |_| ());
    assert_eq!(dropped.open, Opened::Warm);
    state::remove(cycle.dir(), state::OWNER).unwrap();
    replacement.generation = 5;
    let (cold, result) = cycle.checked(&mut replacement, Event::Cut, None, plain);
    assert_eq!((cold.open, cold.generation), (Opened::Cold, Some(5)));
    assert_eq!(verdict(&result), (false, "check:7".to_owned()));
}

#[test]
fn a_refused_open_passes_only_as_a_returned_device_refused_as_superseded() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let (warm, result) = cycle.checked(&mut rig, Event::Return, None, plain);
    assert_eq!(warm.open, Opened::Warm);
    assert_eq!(verdict(&result), (false, "check:5".to_owned()));
    rig.store_refuses = true;
    let (refused, result) = cycle.checked(&mut rig, Event::Plain, None, plain);
    assert_eq!(
        (refused.open, refused.reason_code.as_str()),
        (Opened::Refused, "store")
    );
    assert_eq!(verdict(&result), (false, "check:open".to_owned()));
    assert_eq!(end_status(cycle.dir(), 3, &cycle.base).unwrap(), Some(1));
    let (_, result) = cycle.checked(&mut rig, Event::Return, None, plain);
    assert_eq!(verdict(&result), (false, "check:5".to_owned()));

    rig.store_refuses = false;
    let own = rig.generation;
    rig.generation = own + 1;
    let (newer, ()) = cycle.tenure(&mut rig, End::Clean, |_| ());
    assert_ne!(newer.open, Opened::Refused, "premise: {newer:?}");
    assert_eq!(newer.generation, Some(own + 1), "premise: {newer:?}");
    rig.generation = own;
    let (returned, result) = cycle.checked(&mut rig, Event::Return, None, plain);
    assert_eq!(
        (returned.open, returned.reason_code.as_str()),
        (Opened::Refused, STALE)
    );
    let value = result.unwrap();
    assert_eq!(verdict(&Ok(value.clone())), (true, STALE.to_owned()));
    assert!(value["first_hit_ms"].is_null() && value["refill_s"].is_null());
    assert_eq!(value["order"], "unshown", "{value}");
    let (again, result) = cycle.checked(&mut rig, Event::Plain, None, plain);
    assert_eq!(again.reason_code, STALE);
    let value = result.unwrap();
    assert_eq!(
        verdict(&Ok(value.clone())),
        (false, "check:open".to_owned())
    );
    assert_eq!(value.get("order"), None, "{value}");
}

#[test]
fn a_successor_reads_check_6_while_check_passes_no_takeover_boundary() {
    let former = Cycle::new();
    let (first, second) = (arena(), arena());
    let (mut old, mut new) = (rig(&first), rig(&second));
    new.attempts = 40;
    let before = former.filled(&mut old, End::Clean);
    let (theirs, _) = former.ledger();
    let highest = theirs.lines.iter().map(|line| line.version).max().unwrap();
    let successor = Cycle::based(highest + 1);
    let after = successor.filled(&mut new, End::Clean);
    assert!(after.session > before.session);
    let (own, _) = successor.ledger();
    assert!(own.lines.iter().all(|line| line.version > highest));
    let (_, result) =
        successor.checked(&mut new, Event::Successor, Some((&before, &theirs)), plain);
    assert_eq!(
        verdict(&result),
        (false, "check:6".to_owned()),
        "rule 6 fails without the takeover boundary"
    );
    let repeated = Cycle::beside();
    let mut again = rig(&second);
    again.attempts = 80;
    repeated.filled(&mut again, End::Clean);
    let (_, result) = repeated.checked(
        &mut again,
        Event::Successor,
        Some((&before, &theirs)),
        plain,
    );
    assert_eq!(verdict(&result), (false, "check:6".to_owned()));
    let (_, result) = former.checked(&mut old, Event::Successor, Some((&after, &own)), plain);
    assert_eq!(verdict(&result), (false, "check:6".to_owned()));
    let (_, result) = former.checked(&mut old, Event::Successor, None, plain);
    assert_eq!(verdict(&result), (false, "check:6".to_owned()));
    let twin = Cycle::beside();
    let third = arena();
    let mut same = rig(&third);
    same.attempts = 40;
    twin.filled(&mut same, End::Clean);
    let (theirs, _) = twin.ledger();
    let (_, result) = successor.checked(&mut new, Event::Successor, Some((&after, &theirs)), plain);
    assert_eq!(verdict(&result), (false, "check:6".to_owned()));
}

#[test]
fn fill_ends_where_the_owner_refuses_and_check_where_no_owner_answers() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let (warm, refused) = cycle.tenure(&mut rig, End::Clean, |call| {
        let call = call.unwrap();
        let held = std::fs::read(cycle.dir().join(LEDGER)).unwrap();
        let mut counted = Counted(0);
        let again = fill(
            &mut counted,
            cycle.dir(),
            (&header(&cycle.base), cycle.session()),
            &pattern,
        );
        let once = "the ledger holds acts: a cycle's pattern is written once";
        assert_eq!((again, counted.0), (Err(once.to_owned()), 0));
        assert_eq!(std::fs::read(cycle.dir().join(LEDGER)).unwrap(), held);
        let mut other = cycle.base.clone();
        other.run = "made-run-2".to_owned();
        let another = Book::open(cycle.dir(), &header(&other)).map(drop);
        let form = "the ledger is of another form, run, cycle, seed or key count";
        assert_eq!(another, Err(form.to_owned()));
        assert_eq!(std::fs::read(cycle.dir().join(LEDGER)).unwrap(), held);
        std::fs::remove_file(cycle.dir().join(LEDGER)).unwrap();
        let refused = fill(
            call,
            cycle.dir(),
            (&header(&cycle.base), cycle.session()),
            &pattern,
        );
        let (left, _) = cycle.ledger();
        assert!(left.lines.is_empty(), "a refused act leaves no line");
        std::fs::write(cycle.dir().join(LEDGER), held).unwrap();
        refused
    });
    assert_eq!(warm.open, Opened::Warm);
    assert!(refused.unwrap_err().contains("Refused"));
    let scene = Scene {
        pattern: &pattern,
        open: &warm,
        clean: true,
        event: Event::Plain,
        peer: None,
        start_us: Some(0),
    };
    let (ledger, mut book) = cycle.ledger();
    let unanswered = check(&scene, (ledger, &mut book), None, &mut || Some(9));
    assert_eq!(unanswered, Err("no owner answers".to_owned()));
    let mut foreign = cycle.base.clone();
    foreign.run.push('x');
    assert!(serial_held(cycle.dir(), &foreign).is_err());
    foreign = cycle.base.clone();
    foreign.cycle += 1;
    assert!(serial_held(cycle.dir(), &foreign).is_err());
    foreign = cycle.base.clone();
    foreign.bytes += 4096;
    assert!(serial_held(cycle.dir(), &foreign).is_err());
    foreign = cycle.base.clone();
    foreign.device = "/dev/nvme2n1".into();
    assert_eq!(
        serial_held(cycle.dir(), &foreign).unwrap(),
        super::sim::SERIAL,
        "the same volume under another node"
    );
    assert_eq!(
        serial_held(cycle.dir(), &cycle.base).unwrap(),
        super::sim::SERIAL
    );
    assert!(opening(cycle.dir(), 1, &foreign).unwrap().is_some());
    foreign.run = "made-run-2".to_owned();
    assert!(opening(cycle.dir(), 1, &foreign).is_err());
    assert!(started(cycle.dir(), 1, &foreign).is_err());
}

fn admitted_times(boot: Option<&str>, host_time: bool) -> Value {
    admitted_times_of((None, None), boot, host_time)
}

fn admitted_times_of(
    ahead: (Option<u64>, Option<u64>),
    boot: Option<&str>,
    host_time: bool,
) -> Value {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    dropped_then_admitted(&cycle, &mut rig);
    cycle.ahead.set(ahead);
    let pattern = pattern();
    cycle.clock.set(10_000_000);
    let (_, value) = cycle.tenure(&mut rig, End::Clean, |call| {
        cycle.clock.set(12_250_000);
        let dir = cycle.dir();
        let last = last_start(dir).unwrap();
        let (noted, _) = opening(dir, last, &cycle.base).unwrap().unwrap();
        assert_eq!((noted.open, noted.owner_file), (Opened::Cold, false));
        let start = started(dir, last, &cycle.base).unwrap();
        let scene = Scene {
            pattern: &pattern,
            open: &noted,
            clean: clean(dir, last, &noted, &cycle.base).unwrap(),
            event: Event::Plain,
            peer: None,
            start_us: start_reading(&start, boot, host_time),
        };
        let (ledger, mut book) = cycle.ledger();
        let mut now = at_a_send_then_at_its_receipt(Rc::clone(&cycle.clock));
        check(&scene, (ledger, &mut book), call, &mut now).unwrap()
    });
    assert_eq!(value["ok"].as_bool(), Some(true), "{value}");
    value
}

/// Every reading is after the start, so a null time on a refilled admitted cold open comes from the time base alone.
#[test]
fn a_start_of_another_boot_or_a_reader_outside_the_hosts_time_namespace_gives_null_times() {
    let value = admitted_times(Some(BOOT), true);
    let pattern = pattern();
    let refilled = (0..KEYS)
        .filter(|&key| pattern.fate(key) != Fate::Invalidated)
        .count() as u64;
    let (first, last) = (refilled + 1, 2 * refilled);
    assert_eq!(
        (value["first_hit_ms"].as_u64(), value["refill_s"].as_f64()),
        (
            Some(2250 + first + KEYS * CHECK_US / 1_000),
            Some((2_250_000 + 1_000 * last + (KEYS + refilled) * CHECK_US) as f64 / 1e6)
        ),
        "{value}"
    );
    for (boot, host_time) in [(Some("boot-b"), true), (None, true), (Some(BOOT), false)] {
        let value = admitted_times(boot, host_time);
        assert!(
            value["first_hit_ms"].is_null() && value["refill_s"].is_null(),
            "{boot:?} {host_time}: {value}"
        );
    }
}

#[test]
fn a_start_or_an_owner_reading_of_another_time_namespace_nulls_the_spans_it_enters() {
    let pattern = pattern();
    let refilled = (0..KEYS)
        .filter(|&key| pattern.fate(key) != Fate::Invalidated)
        .count() as u64;
    let (first, last) = (refilled + 1, 2 * refilled);
    let times = |value: &Value| (value["first_hit_ms"].as_u64(), value["refill_s"].as_f64());
    let refill_s = Some((2_250_000 + 1_000 * last + (KEYS + refilled) * CHECK_US) as f64 / 1e6);
    let first_hit_ms = Some(2250 + first + KEYS * CHECK_US / 1_000);
    let control = admitted_times_of((None, None), Some(BOOT), true);
    assert_eq!(times(&control), (first_hit_ms, refill_s), "{control}");
    let start = admitted_times_of((Some(500_000), None), Some(BOOT), true);
    assert_eq!(times(&start), (None, None), "{start}");
    let owner = admitted_times_of((None, Some(500_000)), Some(BOOT), true);
    assert_eq!(times(&owner), (None, refill_s), "{owner}");
}

#[test]
fn a_start_record_states_its_time_namespace_and_one_with_no_statement_gives_no_reading() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), &cycle.base);
    for (ordinal, host_time) in [(1, true), (2, false)] {
        cycle.publish(
            "start",
            ordinal,
            &start_record(base, ordinal, BOOT, (5, None, None), host_time),
        );
        let start = started(dir, ordinal, base).unwrap();
        assert_eq!(start.host_time, host_time);
        let reading = host_time.then_some(5);
        assert_eq!(start_reading(&start, Some(BOOT), true), reading);
        assert_eq!(start_reading(&start, Some(BOOT), false), None);
    }
    let line = start_record(base, 3, BOOT, (5, None, None), true);
    let unstated = line.replace(",\"host_time\":true", "");
    assert_ne!(unstated, line);
    cycle.publish("start", 3, &unstated);
    let start = started(dir, 3, base).unwrap();
    assert_eq!(start_reading(&start, Some(BOOT), true), None);
    let worded = line.replace("\"host_time\":true", "\"host_time\":\"yes\"");
    cycle.publish(
        "start",
        4,
        &worded.replace("\"ordinal\":3", "\"ordinal\":4"),
    );
    assert!(started(dir, 4, base).is_err());
}

#[test]
fn the_host_time_namespace_is_known_by_its_fixed_inode() {
    let scratch = Scratch::new();
    let ns = scratch.path().join("self/ns");
    let kind = |read: std::io::Result<bool>| read.map_err(|error| error.kind());
    let absent = Err(std::io::ErrorKind::NotFound);
    assert_eq!(kind(in_host_time(scratch.path())), absent, "no proc root");
    std::fs::create_dir_all(&ns).unwrap();
    assert_eq!(kind(in_host_time(scratch.path())), absent, "no sibling");
    std::fs::write(ns.join("uts"), "").unwrap();
    assert_eq!(
        kind(in_host_time(scratch.path())),
        Ok(true),
        "a kernel with no time namespaces"
    );
    std::os::unix::fs::symlink("time:[4026531834]", ns.join("time")).unwrap();
    assert_eq!(
        kind(in_host_time(scratch.path())),
        Err(std::io::ErrorKind::InvalidData),
        "a time entry that names no file"
    );
    std::fs::remove_file(ns.join("time")).unwrap();
    std::fs::write(ns.join("time"), "").unwrap();
    assert_eq!(kind(in_host_time(scratch.path())), Ok(false));
    let host = match std::fs::read_link("/proc/self/ns/time") {
        Ok(link) => link == Path::new("time:[4026531834]"),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    };
    assert_eq!(
        kind(in_host_time(Path::new("/proc"))),
        Ok(host),
        "this process's own time namespace"
    );
}
#[test]
fn serial_held_refuses_a_mappings_record_of_another_serial() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), &cycle.base);
    let mappings = super::binding::Record::sample();
    mappings.write(&cycle.held());
    assert!(
        serial_held(dir, base).unwrap_err().contains("mappings"),
        "the identity record's serial is another device's"
    );
    let (recorded, _) = mappings.standing(super::binding::Check::Current).unwrap();
    let serial = recorded.serial();
    let line = super::record::identity(base, serial, "nvme1n1");
    state::publish(&cycle.held(), super::record::IDENTITY, line.as_bytes()).unwrap();
    assert_eq!(serial_held(dir, base).as_deref(), Ok(serial));
    let other = mappings.swapped("vol0123456789abcdef1", recorded.bdf());
    if let Some(forged) = other.restated(serial) {
        forged.write(&cycle.held());
        let refused = serial_held(dir, base).unwrap_err();
        assert!(
            refused.contains("a serial of another volume ID"),
            "{refused}"
        );
    }
    let held = super::binding::mappings_path(&cycle.held());
    std::fs::write(held, "format=4\n").unwrap();
    assert!(serial_held(dir, base).is_err(), "an unreadable record");
}

#[test]
fn the_exercises_variables_are_refused_by_name() {
    let pairs = [
        ("RUN", "made-run-1"),
        ("CYCLE", "4"),
        ("DEVICE", "/dev/nvme1n1"),
        ("BYTES", "1073741824"),
        ("STATE", "/var/lib/cell"),
        ("LIMIT_S", "60"),
        ("WC_MANIFEST", "/etc/kestrike/wc.json"),
        ("WORKLOAD", "/etc/kestrike/workload.json"),
        ("SEED", "7"),
    ];
    let all: HashMap<String, String> = (pairs.iter())
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), (*value).to_owned()))
        .collect();
    let read =
        |vars: &HashMap<String, String>| Exercise::read(&|name| vars.get(name).map(Into::into));
    let whole = read(&all).unwrap();
    assert_eq!(
        whole.header(),
        Header::new("made-run-1", 4, 7, DEFAULT_KEYS)
    );
    assert_eq!(
        (whole.keys, whole.event, &whole.peer),
        (DEFAULT_KEYS, Event::Plain, &None)
    );
    for (name, _) in pairs {
        let name = format!("KESTRIKE_CELL_{name}");
        let mut vars = all.clone();
        vars.remove(&name);
        assert_eq!(read(&vars), Err(format!("{name} is not set")));
    }
    let with = |extra: &[(&str, &str)]| {
        let mut vars = all.clone();
        for (name, value) in extra {
            vars.insert(format!("KESTRIKE_CELL_{name}"), (*value).to_owned());
        }
        read(&vars)
    };
    assert_eq!(with(&[("KEYS", "64")]).unwrap().keys, 64);
    let number = "a whole number of digits alone, at most 18446744073709551615";
    assert_eq!(
        with(&[("KEYS", "0x40")]),
        Err(format!("KESTRIKE_CELL_KEYS: 0x40: {number}"))
    );
    assert_eq!(with(&[("EVENT", "cut")]).unwrap().event, Event::Cut);
    let events = "replace, return, successor or cut, or unset";
    for word in ["power", "", "Cut"] {
        assert_eq!(
            with(&[("EVENT", word)]),
            Err(format!("KESTRIKE_CELL_EVENT: {word}: {events}"))
        );
    }
    assert_eq!(with(&[("ARM", "control")]).unwrap().arm, Arm::Control);
    for word in ["both", "", "Event"] {
        assert_eq!(
            with(&[("ARM", word)]),
            Err(format!("KESTRIKE_CELL_ARM: {word}: event or control"))
        );
    }
    for optional in ["KEYS", "EVENT", "PEER_OPEN", "PEER_LEDGER"] {
        use std::os::unix::ffi::OsStringExt;
        let name = format!("KESTRIKE_CELL_{optional}");
        let undecodable = Exercise::read(&|asked| match asked == name {
            true => Some(std::ffi::OsString::from_vec(vec![0xff])),
            false => all.get(asked).map(Into::into),
        });
        let lossy = format!("{name}: \u{fffd}: a value in UTF-8");
        assert_eq!(undecodable, Err(lossy), "a value of no UTF-8");
    }
    let peer = [
        ("PEER_OPEN", "/var/lib/peer/open"),
        ("PEER_LEDGER", "/var/lib/peer/ledger"),
    ];
    let unset = |name: &str, record: &str| {
        Err(format!(
            "KESTRIKE_CELL_{name} is not set: the event successor takes the peer's {record}"
        ))
    };
    let stray = |name: &str, path: &str, record: &str| {
        Err(format!(
            "KESTRIKE_CELL_{name}: {path}: the peer's {record} beside the event successor alone"
        ))
    };
    assert_eq!(
        with(&peer),
        stray("PEER_OPEN", "/var/lib/peer/open", "open record")
    );
    assert_eq!(
        with(&[("EVENT", "successor")]),
        unset("PEER_OPEN", "open record")
    );
    let both = [peer[0], peer[1], ("EVENT", "successor")];
    assert!(with(&both).unwrap().peer.is_some());
    assert_eq!(
        with(&[peer[1], ("EVENT", "successor")]),
        unset("PEER_OPEN", "open record")
    );
    assert_eq!(
        with(&[peer[0], ("EVENT", "successor")]),
        unset("PEER_LEDGER", "ledger")
    );
    assert_eq!(
        with(&[peer[1]]),
        stray("PEER_LEDGER", "/var/lib/peer/ledger", "ledger")
    );
    // `/`, the state's name, `/` and the 10 bytes of `owner.sock`: a name of 95 bytes gives a socket path of 107.
    let roomy = format!("/{}", "s".repeat(95));
    assert!(with(&[("STATE", roomy.as_str())]).is_ok(), "107 bytes");
    for (name, socket) in [(96, 108), (100, 112)] {
        let deep = format!("/{}", "s".repeat(name));
        let rule = format!(
            "a directory whose owner.sock path fits a Unix socket address: that path is {socket} bytes, and an address takes at most 107 bytes with no NUL byte"
        );
        assert_eq!(
            with(&[("STATE", deep.as_str())]),
            Err(format!("KESTRIKE_CELL_STATE: {deep}: {rule}")),
            "a socket path past the address's room"
        );
    }
}

#[test]
fn the_workload_file_gives_the_pattern_and_the_owners_shape() {
    let scratch = Scratch::new();
    let workload = scratch.path().join("workload.json");
    std::fs::write(&workload, include_str!("fixtures/workload.json")).unwrap();
    let mut exercise = Exercise {
        base: base(scratch.path()),
        workload,
        seed: SEED,
        keys: KEYS,
        event: Event::Plain,
        arm: super::rules::Arm::Event,
        peer: None,
        boundary: None,
    };
    let size = |bytes: u64| {
        Err(format!(
            "KESTRIKE_CELL_BYTES: {bytes}: the workload's volume size, 1073741824 bytes"
        ))
    };
    assert_eq!(exercise.loaded(), size(67108864));
    exercise.base.bytes = 1 << 30;
    let (pattern, shape) = exercise.loaded().unwrap();
    assert_eq!(pattern, self::pattern());
    assert_eq!(pattern.classes(), self::shape().classes);
    assert_eq!(
        (shape.bytes, shape.keys, shape.concurrency, &shape.classes),
        (1 << 30, 2 * KEYS, 1, &self::shape().classes)
    );
    exercise.keys = 1_000_000;
    let refused = exercise.loaded().unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_KEYS: "), "{refused}");
    exercise.keys = 0;
    assert!(
        exercise
            .loaded()
            .unwrap_err()
            .starts_with("KESTRIKE_CELL_KEYS")
    );
    exercise.workload = scratch.path().join("absent.json");
    let absent = format!(
        "KESTRIKE_CELL_WORKLOAD: {}: a regular file of at most 1048576 bytes: the read gave NotFound",
        exercise.workload.display()
    );
    assert_eq!(exercise.loaded(), Err(absent));
}

/// `kinded` takes the kind word, the pattern and the shape from the bytes it is given: a second text gives its own word
/// while the workload path names a missing file. A text that `shaped` refuses is refused with the same reason.
#[test]
fn the_kind_word_comes_with_the_pattern_and_shape_of_the_same_bytes() {
    let scratch = Scratch::new();
    let mut exercise = Exercise {
        base: base(scratch.path()),
        workload: scratch.path().join("absent.json"),
        seed: SEED,
        keys: KEYS,
        event: Event::Plain,
        arm: super::rules::Arm::Event,
        peer: None,
        boundary: None,
    };
    exercise.base.bytes = 1 << 30;
    let text = include_str!("fixtures/workload.json");
    let (word, pattern, shape) = exercise.kinded(text.as_bytes(), None).unwrap();
    assert_eq!(word, "made-warm");
    assert_eq!(pattern, self::pattern());
    assert_eq!(
        (shape.bytes, shape.keys, shape.concurrency, &shape.classes),
        (1 << 30, 2 * KEYS, 1, &self::shape().classes)
    );
    let set = crate::storage::CpuSet::from_cpus(&[3, 7, 11]).unwrap();
    let pair = super::owner::cpus_of(Ok(set), Ok(7)).unwrap();
    let paired = exercise.kinded(text.as_bytes(), Some(pair)).unwrap();
    let placed = Shape {
        cpus: Some(pair),
        ..shape.clone()
    };
    assert_eq!((&paired.0, &paired.1), (&word, &pattern));
    assert_eq!(paired.2, placed, "the shape holds the pair it is given");
    let both = exercise.shaped(text.as_bytes(), Some(pair));
    assert_eq!(both, Ok((paired.1, placed)));
    assert_eq!(exercise.shaped(text.as_bytes(), None), Ok((pattern, shape)));
    let other = text.replace("\"made-warm\"", "\"made-cold\"");
    let (word, _, _) = exercise.kinded(other.as_bytes(), None).unwrap();
    assert_eq!(word, "made-cold", "the word of the bytes given");
    let unnamed = text.replace("\"made-warm\"", "\"Made\"");
    let refused = exercise.kinded(unnamed.as_bytes(), None).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_WORKLOAD: "), "{refused}");
    assert_eq!(exercise.shaped(unnamed.as_bytes(), None), Err(refused));
    exercise.base.bytes = 1;
    let sized = exercise
        .kinded(text.as_bytes(), None)
        .map(|(word, _, _)| word);
    let size = "KESTRIKE_CELL_BYTES: 1: the workload's volume size, 1073741824 bytes";
    assert_eq!(sized, Err(size.to_owned()));
}

/// `kinded` plans the shape using the supplied CPU pair. In the `UNPAIRED` control, the fixture calls `sched_getaffinity`, and the filter terminates the child with `SIGSYS`.
#[test]
fn a_kinded_shape_that_holds_a_pair_is_planned_on_that_pair() {
    const CASE: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::exercise_tests::",
        "a_kinded_shape_that_holds_a_pair_is_planned_on_that_pair",
    );
    const UNPAIRED: &str = "KESTRIKE_CELL_CASE_UNPAIRED";
    const HELD: &str = "KESTRIKE_CELL_CASE_HELD_SCRATCH";
    if crate::exact_child::is_child(CASE) {
        super::tools_tests::coreless();
        let held = std::env::var_os(HELD).expect("the parent's scratch");
        let scratch = Scratch::under(Path::new(&held));
        let mut exercise = Exercise {
            base: base(scratch.path()),
            workload: scratch.path().join("absent.json"),
            seed: SEED,
            keys: KEYS,
            event: Event::Plain,
            arm: super::rules::Arm::Event,
            peer: None,
            boundary: None,
        };
        exercise.base.bytes = 1 << 30;
        let text = include_str!("fixtures/workload.json");
        let set = crate::storage::CpuSet::from_cpus(&[3, 7, 11]).unwrap();
        let pair = super::owner::cpus_of(Ok(set), Ok(7)).unwrap();
        let cpus = std::env::var_os(UNPAIRED).is_none().then_some(pair);
        let kinded = || {
            super::tools_tests::end_at_calls(&[libc::SYS_sched_getaffinity]);
            let (_, _, shape) = exercise.kinded(text.as_bytes(), cpus)?;
            let (_, config, _) = shape.plan(false)?;
            exercise.keys = 1 << 20;
            let crowded = exercise.kinded(text.as_bytes(), cpus).map(drop);
            Ok((shape.cpus, config.volume().recovery.cpus, crowded))
        };
        let planned: Result<_, String> =
            std::thread::scope(|scope| scope.spawn(kinded).join().unwrap());
        let refused = "KESTRIKE_CELL_KEYS: bytes: the metadata prefix fills the volume";
        let held = (Some(pair), pair.recovery(), Err(refused.to_owned()));
        assert_eq!(planned, Ok(held));
        return;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let limit = std::time::Duration::from_secs(super::commands_tests::CHILD_LIMIT_S);
    if let Err(premise) = super::tools_tests::filter_premise(limit) {
        eprintln!("skipped: {premise}");
        return;
    }
    let held = Scratch::new();
    let ended = |env: &[(&str, &str)]| {
        let env: Vec<_> = [(HELD, held.path().as_os_str())]
            .into_iter()
            .chain(
                env.iter()
                    .map(|&(key, value)| (key, std::ffi::OsStr::new(value))),
            )
            .collect();
        let ended = super::tools_tests::ended_by(CASE, &env, limit);
        let left = std::fs::read_dir(held.path()).map_err(|error| error.kind());
        (ended, left.map(Iterator::count))
    };
    assert_eq!(ended(&[]), (Ok(None), Ok(0)), "a shape that holds a pair");
    let unpaired = ended(&[(UNPAIRED, "1")]);
    let read = (Ok(Some(libc::SIGSYS)), Ok(1));
    assert_eq!(unpaired, read, "the fixture's read, and its scratch");
    let path = held.path().to_owned();
    drop(held);
    let stands = path.try_exists().map_err(|error| error.kind());
    assert_eq!(stands, Ok(false), "the case removes its children's scratch");
}

#[test]
fn the_usage_text_says_stop_can_recover_state_paths_with_control_characters() {
    let (_, after_state) = USAGE.split_once("  KESTRIKE_CELL_STATE ").unwrap();
    let (state, _) = after_state.split_once("  KESTRIKE_CELL_LIMIT_S ").unwrap();
    assert!(state.contains(
        "stop accepts control characters that are not white space in the state path\n                             for recovery; other commands refuse them."
    ));
}

#[test]
fn the_usage_text_says_which_commands_refuse_noncharacters_in_state_paths() {
    assert!(
        USAGE.contains(
            "Commands other than stop refuse Unicode noncharacters in the state path, and"
        )
    );
    let words = USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
    let passed =
        "start refuses one, and a control character, in any value that it passes to its unit.";
    assert_eq!(words.matches(passed).count(), 1, "{passed}");
}

#[test]
fn the_usage_text_says_a_failed_open_write_exits_one() {
    assert!(USAGE.contains("start exits 1 if writing or flushing its OPEN line fails."));
    let unwrapped = USAGE.replace('\n', " ");
    assert!(unwrapped.contains(
        "start waits one limit for standard output to take that line, and a line that standard output has not taken at that limit is a failed write: start ends its unit and releases the device as behind a failed wait, and waits one limit as well for that release's RELEASE line."
    ));
}

#[test]
fn the_usage_text_says_the_owner_runs_from_the_test_build() {
    assert!(
        USAGE.contains(
            "The owner runs from the kestrike test build or the measure binary; no shipped binary serves here."
        )
    );
    assert!(
        USAGE.contains("\n  <binary> <case>\nwhere <binary> is the measure binary, whose subcommands owner, start, fill, stop and check run the cases of\ncell::commands.\n"),
        "the binary's form of the run"
    );
    let unwrapped = USAGE.replace('\n', " ");
    let budget = super::owner::ENGINE_BUDGET;
    assert!(budget.is_power_of_two());
    let charged = format!(
        "for such a shape the clean stop first charges the warm attach of its checkpoint against the budget of one attach, 2^{} bytes, and, where that charge is refused, ends with `warm-envelope` and the refusal named, writing and publishing nothing",
        budget.trailing_zeros()
    );
    for sentence in [
        charged.as_str(),
        "A clean stop publishes cell-owner-scope, one line that holds the run, the cycle, KESTRIKE_CELL_BYTES and the SHA-256 of the owner line, ahead of the owner file cell-owner.",
        "A shape has a warm guard where the bitmaps a warm load keeps take at most 2^26 bytes",
        "For an owner file that is not canonical or names another device, an open goes on to a cold attach and removes the file ahead of it.",
        "An open refuses a canonical owner file naming this device whose cell-owner-scope is absent or not canonical (owner-unbound), cannot be read (owner-file) or names another digest, run, cycle or byte count (owner-scope), with nothing attached, the owner file kept and cell-owner-scope kept where it stands.",
        "A zeroing removes the owner file, and the measure command zeroes ahead of its serve stretch and its refill.",
        "No command here zeroes: such a file stands, and each later start is refused the same way, until the operator empties the state directory.",
        "a cycle's pattern is written once, and a cut fill leaves its cycle to check",
        "fill exits 0 at the pattern's end, 2 where the ledger already holds an act",
        "and 1 where the owner refuses, answers under another session than its open record's, the channel ends, or a ledger or a pattern record that fill finds behind its connect refuses it",
        "or no start of the cycle left an open record and stop ended no unit now",
        "Every command exits 2 for this text, a refused input or a state directory of another identity",
        "stop exits 1 while a custody mark of this boot stands",
        "and while any mark stands where the boot id is unreadable",
        "behind an unproven driver stop, a registration that failed with its error retained or a registration's undo that failed, on every host, and a proven stop of the cycle's last start removes it behind its read of the start history and its removal of its took record",
        "Where the stop mark cannot be written behind an unproven stop, the owner does not end: it keeps the owner lock and writes the mark again each second, and ending it there is a killed owner",
        "From an unproven stop until its mark stands, the owner asks the service manager to extend its unit's stop timeout, once at the stop and again each second, or each quarter of that timeout where that is shorter.",
        "While the manager takes the asks, a stop of the unit by stop or by a failed start reaches that command's limit with the owner running: the command releases nothing and exits 1.",
        "A reload of the service manager during that stop can end the owner at its unit's own stop timeout, which is a killed owner.",
        "Over a state directory of another identity stop ends its units of the cycle and releases nothing: it exits 1 where it ended a unit now, a unit's end failed or it left a unit running, and 2 where it ended none and no custody mark holds it at 1",
        "The measure command takes that lock ahead of its admission and keeps it until its tenure holds the owner lock, or until it has handed the device back where no tenure does.",
        "A stop beside it ends no unit and releases nothing while the measure command keeps the lock, and its release is refused at the owner lock while the tenure runs.",
        "stop opens the state directory once: it takes its lock, reads its records and releases in that directory, whatever the path names later.",
        "stop ends a listed unit of the cycle only where the unit's environment holds exactly one KESTRIKE_CELL_STATE_ID and that entry names the directory stop opened.",
        "Every other listed unit stays running: a unit that names another state directory, a unit that states no such entry or more than one, and a unit whose environment stop could not read.",
        "stop names each such unit that its last listing may still show, with its reason, makes its release where the state directory's identity admits one, and exits 1.",
        "End such a unit with a stop over its own state directory, or by its name through the service manager.",
        "stop's read of a unit and its stop request are two calls: a unit that ends between them, and whose name a start over another state directory takes in that interval, receives the request.",
        "while a start, a stop, a fill, a check or a measure command holds the lock",
        "While another command holds the state directory's lifecycle lock, stop ends no unit and retries taking the lock within one limit. If stop cannot take the lock within that limit, it exits 1 and releases nothing.",
        "stop makes that read when it begins, where a refusal takes no lock, and again under the lifecycle lock.",
        "A command that keeps the lock holds each stop at exit 1 with its unit running until that command returns or is ended.",
        "Under that lock, which a start holds from ahead of its bind through its wait for its owner's open, stop reads its kind's standing record ahead of its first unit's stop.",
        "stop waits one limit for standard output to take its RELEASE line, and start does so for the RELEASE line of a release ahead of its unit's launch: a line that standard output has not taken at that limit is a failed write, and the command exits 1.",
        "appends each acknowledged refill to the ledger and reads those keys again",
        "An owner whose session is below the ledger's last row's gets no refill. Where such an owner's open was accepted, a check with no event, of a cut or of a replace exits 1, and so does the control arm of a check of a return or of a successor.",
        "answers an accepted open under another session than its open record's",
        "check and each reading the span subtracts were in the host's time namespace of one boot",
        "the owner states the same of the reading in each hit reply",
        "A kernel with no time namespaces counts as the host's",
        "its path with /owner.sock fits a Unix socket address, 107 bytes at most",
        "for its sizes and weights: a regular file of 1 MiB at most",
        "check exits 0 where it printed both RESULT and CLOCK, whether RESULT's ok reads true or false: a rule that fails stands in RESULT's reason_code and leaves the exit at 0",
        "check exits 1, with no RESULT unless standard output took RESULT and refused CLOCK",
        "refuses or fails the read of a key",
        "the ledger's lines are not the pattern's",
        "A ledger whose rows the reader refuses is a refused input; a row under a session below the session of the row before it, or under a session no tenure activated, is such a row",
        "a count whose layout prefix reaches KESTRIKE_CELL_BYTES",
        "A hit counts where its bytes are the pattern's at the version of its key's last ledger fill",
        "a refill counts through the hit that reads its key again",
        "Each span is null unless all of these hold",
        "for first_hit_ms, the first counted hit carries a reading no earlier than check's reading ahead of its request and no later than check's reading at its receipt",
        "for refill_s, check read its clock at the last counted hit and every key whose last ledger line is a fill answers a counted hit",
        "that deadline bounds the admission of a step, and a step admitted ahead of it may complete behind it",
        "the last start's end record's contents are unreadable or malformed; behind a warm or cold open with a pattern record, the last start's owner has ended",
        "behind a refused open, an end record that claims a clean stop stands, the socket's probe fails or an owner listens and the connect fails",
        "no owner answers within the limit, the channel ends or a wait reaches the limit",
        "acknowledges a read or answers a refill with anything but an acknowledgment",
        "a ledger append fails",
        "fill and check read the pattern record and the last start's end record ahead of the ledger, so each exit behind those reads leaves the ledger as it stood: fill's exit 1 behind a refused open, an ended owner or an end record whose contents are unreadable or malformed, and check's exit 1 behind an end record whose contents are unreadable or malformed, an owner that ended behind a warm or cold open, or an end record that claims a clean stop beside a refused open",
        "Beside a refused open, a failed end record leaves check going on to the ledger and the probe.",
        "An end record's name whose entry is no regular file exits 2 ahead of those reads.",
        "A ledger that the reader would refuse is not reached there",
        "A status-0 end record counts toward stop's exit 0 only beside a warm or cold open record of the last start",
        "Where stop ended no unit now and the last start's end record claims no clean stop, stop makes a final scan. In its final scan, stop reads the listed open records up to the first it refuses, including one its read finds gone.",
        "a check with no event, of a cut or of a replace finds its accepted open under a session below the ledger's last line's",
        "a check of a cut or of a replace finds a pattern line under its accepted open's session",
        "the control arm of a check of a return or of a successor finds its accepted open under such a session",
        "below 160 on a bound volume",
        "or standard output refuses RESULT or CLOCK",
        "Every other check of a return behind a generation change whose inputs are admitted reads check:5, whatever rule fails",
        "A record that stop reads and refuses ends stop with 1 behind the unit's end and the release, a refused release included: stop reads the names of the start, open, end, tenure, took, ready, endings, pending, fence, overwrite, readback, late, instant, loaded, successor, returned, gated, handoff, handoff-fault and cut-went records, of the gated owners' records of their last status and of the fixture owner's hold records, each tenure record, the open record of each ready, hold, endings, handoff, handoff-fault, pending, fence, overwrite, readback and late record, and the last start's start, open and end records",
        "start refuses a state directory that does not exist with exit 2 and creates none",
        "2 if a unit of the cycle is still active or the state directory's lifecycle lock is held",
        "start exits 1 too where the units' listing, the start record, the bind, the custody check, the launch or the wait for the open record fails, where an identity record that start wrote stays behind a failed sync of the state directory, where the entry at the identity's name is unread behind start's link, and where the claim's mark cell-identity.tmp held start's line under a second link (an earlier claim that ended unresolved or stopped before the mark's removal), stood as no regular file or unread, or had an unproven removal behind a claimed verdict or by the admission; a refusal of the identity record comes first, exit 2. Where the state directory's sync for a standing identity record of start's line fails, the state directory is refused, exit 2, and so it is for a mark under a second link that holds another line and for an identity's name that holds another entry than the one start linked, behind that link or behind a failed sync. While cell-identity.tmp holds start's line under a second link, each later start of that run, cycle, size and device that reaches the mark exits 1 the same way, until the operator on the rig at rest removes the entry of the mark's device and inode number at cell-identity or at cell-identity.<pid>.aside and then the mark. A sync of the state directory goes between the two removals: without it a loss of power can bring the entry back with no mark beside it. A cell-identity of another device or inode number stays, and where a mappings record of this boot stands the operator removes the mark alone: a start that finds a bound volume and no identity record exits 2.",
        "its path spelled as its components, with no parent step, no final link",
        "/var/run as spelled and as resolved",
        "An input file (the workload, the manifest, the peer's two files, the boundary record) whose path lies in the state directory or passes through an entry of it is refused with exit 2 by each command that reads it",
        "Behind a failed launch or wait, start releases the device only where its unit never started or is shown ended; else it releases nothing, names the unit and exits 1, and stop ends the unit and releases",
        "fill and check exit 2 where a record of the cycle that they read is refused: an open, end, tenure, took, ready, endings, pending, fence, overwrite, readback, late, instant, loaded, successor, returned, gated, handoff, handoff-fault or cut-went record, a gated owner's record of its last status or a hold record of the fixture owner's above the last start; the last start's start, open, tenure or ready record, an open record of the last start with no tenure record, and a warm or cold open with no ready record; and, where the last open names no owner file, a record of an earlier start",
        "check exits 2 too behind a warm or cold open with no pattern record, which it reads ahead of the end record",
        "start exits 1 where the test executable's path is unreadable or not UTF-8.",
        "start's wait for the open record fails where the owner's confirmed ready record holds another digest than the SHA-256 of the workload file as start read it; start then prints no OPEN line and exits 1.",
        "fill and check exit 2 too where the pattern record that they read ahead of the ledger cannot be read or names another workload, seed or key count",
        "The unit's stop timeout is half of KESTRIKE_CELL_LIMIT_S: the owner drains for at most a quarter of the limit, which leaves it a quarter for its clean stop before the service manager kills it, and stop waits one whole limit for the unit's end",
    ] {
        assert!(unwrapped.contains(sentence), "{sentence}");
    }
    let words = USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
    let unnamed = "107 bytes at most; for start, on a file system that gives an unnamed file (O_TMPFILE), with /proc mounted: start links the identity record from such a file and takes its lifecycle lock through /proc/thread-self/fd; start also holds it, behind the owner lock and ahead of the device probe, to the soak store's rule for its state directory, outside the volatile roots by identity and on a file system whose type reads other than tmpfs and ramfs, and the owner's store holds it to that rule at each draw; stop, fill and check apply no such rule of their own; a scan of its records";
    assert!(words.contains(unnamed), "{unnamed}");
    let scan = format!(
        "a scan of its records counts each of its entries but its two lock files, cell-lifecycle.lock and bind.lock, and refuses past {}: start, fill and check then exit 2, and stop exits 1 behind the unit's end and the release, a refused release included",
        super::exercise::SCAN_ENTRIES
    );
    assert!(words.contains(&scan), "{scan}");
    let reserve = format!(
        "and the release, a refused release included; start, fill and check also exit 2, leaving no record, where the entries and the command's reserve ({} for start, {} for fill, {} for check) pass {}, and each refusal may leave the lifecycle lock file; the owner refuses",
        super::exercise::START_RESERVE,
        super::exercise::FILL_RESERVE,
        super::exercise::CHECK_RESERVE,
        super::exercise::SCAN_ENTRIES
    );
    assert!(words.contains(&reserve), "{reserve}");
    let unbounded = format!(
        "may leave the lifecycle lock file; the owner refuses its entry with the code history where the entries and its reserve of {} (the tenure, took, open, ready and end records, the custody mark, the owner socket, the owner file, its scope record, the release's handoff directory and the soak-store directory of its authority's draw, with a staging name for the tenure record and one for the publishes behind it), with one more for each record that a gated start leaves ahead of its tenure record, its takeover's form and its instant, pass {budget}, and refuses behind its attach where the entries and the {} of that reserve it has yet to write pass {budget}; its check at its handback that its start is still the last reads the start records with no such bound, so that an owner that stopped cleanly past the bound still clears its custody mark and hands the device back",
        super::exercise::OWNER_RESERVE,
        super::exercise::OWNER_REMAINDER,
        budget = super::exercise::SCAN_ENTRIES
    );
    assert!(words.contains(&unbounded), "{unbounded}");
    let stable = "a regular file of 1 MiB at most. Keep the file unchanged from start's read through the owner's open: an owner that reads a file of another digest than start read refuses ahead of its entry.";
    assert!(words.contains(stable), "{stable}");
    let chosen = "KESTRIKE_CELL_WORKLOAD_SHA256 the SHA-256 of the workload file as start read it and chose the owner by, 64 lowercase hexadecimal digits. The owner exits 2 where the variable is unset, is not 64 lowercase hexadecimal digits or differs from the SHA-256 of the workload file the owner read. It refuses ahead of its entry, so it writes no record of the start, binds and attaches nothing, opens nothing and leaves the owner file as it stood; start's wait then ends on a unit with no open record or at its limit";
    assert!(words.contains(chosen), "{chosen}");
    let digest = "The owner records the SHA-256 of the file it loaded in its ready record, which stays pending until the owner confirms it. start's wait fails on a confirmed record of another digest than the file start read, and fill and check refuse a file of another digest than the last start's owner recorded";
    assert!(words.contains(digest), "{digest}");
    let unspelled = "failed(\"the test executable's path is unreadable or not UTF-8\")";
    assert_eq!(include_str!("commands.rs").matches(unspelled).count(), 1);
    for name in [
        "RUN",
        "CYCLE",
        "DEVICE",
        "BYTES",
        "STATE",
        "LIMIT_S",
        "WC_MANIFEST",
        "WORKLOAD",
        "ORDINAL",
    ] {
        assert!(USAGE.contains(&format!("KESTRIKE_CELL_{name} ")), "{name}");
    }
    assert!(USAGE.contains("  KESTRIKE_CELL_WORKLOAD_SHA256\n"));
    for name in ["SEED", "KEYS", "EVENT", "PEER_OPEN", "PEER_LEDGER"] {
        assert!(USAGE.contains(&format!("KESTRIKE_CELL_{name}")), "{name}");
    }
}

/// The text names each composition by the cases that reach it and by the words its open records carry, which are
/// the words `Composition::words` returns, and states the boundary one pair of words stands for.
#[test]
fn the_usage_text_names_both_compositions_and_the_boundary_each_pair_of_words_stands_for() {
    use super::rules::Composition;
    let words = USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
    let owners = [
        (
            Composition::Fixture,
            "the fixture owner of the cases cell::commands::owner and start, which runs under a fixture authority with harness-saved coverage and",
            "storage::device::spdk::hardware_tests::cell::commands::<case>",
        ),
        (
            Composition::Cache { named: None },
            "the cache's own owner of the cases gated::commands::owner and start, which run the cache's recover, bring-up and serve under the test build's gate over the soak store,",
            "storage::device::spdk::hardware_tests::gated::commands::<case>",
        ),
    ];
    for (composition, owner, cases) in owners {
        let (authority, coverage) = composition.words();
        let named = format!("{owner} whose open records name {authority} and {coverage}");
        assert!(words.contains(&named), "{named}");
        let run = format!("<test executable> --ignored --exact {cases} --nocapture");
        assert_eq!(words.matches(&run).count(), 1, "{run}");
    }
    for sentence in [
        "Two compositions of the owner stand, each reached by its own cases:",
        "Each pair of words names the boundary of one volume on one host.",
        "fill, stop and check serve both and read the owner from the open record; where the last start left none and its gated start's record cell-gated.<ordinal> stands whole, the refusal of fill and check names the owner that record names, and where that record is refused it carries the record's refusal.",
        "Behind a warm or cold gated open, fill and check exit 2 where cell-gated.<ordinal> is absent, malformed, names another owner or states another seed or key count than the command's, and behind a refused one where it stands so;",
    ] {
        assert!(words.contains(sentence), "{sentence}");
    }
    let shipped = "no shipped binary serves here";
    assert_eq!(words.matches(shipped).count(), 1, "{shipped}");
    let run = "\nRun each ignored case as root in the host's PID namespace:\n  <test executable> --ignored";
    assert_eq!(
        USAGE.matches(run).count(),
        1,
        "the run instruction opens its line"
    );
    let fallen = format!(
        "A refused gated open may carry a word of the cache's fall back as its fallback ({}), and fill, stop and check read it as a refused open; a warm or cold gated open carries a null fallback.",
        super::rules::CACHE_FALLBACKS.join(", ")
    );
    assert!(words.contains(&fallen), "{fallen}");
}

/// The paragraph of the gated sizing's refusals states the preflight's rule of the PUT width and where it holds:
/// the buffers a tenure needs, the arena of the kind `ebs`, a start's exit ahead of its launch and of the device's
/// bind beside the owner's own check, and the kinds that cap a wider workload where `ebs` refuses it. A text that
/// lists the pattern, class and key-count refusals alone fails here.
///
/// The widths are worked by hand from the rule the text states, a buffer for each PUT in flight and one more, and
/// are read from neither the refusal's line nor the guide: over 16 buffers 15 + 1 fits, 16 needs 17 and 32 needs
/// 33, and with four of the 16 lent 12 are left, which 11 + 1 fills. A text that lets a width of 16 pass on `ebs`
/// fails here while the preflight's own cases pass.
#[test]
fn the_usage_text_states_the_put_width_a_gated_start_refuses_on_ebs_and_the_cap_on_nvme_and_hdd() {
    let words = USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
    let (_, sizing) = words
        .split_once("The gated cases exit 2 ahead of the launch where their sizing refuses ")
        .expect("the sentence of the gated sizing's refusals");
    let (sizing, _) = sizing
        .split_once(" A gated owner's state directory holds ")
        .expect("the local record's sentence stands behind the gated sizing's");
    for sentence in [
        "Their sizing also holds the workload's rates.concurrency, the tenure's PUT width, to the tenure's arena: a tenure keeps that many PUTs in flight, 2 at the least, and needs a receive-write buffer for each of them and one more.",
        "On the kind ebs the arena holds 16 receive-write buffers at every width,",
        "Above its limit a gated start on ebs exits 2 and neither launches its owner nor binds the device, and the owner refuses the same width ahead of its tenure.",
        "This is no refusal of every kind: on nvme and hdd a workload wider than the host's plan for the kind starts at that plan's PUT count.",
        "so a width of 15 passes, 16 needs 17 and 32 needs 33;",
        "where the start is given a takeover's form the tenure lends four of the 16 to the takeover's disk, and 11 is then the greatest width that passes.",
    ] {
        assert!(sizing.contains(sentence), "{sentence}");
    }
}

/// `open_record` writes the words of the calling thread's composition. A guard of `composing` holds its composition
/// until it drops, on return and on unwind, and the composition that stood before it then returns. Each thread
/// starts at the fixture's words.
#[test]
fn a_composition_s_guard_gives_the_earlier_composition_back_at_its_drop_and_through_an_unwind() {
    use super::exercise::composing;
    use super::rules::Composition;
    let base = base(Path::new("/state"));
    let record = super::commands::refusal("layout");
    let written = move || {
        let line = open_record(&base, 1, &record);
        let value: Value = serde_json::from_str(line.trim_end()).unwrap();
        let word = |member: &str| value[member].as_str().unwrap().to_owned();
        (word("authority"), word("coverage"))
    };
    let words = |composition: Composition| {
        let (authority, coverage) = composition.words();
        (authority.to_owned(), coverage.to_owned())
    };
    let (fixture, cache) = (
        words(Composition::Fixture),
        words(Composition::Cache { named: None }),
    );
    assert_ne!(fixture, cache);
    assert_eq!(written(), fixture, "a thread starts at the fixture's words");
    {
        let _outer = composing(Composition::Cache { named: None });
        assert_eq!(written(), cache);
        {
            let _inner = composing(Composition::Fixture);
            assert_eq!(written(), fixture);
        }
        assert_eq!(written(), cache, "the inner guard's drop");
        let unwound = std::panic::catch_unwind(|| {
            let _inner = composing(Composition::Fixture);
            std::panic::resume_unwind(Box::new("an unwind past the guard"));
        });
        assert!(unwound.is_err());
        assert_eq!(written(), cache, "the inner guard's drop on an unwind");
        let other = std::thread::spawn(written.clone()).join().unwrap();
        assert_eq!(other, fixture, "another thread keeps its own composition");
    }
    assert_eq!(written(), fixture, "the outer guard's drop");
    let unwound = std::panic::catch_unwind(|| {
        let _guard = composing(Composition::Cache { named: Some(true) });
        std::panic::resume_unwind(Box::new("an unwind past the guard"));
    });
    assert!(unwound.is_err());
    assert_eq!(written(), fixture, "the outer guard's drop on an unwind");
}

/// A start can leave a refused open under the gated words whose `fallback` is one of `CACHE_FALLBACKS`. `clean`
/// reads through that start to the tenure ahead of it, as it reads through any refused open, and refuses the
/// record where its `fallback` is another word.
#[test]
fn a_clean_stop_is_read_through_a_refused_gated_open_that_carries_the_fall_back_s_word() {
    use super::exercise::composing;
    use super::rules::{CACHE_FALLBACKS, Composition, OPENED_COLD};
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), &cycle.base);
    let _words = composing(Composition::Cache { named: None });
    let record = |open: Opened, code: &str| super::owner::OpenRecord {
        open,
        reason: None,
        reason_code: code.to_owned(),
        generation: (open != Opened::Refused).then_some(3),
        session: (open != Opened::Refused).then_some((3 << 32) + 2),
        owner_file: false,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let cold = |ordinal: u64| open_record(base, ordinal, &record(Opened::Cold, OPENED_COLD));
    for ordinal in 1..=3 {
        let start = start_record(base, ordinal, BOOT, (5, None, None), true);
        cycle.publish("start", ordinal, &start);
    }
    cycle.publish("open", 1, &cold(1));
    cycle.publish("open", 3, &cold(3));
    let third = opening(dir, 3, base).unwrap().unwrap().0;
    let refused = open_record(base, 2, &record(Opened::Refused, "Unloadable"));
    let fallen = |word: &str| {
        let line = refused.replace("\"fallback\":null", &format!("\"fallback\":\"{word}\""));
        assert_ne!(line, refused);
        line
    };
    cycle.publish("end", 2, &end_record(base, 2, Ended::Failed));
    for word in CACHE_FALLBACKS {
        cycle.publish("open", 2, &fallen(word));
        let read = opening(dir, 2, base).unwrap().unwrap().0;
        assert_eq!(read.open, Opened::Refused, "{word}");
        for (end, stopped) in [(Ended::Failed, false), (Ended::Clean, true)] {
            cycle.publish("end", 1, &end_record(base, 1, end));
            assert_eq!(clean(dir, 3, &third, base), Ok(stopped), "{word}: {end:?}");
        }
    }
    cycle.publish("open", 2, &fallen("kept"));
    assert!(
        opening(dir, 2, base).is_err(),
        "a word outside the fall back's"
    );
    assert!(
        clean(dir, 3, &third, base).is_err(),
        "a word outside the fall back's"
    );
}

#[test]
fn a_filled_key_that_misses_behind_a_clean_stop_fails_rule_3() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let key = key_of(Fate::Once);
    let (warm, result) = cycle.checked(&mut rig, Event::Cut, None, |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| {
                if request.key == key {
                    reply.replied = Replied::Miss;
                }
            },
        })
    });
    assert_eq!(warm.open, Opened::Warm);
    assert_eq!(verdict(&result), (false, "check:3".to_owned()));
}

#[test]
fn a_cold_open_at_the_ledgers_generation_fails_rule_4_and_two_failures_name_the_first() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    rig.serial = "vol0replaced".to_owned();
    let (cold, result) = cycle.checked(&mut rig, Event::Replace, None, plain);
    assert_eq!((cold.open, cold.generation), (Opened::Cold, Some(3)));
    assert_eq!(verdict(&result), (false, "check:4".to_owned()));

    let (once, gone) = (key_of(Fate::Once), key_of(Fate::Invalidated));
    let covered = pattern().content(gone, 1);
    let (_, result) = cycle.checked(&mut rig, Event::Replace, None, |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| {
                if let (true, Replied::Hit { bytes, .. }) =
                    (request.key == once, &mut reply.replied)
                {
                    bytes[0] ^= 1;
                }
                if request.key == gone && request.op == Op::Get {
                    reply.replied = Replied::Hit {
                        version: 1,
                        bytes: covered.clone(),
                        at_us: Some(0),
                        judged_error: false,
                    };
                }
            },
        })
    });
    assert_eq!(verdict(&result), (false, "check:1".to_owned()));
}

#[test]
fn a_clean_stop_is_read_from_the_owner_file_note_or_the_last_tenures_end_record() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), &cycle.base);
    let record = |open, owner_file| super::owner::OpenRecord {
        open,
        reason: None,
        reason_code: if owner_file && open == Opened::Cold {
            "OwnerFile"
        } else if open == Opened::Refused {
            "Layout"
        } else {
            "Open"
        }
        .to_owned(),
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file,
        fallback: owner_file && open == Opened::Cold,
        unproven: false,
        stop: None,
        cut: None,
    };
    let noted = |ordinal: u64, open, owner_file| {
        let start = start_record(base, ordinal, BOOT, (5, None, None), true);
        cycle.publish("start", ordinal, &start);
        cycle.publish(
            "open",
            ordinal,
            &open_record(base, ordinal, &record(open, owner_file)),
        );
        opening(dir, ordinal, base).unwrap().unwrap().0
    };
    let first = noted(1, Opened::Cold, false);
    assert_eq!(clean(dir, 1, &first, base), Ok(false));
    cycle.publish("end", 1, &end_record(base, 1, Ended::Failed));
    let second = noted(2, Opened::Cold, true);
    assert_eq!(
        clean(dir, 2, &second, base),
        Ok(true),
        "the owner file's note alone"
    );
    let second = noted(2, Opened::Cold, false);
    assert_eq!(clean(dir, 2, &second, base), Ok(false));
    let clean_line = end_record(base, 1, Ended::Clean);
    for status in [2, -1] {
        let line = clean_line.replace("\"status\":0", &format!("\"status\":{status}"));
        cycle.publish("end", 1, &line);
        assert!(end_status(dir, 1, base).is_err(), "status {status}");
        assert!(clean(dir, 2, &second, base).is_err(), "status {status}");
    }
    let (mut other_cycle, mut other_run) = (base.clone(), base.clone());
    other_cycle.cycle += 1;
    other_run.run = "made-run-2".to_owned();
    for (what, line) in [
        ("another cycle", end_record(&other_cycle, 1, Ended::Clean)),
        ("another run", end_record(&other_run, 1, Ended::Clean)),
        ("another ordinal", end_record(base, 2, Ended::Clean)),
        (
            "another cycle's pending text",
            super::exercise::pending_end_record(&other_cycle, 1),
        ),
        (
            "another run's pending text",
            super::exercise::pending_end_record(&other_run, 1),
        ),
        (
            "another ordinal's pending text",
            super::exercise::pending_end_record(base, 2),
        ),
        (
            "no run and cycle",
            "{\"form\":1,\"ordinal\":1,\"status\":0}\n".to_owned(),
        ),
    ] {
        cycle.publish("end", 1, &line);
        assert!(end_status(dir, 1, base).is_err(), "an end record of {what}");
        assert!(
            clean(dir, 2, &second, base).is_err(),
            "an end record of {what}"
        );
    }
    cycle.publish("end", 1, &super::exercise::pending_end_record(base, 1));
    assert_eq!(
        clean(dir, 2, &second, base),
        Ok(false),
        "a pending clean end beside an accepted open"
    );
    cycle.publish("end", 1, &clean_line);
    assert_eq!(clean(dir, 2, &second, base), Ok(true));
    cycle.publish("end", 2, &super::exercise::pending_end_record(base, 2));
    let third = noted(3, Opened::Cold, false);
    assert_eq!(
        clean(dir, 3, &third, base),
        Ok(false),
        "a pending clean end of the last tenure ahead of an older tenure's clean line"
    );
    noted(2, Opened::Refused, false);
    cycle.publish("end", 2, &end_record(base, 2, Ended::Failed));
    let third = noted(3, Opened::Cold, false);
    assert_eq!(
        clean(dir, 3, &third, base),
        Ok(true),
        "a refused start is no tenure"
    );
    let start = dir.join(record_name("start", 1));
    let held = std::fs::read(&start).unwrap();
    std::fs::remove_file(&start).unwrap();
    assert_eq!(
        clean(dir, 3, &third, base),
        Err("no start record stands".to_owned()),
        "an open record and a clean end record with no start record"
    );
    std::fs::write(&start, held).unwrap();
    assert_eq!(clean(dir, 3, &third, base), Ok(true));
    let path = dir.join(record_name("end", 1));
    let repeated = clean_line.replace("\"status\":0", "\"status\":0,\"status\":1");
    std::fs::write(&path, repeated).unwrap();
    assert!(clean(dir, 3, &third, base).is_err(), "a repeated key");
    std::fs::write(&path, clean_line.replace("\"form\":1", "\"form\":2")).unwrap();
    assert!(clean(dir, 3, &third, base).is_err(), "another form");
    let line = start_record(base, 9, BOOT, (5, None, Some(6)), true);
    let mut partial: Value = serde_json::from_str(&line).unwrap();
    cycle.publish("start", 9, &line);
    assert_eq!(started(dir, 9, base).unwrap().monotonic_us, 5);
    partial.as_object_mut().unwrap().remove("wall_us");
    cycle.publish("start", 9, &format!("{partial}\n"));
    assert!(
        started(dir, 9, base).is_err(),
        "a start record with no wall clock"
    );
    partial["wall_us"] = "6".into();
    cycle.publish("start", 9, &format!("{partial}\n"));
    assert!(
        started(dir, 9, base).is_err(),
        "a wall clock of another type"
    );
    let mut boottime: Value = serde_json::from_str(&line).unwrap();
    boottime.as_object_mut().unwrap().remove("boottime_us");
    cycle.publish("start", 9, &format!("{boottime}\n"));
    assert!(
        started(dir, 9, base).is_err(),
        "a start record with no boot-time clock"
    );
    boottime["boottime_us"] = "5".into();
    cycle.publish("start", 9, &format!("{boottime}\n"));
    assert!(
        started(dir, 9, base).is_err(),
        "a boot-time clock of another type"
    );
    std::fs::remove_file(dir.join(record_name("start", 9))).unwrap();
    std::fs::write(dir.join("cell-start.9.tmp"), "").unwrap();
    std::fs::write(dir.join("cell-open"), "").unwrap();
    assert_eq!(
        last_start(dir).unwrap(),
        3,
        "a staged name and another name"
    );
    cycle.publish(
        "start",
        1,
        &start_record(base, 1, BOOT, (5, None, Some(6)), true),
    );
    for name in [
        "cell-start.007",
        "cell-start.+7",
        "cell-start.",
        "cell-start.0",
        "cell-start.18446744073709551616",
        "cell-start.7.tmp.tmp",
        "cell-start.9.4242.aside",
    ] {
        std::fs::write(dir.join(name), "").unwrap();
        assert!(last_start(dir).is_err(), "{name}");
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    for kind in ["ready", "took"] {
        let listed = || super::exercise::ordinals(dir, kind).map_err(|error| error.kind());
        let standing = listed();
        assert!(standing.is_ok(), "{kind}: {standing:?}");
        let aside = dir.join(format!("cell-{kind}.2.4242.aside"));
        std::fs::write(&aside, "").unwrap();
        let file = listed();
        std::fs::remove_file(&aside).unwrap();
        std::fs::create_dir(&aside).unwrap();
        let directory = listed();
        std::fs::remove_dir(&aside).unwrap();
        std::os::unix::fs::symlink(record_name(kind, 9), &aside).unwrap();
        let link = listed();
        std::fs::remove_file(&aside).unwrap();
        assert_eq!(
            [file, directory, link],
            std::array::from_fn(|_| standing.clone()),
            "a regular file, a directory and a link at a {kind} record's removal name"
        );
        for rest in [
            "2.4294967296.aside",
            "2.aside",
            "2.0.aside",
            "2.042.aside",
            "02.42.aside",
            "2.42.aside.aside",
            "2.42.tmp.aside",
        ] {
            let name = format!("cell-{kind}.{rest}");
            std::fs::write(dir.join(&name), "").unwrap();
            assert_eq!(listed(), Err(std::io::ErrorKind::InvalidData), "{name}");
            std::fs::remove_file(dir.join(&name)).unwrap();
        }
        assert_eq!(listed(), standing, "{kind}");
    }
    for kind in ["end", "tenure"] {
        let name = format!("cell-{kind}.2.4242.aside");
        std::fs::write(dir.join(&name), "").unwrap();
        let listed = super::exercise::ordinals(dir, kind).map_err(|error| error.kind());
        assert_eq!(listed, Err(std::io::ErrorKind::InvalidData), "{name}");
        std::fs::remove_file(dir.join(&name)).unwrap();
    }
    let mark = dir.join("cell-unstopped.4242.aside");
    std::fs::write(&mark, "").unwrap();
    for kind in ["start", "open", "end", "tenure", "took", "ready"] {
        let listed = super::exercise::ordinals(dir, kind).map_err(|error| error.kind());
        assert!(listed.is_ok(), "{kind} beside the mark's name: {listed:?}");
    }
    std::fs::remove_file(&mark).unwrap();
    std::fs::write(dir.join("cell-open.01"), "").unwrap();
    assert!(
        clean(dir, 3, &third, base).is_err(),
        "a malformed open name"
    );
    std::fs::remove_file(dir.join("cell-open.01")).unwrap();
    assert_eq!(last_start(dir).unwrap(), 3);
}

#[test]
fn a_removal_s_aside_name_beside_the_open_records_is_passed_over_by_the_ordinal_scan() {
    use super::exercise::ordinals;
    let scratch = Scratch::new();
    let dir = scratch.path();
    std::fs::write(dir.join(record_name("open", 2)), "").unwrap();
    std::fs::write(dir.join("cell-open.2.tmp"), "").unwrap();
    let aside = format!("cell-open.1.{}.aside", std::process::id());
    std::fs::write(dir.join(&aside), "").unwrap();
    assert_eq!(ordinals(dir, "open").unwrap(), [2], "{aside}");
    std::fs::remove_file(dir.join(&aside)).unwrap();
    let widest = format!("cell-open.1.{}.aside", u32::MAX);
    std::fs::write(dir.join(&widest), "").unwrap();
    assert_eq!(ordinals(dir, "open").unwrap(), [2], "{widest}");
    std::fs::remove_file(dir.join(&widest)).unwrap();
    for name in [
        "cell-open.1.aside",
        "cell-open.1..aside",
        "cell-open.01.7.aside",
        "cell-open.1.7x.aside",
        "cell-open.1.7.aside.tmp",
        "cell-open.1.7.aside.aside",
        "cell-open.1.0.aside",
        "cell-open.1.0007.aside",
        "cell-open.1.4294967296.aside",
    ] {
        std::fs::write(dir.join(name), "").unwrap();
        let refused = ordinals(dir, "open").unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{name}");
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    let aside = dir.join("cell-open.1.7.aside");
    type Made = fn(&Path);
    let entries: [(&str, Made); 2] = [
        ("a directory", |path| std::fs::create_dir(path).unwrap()),
        ("a link", |path| {
            std::os::unix::fs::symlink("cell-open.9", path).unwrap();
        }),
    ];
    for (what, made) in entries {
        made(&aside);
        assert_eq!(
            ordinals(dir, "open").unwrap(),
            [2],
            "{what} at the aside name"
        );
        let kind = std::fs::symlink_metadata(&aside).unwrap().file_type();
        assert!(
            kind.is_dir() || kind.is_symlink(),
            "{what}: the scan leaves it"
        );
        match kind.is_dir() {
            true => std::fs::remove_dir(&aside).unwrap(),
            false => std::fs::remove_file(&aside).unwrap(),
        }
    }
    assert_eq!(ordinals(dir, "open").unwrap(), [2]);
}

#[test]
fn a_foreign_answer_to_the_read_behind_a_refill_ends_check_with_no_result() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let (dropped, ()) = cycle.tenure(&mut rig, End::Dropped, |_| ());
    assert_eq!(dropped.open, Opened::Warm);
    state::remove(cycle.dir(), state::OWNER).unwrap();
    let refilled = Rc::new(Cell::new(false));
    let seen = Rc::clone(&refilled);
    let (admitted, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| match request.op {
                Op::Fill => seen.set(true),
                Op::Get if seen.get() => reply.replied = Replied::Foreign,
                _ => {}
            },
        })
    });
    assert_eq!((admitted.open, admitted.owner_file), (Opened::Cold, false));
    assert!(refilled.get());
    assert_eq!(
        result,
        Err("the owner is of another run or cycle".to_owned())
    );
}

fn dropped_then_admitted(cycle: &Cycle, rig: &mut Sim<'_>) {
    cycle.filled(rig, End::Clean);
    let (dropped, ()) = cycle.tenure(rig, End::Dropped, |_| ());
    assert_eq!(dropped.open, Opened::Warm);
    state::remove(cycle.dir(), state::OWNER).unwrap();
}

fn superseded_by_a_later_generation(cycle: &Cycle, rig: &mut Sim<'_>, end: End) -> Opening {
    let own = rig.generation;
    let first = cycle.filled(rig, end);
    rig.generation = own + 1;
    let (newer, ()) = cycle.tenure(rig, End::Clean, |_| ());
    assert_eq!(
        (newer.open, newer.generation),
        (Opened::Cold, Some(own + 1)),
        "premise: the later generation opens the medium"
    );
    rig.generation = own;
    first
}

#[test]
fn a_refilled_key_that_misses_on_the_read_after_its_refill_leaves_refill_s_null() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    dropped_then_admitted(&cycle, &mut rig);
    let key = key_of(Fate::Once);
    let refilled = Rc::new(Cell::new(false));
    let seen = Rc::clone(&refilled);
    let (admitted, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| match request.op {
                Op::Fill => seen.set(true),
                Op::Get if seen.get() && request.key == key => reply.replied = Replied::Miss,
                _ => {}
            },
        })
    });
    assert_eq!((admitted.open, admitted.owner_file), (Opened::Cold, false));
    assert!(refilled.get());
    let value = result.unwrap();
    assert_eq!(verdict(&Ok(value.clone())), (true, admitted.reason_code));
    assert!(value["first_hit_ms"].is_u64(), "{value}");
    assert!(value["refill_s"].is_null(), "{value}");
}

#[test]
fn a_read_the_owner_refuses_or_fails_ends_check_with_an_error_that_names_its_key_ahead_of_any_refill()
 {
    for answer in [Replied::Refused, Replied::Error, Replied::Mismatched] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        dropped_then_admitted(&cycle, &mut rig);
        let before = std::fs::read(cycle.dir().join(LEDGER)).unwrap();
        let key = key_of(Fate::Once);
        let refills = Rc::new(Cell::new(0u32));
        let (seen, planted) = (Rc::clone(&refills), answer.clone());
        let (admitted, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
            Box::new(Planted {
                inner: call,
                plant: move |request: &Request, reply: &mut Reply| match request.op {
                    Op::Fill => seen.set(seen.get() + 1),
                    Op::Get if request.key == key => reply.replied = planted.clone(),
                    _ => {}
                },
            })
        });
        assert_eq!((admitted.open, admitted.owner_file), (Opened::Cold, false));
        let named = format!("the owner answered {answer:?} to the read of key {key}");
        assert_eq!(result, Err(named));
        assert_eq!(refills.get(), 0, "{answer:?}: no refill of any key");
        assert_eq!(std::fs::read(cycle.dir().join(LEDGER)).unwrap(), before);
    }
}

#[test]
fn an_acknowledgment_to_a_read_ends_check_with_no_result() {
    for after_refill in [false, true] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        dropped_then_admitted(&cycle, &mut rig);
        let refilled = Rc::new(Cell::new(false));
        let seen = Rc::clone(&refilled);
        let (_, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
            Box::new(Planted {
                inner: call,
                plant: move |request: &Request, reply: &mut Reply| match request.op {
                    Op::Fill => seen.set(true),
                    Op::Get if seen.get() == after_refill => reply.replied = Replied::Acked,
                    _ => {}
                },
            })
        });
        assert_eq!(refilled.get(), after_refill);
        assert_eq!(
            result,
            Err("the owner acknowledged a read".to_owned()),
            "after a refill: {after_refill}"
        );
    }
}

#[test]
fn a_refused_refill_or_a_ledger_off_the_pattern_ends_check_with_no_result() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    dropped_then_admitted(&cycle, &mut rig);
    let lines = cycle.ledger().0.lines.len();
    let (admitted, result) = cycle.checked(&mut rig, Event::Plain, None, |call| {
        Box::new(Planted {
            inner: call,
            plant: |request: &Request, reply: &mut Reply| {
                if request.op == Op::Fill {
                    reply.replied = Replied::Refused;
                }
            },
        })
    });
    assert_eq!(admitted.open, Opened::Cold);
    assert_eq!(
        result,
        Err("the owner answered Refused to a refill".to_owned())
    );
    assert_eq!(
        cycle.ledger().0.lines.len(),
        lines,
        "a refused refill adds no line"
    );

    let key = key_of(Fate::Invalidated);
    let (ledger, mut book) = cycle.ledger();
    let session = ledger.lines.last().unwrap().session;
    book.append(Op::Invalidate, key, 1, session).unwrap();
    drop(book);
    let (_, result) = cycle.checked(&mut rig, Event::Plain, None, plain);
    assert_eq!(
        result,
        Err("the ledger's lines are not the pattern's".to_owned())
    );
}

#[test]
fn a_class_the_storage_refuses_ends_serve_with_the_reader_cut() {
    let (scratch, arena) = (state_scratch(), arena());
    let mut rig = rig(&arena);
    let storages = Storages::default();
    let (_, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    let mut wide = shape();
    wide.classes[0].body = usize::MAX / 2;
    let served = super::exercise::serve(
        &mut rig,
        scratch.path(),
        (&wide, SEED),
        ("made-run-1", 4),
        tenure.unwrap(),
        || true,
        (|| Some(0), || true, 60),
    );
    match served {
        Err(cut) => assert_eq!((cut.what.as_str(), cut.unproven), ("reader", false)),
        Ok(_) => panic!("a class the storage refuses gave a clean stop"),
    }
    assert!(!scratch.path().join(super::channel::SOCKET).exists());

    let storages = Storages::default();
    let (_, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    rig.stop_refuses = true;
    let served = super::exercise::serve(
        &mut rig,
        scratch.path(),
        (&wide, SEED),
        ("made-run-1", 4),
        tenure.unwrap(),
        || true,
        (|| Some(0), || true, 60),
    );
    match served {
        Err(cut) => assert_eq!(
            (cut.what.as_str(), cut.unproven),
            ("reader; stop stop-driver", false)
        ),
        Ok(_) => panic!("a class the storage refuses gave a clean stop"),
    }
}

#[test]
fn a_warm_open_under_a_higher_generation_fails_rule_4() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let (warm, result) = cycle.tenure(&mut rig, End::Clean, |call| {
        let (mut noted, _) = opening(cycle.dir(), 2, &cycle.base).unwrap().unwrap();
        let (ledger, mut book) = cycle.ledger();
        let last = (ledger.lines.iter())
            .map(|line| line.session)
            .max()
            .unwrap();
        noted.generation = Some((last >> 32) + 1);
        noted.session = Some(last + (1 << 32));
        let scene = Scene {
            pattern: &pattern,
            open: &noted,
            clean: true,
            event: Event::Replace,
            peer: None,
            start_us: None,
        };
        let lines = ledger.lines.len();
        let mut raised = Planted {
            inner: call.unwrap(),
            plant: |_: &Request, reply: &mut Reply| reply.session = last + (1 << 32),
        };
        let result = check(&scene, (ledger, &mut book), Some(&mut raised), &mut || {
            Some(9)
        });
        drop(book);
        assert_eq!(
            cycle.ledger().0.lines.len(),
            lines,
            "a warm open refills nothing"
        );
        result
    });
    assert_eq!(warm.open, Opened::Warm);
    assert_eq!(verdict(&result), (false, "check:4".to_owned()));
}

#[test]
fn a_hit_behind_an_unadmitted_cold_open_gives_null_times_and_no_refill() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let layout = shape().layout().unwrap();
    let unit = crate::storage::IO_UNIT;
    for byte in &mut rig.media.borrow_mut()[2 * unit..layout.units as usize * unit] {
        *byte ^= 0x5a;
    }
    let key = key_of(Fate::Once);
    let bytes = pattern().content(key, 1);
    let lines = cycle.ledger().0.lines.len();
    let at_us = cycle.clock.get();
    let (cold, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| {
                if (request.op, request.key) == (Op::Get, key) {
                    reply.replied = Replied::Hit {
                        version: 1,
                        bytes: bytes.clone(),
                        at_us: Some(at_us),
                        judged_error: false,
                    };
                }
            },
        })
    });
    assert_eq!((cold.open, cold.owner_file), (Opened::Cold, true));
    let value = result.unwrap();
    assert_eq!(
        (value["ok"].as_bool(), value["reason_code"].as_str()),
        (Some(false), Some("check:3"))
    );
    assert!(value["first_hit_ms"].is_null() && value["refill_s"].is_null());
    assert_eq!(
        cycle.ledger().0.lines.len(),
        lines,
        "an unadmitted open refills nothing"
    );
}

#[test]
fn a_lost_first_fill_or_a_lost_second_version_is_unjudged() {
    struct Cut<'c>(&'c mut dyn Call, usize, Option<Replied>);
    impl Call for Cut<'_> {
        fn call(&mut self, request: Request) -> Result<Reply, String> {
            let reply = self.0.call(request)?;
            let Some(left) = self.1.checked_sub(1) else {
                self.2 = Some(reply.replied);
                return Err("the channel ended".to_owned());
            };
            self.1 = left;
            Ok(reply)
        }
    }
    let pattern = pattern();
    let twice = key_of(Fate::Twice);
    let second = (pattern.acts().iter())
        .position(|act| (act.op, act.key, act.version) == (Op::Fill, twice, 2))
        .unwrap();
    for lost in [0, second] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        let (_, (cut, dropped)) = cycle.tenure(&mut rig, End::Clean, |call| {
            let mut cut = Cut(call.unwrap(), lost, None);
            let filled = fill(
                &mut cut,
                cycle.dir(),
                (&header(&cycle.base), cycle.session()),
                &pattern,
            );
            (filled, cut.2)
        });
        assert_eq!(cut, Err("the channel ended".to_owned()));
        assert_eq!(dropped, Some(Replied::Acked), "lost act {lost}");
        let (ledger, book) = cycle.ledger();
        drop(book);
        assert_eq!(ledger.lines.len(), lost);
        let (op, key, version) = (
            pattern.acts()[lost].op,
            pattern.acts()[lost].key,
            pattern.acts()[lost].version,
        );
        assert_eq!(op, Op::Fill);
        assert_eq!(unjudged(&pattern, &ledger), Some(key));
        let seen = Rc::new(Cell::new(None));
        let read = Rc::clone(&seen);
        let (_, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
            Box::new(Planted {
                inner: call,
                plant: move |request: &Request, reply: &mut Reply| {
                    if let (Op::Get, true, Replied::Hit { version, .. }) =
                        (request.op, request.key == key, &reply.replied)
                    {
                        read.set(Some(*version));
                    }
                },
            })
        });
        assert_eq!(
            seen.get(),
            Some(version),
            "lost act {lost}: the owner applied it"
        );
        assert!(verdict(&result).0, "lost act {lost}: {result:?}");
    }
}

struct LostRefill<'c>(&'c mut dyn Call, usize, Option<(u64, Replied)>);

impl Call for LostRefill<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.0.call(request)?;
        if request.op == Op::Fill && self.2.is_none() {
            match self.1.checked_sub(1) {
                Some(left) => self.1 = left,
                None => {
                    self.2 = Some((request.key, reply.replied));
                    return Err("the channel ended".to_owned());
                }
            }
        }
        Ok(reply)
    }
}

#[test]
fn a_refill_whose_acknowledgment_is_lost_is_read_by_a_later_check_of_the_same_owner_and_passes() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let (_, ()) = cycle.tenure(&mut rig, End::Dropped, |_| ());
    state::remove(cycle.dir(), state::OWNER).unwrap();
    let before = cycle.ledger().0;
    let refilled = (0..KEYS)
        .filter(|&key| filled(&before, key).is_some())
        .count();
    assert!(refilled > 2);
    let seen = Rc::new(Cell::new(None));
    let (cold, (first, dropped, between, second)) = cycle.tenure(&mut rig, End::Clean, |call| {
        let call = call.unwrap();
        let mut cut = LostRefill(call, 1, None);
        let first = cycle.check_here(&mut cut);
        let LostRefill(call, _, dropped) = cut;
        let between = cycle.ledger().0.lines.len();
        let (key, _) = dropped.clone().unwrap();
        let read = Rc::clone(&seen);
        let mut planted = Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| {
                if let (Op::Get, true, Replied::Hit { version, .. }) =
                    (request.op, request.key == key, &reply.replied)
                {
                    read.set(Some(*version));
                }
            },
        };
        let second = cycle.check_here(&mut planted);
        (first, dropped, between, second)
    });
    assert_eq!((cold.open, cold.owner_file), (Opened::Cold, false));
    assert_eq!(first, Err("the channel ended".to_owned()));
    let (key, replied) = dropped.unwrap();
    assert_eq!(replied, Replied::Acked);
    assert_eq!(between, before.lines.len() + 1);
    assert_eq!(seen.get(), filled(&before, key));
    let value = second.unwrap();
    assert_eq!(value["ok"].as_bool(), Some(true), "{value}");
    let ledger = cycle.ledger().0;
    assert_eq!(ledger.lines.len(), before.lines.len() + refilled - 1);
    assert!(
        (ledger.lines[before.lines.len()..].iter()).all(|line| line.key != key),
        "the lost refill's key is read, not refilled again"
    );
}

/// `loaded` enforces the 1 MiB workload limit even when `base.bytes` is 1 GiB. It also rejects a writerless FIFO.
#[test]
fn a_workload_past_one_mebibyte_or_of_no_regular_file_is_refused() {
    let scratch = Scratch::new();
    let text = include_str!("fixtures/workload.json");
    let padded = |bytes: usize| format!("{text}{}", " ".repeat(bytes - text.len()));
    let mut exercise = Exercise {
        base: base(scratch.path()),
        workload: scratch.path().join("full.json"),
        seed: SEED,
        keys: KEYS,
        event: Event::Plain,
        arm: super::rules::Arm::Event,
        peer: None,
        boundary: None,
    };
    exercise.base.bytes = 1 << 30;
    std::fs::write(&exercise.workload, padded(1 << 20)).unwrap();
    assert!(exercise.loaded().is_ok());
    exercise.workload = scratch.path().join("long.json");
    std::fs::write(&exercise.workload, padded((1 << 20) + 1)).unwrap();
    let unread = |workload: &Path| {
        let rule = "a regular file of at most 1048576 bytes: the read gave InvalidData";
        Err(format!(
            "KESTRIKE_CELL_WORKLOAD: {}: {rule}",
            workload.display()
        ))
    };
    assert_eq!(exercise.loaded(), unread(&exercise.workload));
    exercise.workload = scratch.path().join("fifo");
    super::inputs_tests::fifo(&exercise.workload);
    assert_eq!(exercise.loaded(), unread(&exercise.workload));
}

/// With a start ordinal of `u64::MAX`, `clean` skips the refused open at 5 and uses the clean end at 2.
#[test]
fn a_sparse_start_ordinal_finds_the_tenure_before_in_one_scan() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), &cycle.base);
    let record = |open| super::owner::OpenRecord {
        open,
        reason: None,
        reason_code: if open == Opened::Refused {
            "Layout"
        } else {
            "Open"
        }
        .to_owned(),
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file: false,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    for ordinal in [2, 5] {
        let start = start_record(base, ordinal, BOOT, (5, None, None), true);
        cycle.publish("start", ordinal, &start);
    }
    cycle.publish("open", 2, &open_record(base, 2, &record(Opened::Cold)));
    cycle.publish("end", 2, &end_record(base, 2, Ended::Clean));
    cycle.publish("open", 5, &open_record(base, 5, &record(Opened::Refused)));
    cycle.publish("end", 5, &end_record(base, 5, Ended::Failed));
    let (last, _) = opening(dir, 2, base).unwrap().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    let (dir, base) = (dir.to_owned(), base.clone());
    std::thread::spawn(move || sender.send(clean(&dir, u64::MAX, &last, &base)));
    let waited = receiver.recv_timeout(std::time::Duration::from_secs(10));
    assert_eq!(waited, Ok(Ok(true)));
}

/// A matching start record alone preserves the preceding clean stop; a matching tenure record beside it ends the
/// search with no clean stop.
#[test]
fn a_start_with_no_tenure_record_keeps_the_clean_stop_and_one_with_a_tenure_record_ends_the_search()
{
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    let first = cycle.filled(&mut rig, End::Clean);
    assert!(clean(cycle.dir(), 2, &first, &cycle.base).unwrap());
    let start = start_record(&cycle.base, 2, BOOT, (cycle.clock.get(), None, None), true);
    let other = start_record(&cycle.base, 4, BOOT, (cycle.clock.get(), None, None), true);
    for unread in [String::new(), other] {
        cycle.publish("start", 2, &unread);
        assert!(
            clean(cycle.dir(), 3, &first, &cycle.base).is_err(),
            "{unread:?}"
        );
    }
    cycle.publish("start", 2, &start);
    assert!(clean(cycle.dir(), 3, &first, &cycle.base).unwrap());
    let (mut other_cycle, mut other_run) = (cycle.base.clone(), cycle.base.clone());
    other_cycle.cycle += 1;
    other_run.run = "made-run-2".to_owned();
    for (what, line) in [
        ("another ordinal", tenure_record(&cycle.base, 3)),
        ("another cycle", tenure_record(&other_cycle, 2)),
        ("another run", tenure_record(&other_run, 2)),
        ("no run and cycle", "2\n".to_owned()),
    ] {
        cycle.publish("tenure", 2, &line);
        let read = clean(cycle.dir(), 3, &first, &cycle.base);
        assert!(read.is_err(), "a tenure record of {what}: {read:?}");
    }
    cycle.publish("tenure", 2, &tenure_record(&cycle.base, 2));
    assert!(!clean(cycle.dir(), 3, &first, &cycle.base).unwrap());
}

/// The kinds of the records that only an owner that entered its start writes, beside the cell's own four, each behind
/// the start's tenure record: a gated owner's endings record, its recording disk's five, its instant, loaded, successor,
/// returned and gated records and its record of its last status, the fixture owner's hold record, the two records
/// of a planned handoff's first owner, the handoff record and the handoff-fault record, and the cut-went record of
/// an owner that its cycle's cut gives a hold.
pub(super) const ENTERED: [&str; 16] = [
    "endings",
    "pending",
    "fence",
    "overwrite",
    "readback",
    "late",
    "instant",
    "loaded",
    "successor",
    "returned",
    "gated",
    "status",
    "hold",
    "handoff",
    "handoff-fault",
    "cut-went",
];

/// An entered owner writes the records of [`ENTERED`] behind its start's tenure record, and no other command writes
/// one where its owner wrote none, so an entry at such a name counts by the name, empty or ending in a cut line.
/// Beside its start record and no tenure record `clean` refuses the entry by name, as it refuses an entry of each of the
/// cell's four owned kinds there. Where the entry alone names its start, `clean` visits that start and
/// refuses the missing start record. With no such entry, and beside its staging name alone, the start is passed and
/// the clean stop ahead of it is read. That stop counts too where its start holds the entry beside its tenure record,
/// with its staging name or without it. A start with a tenure record and no open record, as an owner that was killed
/// ahead of its open record leaves it, ends the search with no clean stop, with the entry beside it or without it.
#[test]
fn clean_counts_an_earlier_start_s_owner_records_and_refuses_each_with_no_tenure_record() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    let first = cycle.filled(&mut rig, End::Clean);
    let (dir, base) = (cycle.dir(), &cycle.base);
    let start = start_record(base, 2, BOOT, (cycle.clock.get(), None, None), true);
    let read = || clean(dir, 3, &first, base);
    assert_eq!(read(), Ok(true), "no entry names the start 2");
    cycle.publish("start", 2, &start);
    assert_eq!(read(), Ok(true), "the start 2 left no owner record");
    let untenured = |kind: &str| {
        let name = record_name(kind, 2);
        Err(format!("{name} stands with no tenure record of its start"))
    };
    for kind in ["open", "ready", "took", "end"] {
        let entry = dir.join(record_name(kind, 2));
        std::fs::write(&entry, b"{}\n").unwrap();
        assert_eq!(read(), untenured(kind));
        std::fs::remove_file(entry).unwrap();
    }
    let (empty, cut) = (&b""[..], &b"{\"form\":1,\"run\":\"made"[..]);
    for kind in ENTERED {
        let entry = dir.join(record_name(kind, 2));
        let counted = [empty, cut].map(|held| {
            std::fs::write(&entry, held).unwrap();
            let beside = read();
            std::fs::remove_file(dir.join(record_name("start", 2))).unwrap();
            let alone = read();
            cycle.publish("start", 2, &start);
            (beside, alone)
        });
        let refused = || (untenured(kind), Err("no start record stands".to_owned()));
        assert_eq!(
            counted,
            [refused(), refused()],
            "{kind}: the entry beside its start record and alone, empty and ending in a cut line"
        );
        std::fs::remove_file(entry).unwrap();
        assert_eq!(read(), Ok(true), "the {kind} entry gone");
        let (own, staging) = (record_name(kind, 1), record_name(kind, 1) + ".tmp");
        for names in [
            vec![record_name(kind, 2) + ".tmp"],
            vec![own.clone()],
            vec![own, staging],
        ] {
            for name in &names {
                std::fs::write(dir.join(name), cut).unwrap();
            }
            assert_eq!(read(), Ok(true), "{names:?}");
            for name in names {
                std::fs::remove_file(dir.join(name)).unwrap();
            }
        }
    }
    // The record of a takeover's form stands ahead of its start's tenure record and shows no entered tenure.
    std::fs::write(dir.join(record_name("takeover", 2)), empty).unwrap();
    assert_eq!(read(), Ok(true), "the form's record alone");
    // The two entries of a cut: the owner creates the cut-went record behind its hold, and its command maps the ring
    // ahead of its entry, also where the entry is refused later. The first is refused by name and the second passed.
    let of_a_cut = ["cut-went", "cut-ring"].map(|kind| {
        let entry = dir.join(record_name(kind, 2));
        std::fs::write(&entry, empty).unwrap();
        let read = read();
        std::fs::remove_file(entry).unwrap();
        read
    });
    assert_eq!(
        of_a_cut,
        [untenured("cut-went"), Ok(true)],
        "the cut-went record alone and the ring alone"
    );
    cycle.publish("tenure", 2, &tenure_record(base, 2));
    assert_eq!(read(), Ok(false), "the start 2 entered its tenure");
    for kind in ENTERED {
        let entry = dir.join(record_name(kind, 2));
        std::fs::write(&entry, cut).unwrap();
        assert_eq!(read(), Ok(false), "{kind} beside the tenure record");
        std::fs::remove_file(entry).unwrap();
    }
}

/// The search refuses a start that its listing named by an owner's record, also where that record has left its name
/// ahead of the look at the start: a search that looked for the record again would pass the start and take the clean
/// stop of the one ahead of it. A start that its start record alone names is passed.
#[test]
fn the_search_for_a_clean_stop_keeps_the_owner_s_record_that_its_listing_found() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let (dir, base) = (cycle.dir(), &cycle.base);
    let start = start_record(base, 2, BOOT, (cycle.clock.get(), None, None), true);
    cycle.publish("start", 2, &start);
    let passed = Ok(Some((1, Some(0))));
    let listed = named_below(dir, 3).unwrap();
    assert_eq!(preceding_in(dir, &listed, base), passed);
    let own = ["tenure", "open", "ready", "took", "end"];
    for kind in own.into_iter().chain(ENTERED) {
        let entry = dir.join(record_name(kind, 2));
        std::fs::write(&entry, tenure_record(base, 2)).unwrap();
        let listed = named_below(dir, 3).unwrap();
        std::fs::remove_file(entry).unwrap();
        let why = match kind {
            "tenure" => "was listed and its read found no record",
            _ => "stands with no tenure record of its start",
        };
        let refused = Err(format!("cell-{kind}.2 {why}"));
        assert_eq!(preceding_in(dir, &listed, base), refused);
        assert_eq!(
            preceding(dir, 3, base),
            passed,
            "{kind} gone at the listing"
        );
    }
}

#[test]
fn a_start_or_open_record_of_another_run_cycle_form_or_ordinal_is_refused() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = start_record(&base, 1, BOOT, (5, None, None), true);
    let start: Value = serde_json::from_str(&start).unwrap();
    let open: Value = serde_json::from_str("{\"authority\":\"fixture\",\"coverage\":\"harness\",\"cycle\":4,\"fallback\":null,\"form\":1,\"format_version\":32772,\"generation\":3,\"open\":\"cold\",\"ordinal\":1,\"owner_file\":false,\"reason_code\":\"Open\",\"run\":\"made-run-1\",\"session\":12884901890}").unwrap();
    let write = |kind: &str, value: &Value| {
        let line = format!("{value}\n");
        state::publish(&scratch.anchored(), &record_name(kind, 1), line.as_bytes()).unwrap();
    };
    write("start", &start);
    write("open", &open);
    assert_eq!(started(dir, 1, &base).unwrap().monotonic_us, 5);
    let own = opening(dir, 1, &base).unwrap().unwrap().0;
    assert_eq!(own.open, Opened::Cold);
    let others = [
        ("run", serde_json::json!("other-run")),
        ("cycle", serde_json::json!(5)),
        ("form", serde_json::json!(2)),
        ("ordinal", serde_json::json!(2)),
    ];
    for (field, other) in others {
        for (kind, own) in [("start", &start), ("open", &open)] {
            let mut foreign = own.clone();
            foreign[field] = other.clone();
            write(kind, &foreign);
            let refused = match kind {
                "start" => started(dir, 1, &base).map(drop),
                _ => opening(dir, 1, &base).map(drop),
            };
            let why = format!("cell-{kind}.1 is of another form, run, cycle or ordinal");
            assert_eq!(refused, Err(why), "{field}");
            write(kind, own);
        }
    }
}

/// `last_start` rejects a directory, symlink, or FIFO at a `start` record path; `clean` rejects the same file types
/// at an `open` record path.
#[test]
fn a_record_name_of_no_regular_file_is_refused() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), &cycle.base);
    let open = |owner_file| Opening {
        open: Opened::Cold,
        reason_code: "Open".to_owned(),
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file,
        run: base.run.clone(),
        cycle: base.cycle,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: super::rules::Composition::Fixture,
        clock: super::rules::Clock::Scripted,
    };
    assert_eq!(last_start(dir).unwrap(), 0);
    let made: [&dyn Fn(&Path); 3] = [
        &|path| std::fs::create_dir(path).unwrap(),
        &|path| std::os::unix::fs::symlink(dir.join(super::record::IDENTITY), path).unwrap(),
        &|path| super::inputs_tests::fifo(path),
    ];
    for make in made {
        for kind in ["start", "open"] {
            let path = dir.join(record_name(kind, 4));
            make(&path);
            let refused = match kind {
                "start" => last_start(dir).map(drop).map_err(|error| error.kind()),
                _ => clean(dir, 9, &open(false), base)
                    .map(drop)
                    .map_err(|_| std::io::ErrorKind::InvalidData),
            };
            assert_eq!(refused, Err(std::io::ErrorKind::InvalidData), "{kind}");
            if path.is_dir() && !path.is_symlink() {
                std::fs::remove_dir(&path).unwrap();
            } else {
                std::fs::remove_file(&path).unwrap();
            }
        }
    }
    assert_eq!(clean(dir, 9, &open(false), base), Ok(false));
}

fn one_fill(dir: &Path, key: u64) -> impl FnMut() -> bool {
    let request = Request {
        op: Op::Fill,
        key,
        version: 1,
        class: pattern().class(key),
    };
    one_request(dir, request)
}

fn one_request(dir: &Path, request: Request) -> impl FnMut() -> bool {
    use std::io::Write;
    let (path, base) = (dir.join(super::channel::SOCKET), base(dir));
    let mut client = None;
    move || {
        if client.is_some() {
            return true;
        }
        let mut stream = std::os::unix::net::UnixStream::connect(&path).unwrap();
        let line = request_line(7, &base.run, base.cycle, request);
        stream.write_all(line.as_bytes()).unwrap();
        client = Some(stream);
        false
    }
}

#[test]
fn a_stop_with_a_fill_in_flight_drains_it_into_a_clean_stop() {
    let (scratch, arena) = (state_scratch(), arena());
    let mut rig = rig(&arena);
    let (dir, shape, key) = (scratch.path(), shape(), key_of(Fate::Once));
    let storages = Storages::default();
    let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    let served = super::exercise::serve(
        &mut rig,
        dir,
        (&shape, SEED),
        ("made-run-1", 4),
        tenure.unwrap(),
        one_fill(dir, key),
        (|| Some(0), || true, 60),
    );
    assert!(served.is_ok(), "{:?}", served.err().map(|cut| cut.what));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Warm);
    let mut tenure = tenure.unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    assert_eq!(read(&mut ops, key, pattern().class(key)).0, Outcome::Hit);
    drop(ops);
    clean_stop(&mut rig, tenure, &mut || Ok(())).unwrap();
}

#[test]
fn a_fill_in_flight_at_a_quarter_of_the_limit_cuts_the_tenure_behind_its_unproven_stop() {
    let (scratch, arena) = (state_scratch(), arena());
    let mut rig = rig(&arena);
    let (dir, shape) = (scratch.path(), shape());
    let storages = Storages::default();
    let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    rig.control().unwrap().set_halted(true);
    rig.control().unwrap().set_quiesce(QuiesceMode::Unproven);
    let quarter = 15_000_000;
    let readings = Rc::new(Cell::new(0u64));
    let (counted, asked) = (Rc::clone(&readings), Rc::new(Cell::new(false)));
    let stopping = Rc::clone(&asked);
    let mut client = one_fill(dir, key_of(Fate::Once));
    let clock = move || {
        if !stopping.get() {
            return Some(0);
        }
        counted.set(counted.get() + 1);
        Some(match counted.get() {
            1 => 0,
            2 | 3 => quarter - 1,
            4 => quarter,
            _ => 4 * quarter,
        })
    };
    let requested = move || {
        let stop = client();
        asked.set(stop);
        stop
    };
    let served = super::exercise::serve(
        &mut rig,
        dir,
        (&shape, SEED),
        ("made-run-1", 4),
        tenure.unwrap(),
        requested,
        (clock, || true, 60),
    );
    let cut = served.err().unwrap();
    let outstanding = Cell::new(4);
    super::binding::head_form! {
        outstanding.set(7);
    }
    let what = format!(
        "an operation stayed in flight; stop close Draining {{ outstanding: {} }}",
        outstanding.get()
    );
    assert_eq!((cut.what.as_str(), cut.unproven), (what.as_str(), true));
    assert_eq!(readings.get(), 4);
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
}

#[test]
fn a_checkpoint_at_its_deadline_on_an_unreadable_clock_or_past_the_clock_s_range_is_refused() {
    let end = 22_500_000;
    let unknown = Some("the checkpoint's deadline is unknown");
    let undrained = Some("the drain's deadline passed or is unknown");
    for (seen, later, limit_s, what) in [
        (Some(0), Some(end - 1), 60, None),
        (Some(7), Some(end + 6), 60, None),
        (
            Some(0),
            Some(end),
            60,
            Some("the checkpoint's deadline passed"),
        ),
        (
            Some(0),
            None,
            60,
            Some("the clock is unreadable at the checkpoint"),
        ),
        (Some(u64::MAX - end + 1), Some(0), 60, unknown),
        (Some(0), Some(0), u64::MAX / 300_000, unknown),
        (Some(u64::MAX - end), Some(u64::MAX - 1), 60, None),
        (None, Some(0), 60, undrained),
        (Some(0), Some(0), u64::MAX, undrained),
    ] {
        let (scratch, arena) = (state_scratch(), arena());
        let mut rig = rig(&arena);
        let (dir, shape) = (scratch.path(), shape());
        let storages = Storages::default();
        let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
        let socket = dir.join(super::channel::SOCKET);
        let clock = move || if socket.exists() { seen } else { later };
        let served = super::exercise::serve(
            &mut rig,
            dir,
            (&shape, SEED),
            ("made-run-1", 4),
            tenure.unwrap(),
            || true,
            (clock, || true, limit_s),
        );
        let cut = served.as_ref().err().map(|cut| cut.what.as_str());
        assert_eq!(cut, what, "{seen:?} then {later:?} under {limit_s} s");
        let checkpointed = state::read(dir, state::OWNER).unwrap().is_some();
        assert_eq!(checkpointed, what.is_none(), "{seen:?} then {later:?}");
    }
    let admitted = |last: Option<u32>| {
        let (scratch, arena) = (state_scratch(), arena());
        let mut rig = rig(&arena);
        let (dir, shape) = (scratch.path(), shape());
        let storages = Storages::default();
        let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
        let socket = dir.join(super::channel::SOCKET);
        let readings = Rc::new(Cell::new(0u32));
        let counted = Rc::clone(&readings);
        let clock = move || {
            if socket.exists() {
                return Some(0);
            }
            counted.set(counted.get() + 1);
            Some(match last {
                Some(last) if counted.get() > last => end,
                _ => end - 1,
            })
        };
        let served = super::exercise::serve(
            &mut rig,
            dir,
            (&shape, SEED),
            ("made-run-1", 4),
            tenure.unwrap(),
            || true,
            (clock, || true, 60),
        );
        let checkpointed = state::read(dir, state::OWNER).unwrap().is_some();
        (served.is_ok(), checkpointed, readings.get())
    };
    let (clean, checkpointed, admissions) = admitted(None);
    assert!(clean && checkpointed && admissions > 1, "{admissions}");
    assert_eq!(
        admitted(Some(admissions)),
        (true, true, admissions),
        "a clock past the deadline behind the last admission is read by no admission"
    );
    assert_eq!(
        admitted(Some(admissions - 1)),
        (false, false, admissions),
        "the last admission at the deadline is refused"
    );
}

#[test]
fn the_checkpoint_s_deadline_is_22_5_s_behind_the_stop_s_reading_under_a_limit_of_60_s() {
    const DRAIN_READ_US: u64 = 5;
    const THREE_EIGHTHS_OF_60_S_US: u64 = 22_500_000;
    for (later, what) in [
        (THREE_EIGHTHS_OF_60_S_US - 1, None),
        (
            THREE_EIGHTHS_OF_60_S_US,
            Some("the checkpoint's deadline passed"),
        ),
    ] {
        let (scratch, arena) = (state_scratch(), arena());
        let mut rig = rig(&arena);
        let (dir, shape) = (scratch.path(), shape());
        let storages = Storages::default();
        let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
        let socket = dir.join(super::channel::SOCKET);
        let mut listening = 0u32;
        let clock = move || {
            if !socket.exists() {
                return Some(later);
            }
            listening += 1;
            Some(if listening == 1 { 0 } else { DRAIN_READ_US })
        };
        let served = super::exercise::serve(
            &mut rig,
            dir,
            (&shape, SEED),
            ("made-run-1", 4),
            tenure.unwrap(),
            || true,
            (clock, || true, 60),
        );
        let cut = served.as_ref().err().map(|cut| cut.what.as_str());
        assert_eq!(cut, what, "a checkpoint read at {later} us");
        let checkpointed = state::read(dir, state::OWNER).unwrap().is_some();
        assert_eq!(checkpointed, what.is_none(), "{later} us");
    }
}

#[test]
fn a_turn_that_settles_the_last_operation_past_the_drain_s_deadline_ends_as_a_drain_cut() {
    let quarter = 15_000_000;
    let served = |last: Option<(u32, u64)>| {
        let (scratch, arena) = (state_scratch(), arena());
        let mut rig = rig(&arena);
        let (dir, shape, key) = (scratch.path(), shape(), key_of(Fate::Once));
        let storages = Storages::default();
        let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
        let (asked, socket) = (Rc::new(Cell::new(false)), dir.join(super::channel::SOCKET));
        let stopping = Rc::clone(&asked);
        let mut client = one_fill(dir, key);
        let readings = Rc::new(Cell::new(0u32));
        let counted = Rc::clone(&readings);
        let clock = move || {
            if !stopping.get() {
                return Some(0);
            }
            if !socket.exists() {
                return Some(quarter - 1);
            }
            counted.set(counted.get() + 1);
            Some(match (counted.get(), last) {
                (1, _) => 0,
                (reading, Some((at, late))) if reading == at => late,
                _ => quarter - 1,
            })
        };
        let requested = move || {
            let stop = client();
            asked.set(stop);
            stop
        };
        let served = super::exercise::serve(
            &mut rig,
            dir,
            (&shape, SEED),
            ("made-run-1", 4),
            tenure.unwrap(),
            requested,
            (clock, || true, 60),
        );
        let checkpointed = state::read(dir, state::OWNER).unwrap().is_some();
        let cut = served.err().map(|cut| cut.what);
        (cut, checkpointed, readings.get())
    };
    let (cut, checkpointed, drain) = served(None);
    assert_eq!((cut, checkpointed), (None, true));
    assert!(
        drain >= 4 && drain % 2 == 0,
        "the stop's reading, a check and a turn's reading for each turn, and the last check: {drain}"
    );
    let inside = served(Some((drain, quarter - 1)));
    assert_eq!(inside, (None, true, drain));
    let late = served(Some((drain, quarter)));
    let undrained = "the drain's deadline passed or is unknown".to_owned();
    assert_eq!(late, (Some(undrained), false, drain));
}

#[test]
fn a_fill_in_flight_under_an_unreadable_clock_or_a_deadline_past_the_clock_s_range_cuts_the_tenure()
{
    let quarter = 15_000_000;
    for (seen, later, limit_s) in [
        (Some(0), None, 60),
        (None, Some(0), 60),
        (Some(u64::MAX - quarter + 1), Some(0), 60),
        (Some(0), Some(0), u64::MAX),
    ] {
        let (scratch, arena) = (state_scratch(), arena());
        let mut rig = rig(&arena);
        let (dir, shape) = (scratch.path(), shape());
        let storages = Storages::default();
        let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
        rig.control().unwrap().set_halted(true);
        rig.control().unwrap().set_quiesce(QuiesceMode::Unproven);
        let asked = Rc::new(Cell::new(false));
        let stopping = Rc::clone(&asked);
        let mut client = one_fill(dir, key_of(Fate::Once));
        let mut readings = 0u32;
        let clock = move || {
            readings += u32::from(stopping.get());
            match readings {
                0 => Some(0),
                1 => seen,
                _ => later,
            }
        };
        let requested = move || {
            let stop = client();
            asked.set(stop);
            stop
        };
        let served = super::exercise::serve(
            &mut rig,
            dir,
            (&shape, SEED),
            ("made-run-1", 4),
            tenure.unwrap(),
            requested,
            (clock, || true, limit_s),
        );
        let cut = served.err().map(|cut| cut.what);
        assert!(
            cut.as_ref()
                .is_some_and(|what| what.starts_with("an operation stayed in flight")),
            "{seen:?} then {later:?} under {limit_s} s: {cut:?}"
        );
        assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    }
}

#[test]
fn a_listener_error_cuts_serve_behind_its_stop() {
    let (scratch, arena) = (state_scratch(), arena());
    let mut rig = rig(&arena);
    let (dir, shape) = (scratch.path(), shape());
    let storages = Storages::default();
    let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    let socket = dir.join(super::channel::SOCKET);
    let asked = Rc::new(Cell::new(0u32));
    let counted = Rc::clone(&asked);
    let requested = move || {
        counted.set(counted.get() + 1);
        if counted.get() == 1 {
            super::channel_tests::unlistened(&socket);
        }
        counted.get() > 64
    };
    assert_eq!((rig.stops, rig.attached()), (0, true));
    let served = super::exercise::serve(
        &mut rig,
        dir,
        (&shape, SEED),
        ("made-run-1", 4),
        tenure.unwrap(),
        requested,
        (|| Some(0), || true, 60),
    );
    let cut = served.err().map(|cut| cut.what);
    assert!(
        cut.as_ref().is_some_and(|what| what.starts_with("socket ")),
        "{cut:?}"
    );
    assert!(
        asked.get() > 0,
        "serve bound its listener and asked: {cut:?}"
    );
    assert_eq!((rig.stops, rig.attached()), (1, false));
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
}

#[test]
fn a_socket_name_held_by_another_entry_or_another_directory_cuts_serve_behind_its_stop() {
    let (scratch, arena) = (Scratch::new(), arena());
    let mut rig = rig(&arena);
    let (dir, shape) = (scratch.path(), shape());
    let other = Scratch::new();
    std::fs::write(dir.join(super::channel::SOCKET), "").unwrap();
    rig.stop_refuses = true;
    for (socket_dir, what) in [
        (dir, "socket AlreadyExists; stop stop-driver"),
        (
            other.path(),
            "the socket's directory is not the tenure's; stop stop-driver",
        ),
    ] {
        let storages = Storages::default();
        let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
        let served = super::exercise::serve(
            &mut rig,
            socket_dir,
            (&shape, SEED),
            ("made-run-1", 4),
            tenure.unwrap(),
            || true,
            (|| Some(0), || true, 60),
        );
        let cut = served.err().unwrap();
        assert_eq!((cut.what.as_str(), cut.unproven), (what, false));
    }
    assert!(dir.join(super::channel::SOCKET).is_file());
}

fn read(ops: &mut impl Ops, key: u64, class: usize) -> (Outcome, usize) {
    let request = Request {
        op: Op::Get,
        key,
        version: 0,
        class,
    };
    let before = crate::instrument::allocated_bytes();
    let mut ended = Vec::with_capacity(4);
    let outcome = match ops.start(1, request) {
        Some(outcome) => outcome,
        None => loop {
            ops.step(&mut ended);
            if let Some((_, outcome)) = ended.pop() {
                break outcome;
            }
        },
    };
    (outcome, crate::instrument::allocated_bytes() - before)
}

#[test]
fn a_local_without_keep_hits_keeps_no_bytes_of_a_hit_and_allocates_nothing_for_the_slot() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let key = (0..KEYS)
        .find(|&key| pattern.fate(key) == Fate::Once && pattern.class(key) == 1)
        .unwrap();
    let class = &classes()[1];
    let length = class.metadata + class.body;
    let (dir, shape) = (cycle.dir(), shape());
    let storages = Storages::default();
    let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    assert!(!ops.keep_hits, "Local::new leaves keep_hits false");
    let (outcome, allocated) = read(&mut ops, key, 1);
    assert_eq!(outcome, Outcome::Hit);
    assert!(ops.verified.is_none(), "no bytes of the hit are kept");
    assert!(
        allocated < length,
        "{allocated} bytes for a {length}-byte read"
    );

    ops.keep_hits = true;
    let (outcome, allocated) = read(&mut ops, key, 1);
    assert_eq!(outcome, Outcome::Hit);
    let kept = ops.verified.take().unwrap();
    assert_eq!(kept.bytes, pattern.content(key, kept.version));
    assert!(allocated >= length, "{allocated} bytes with the slot kept");
    ops.keep_hits = false;

    assert!(
        ops.versions.is_none(),
        "Local::new keeps no version of a hit"
    );
    ops.versions = Some(Vec::new());
    let (outcome, _) = read(&mut ops, key, 1);
    assert_eq!(outcome, Outcome::Hit);
    let reported = ops.versions.replace(Vec::new());
    assert_eq!(
        reported,
        Some(vec![(1, kept.version)]),
        "the hit's id and version"
    );
    let gone = (0..KEYS).find(|&key| pattern.fate(key) == Fate::Invalidated);
    let (outcome, _) = read(&mut ops, gone.unwrap(), pattern.class(gone.unwrap()));
    assert_eq!(outcome, Outcome::Miss, "an invalidated key");
    assert_eq!(
        ops.versions,
        Some(Vec::new()),
        "a get that is no hit hands no version"
    );
    drop(ops);
    clean_stop(&mut rig, tenure, &mut || Ok(())).unwrap();
}

#[test]
fn an_owner_keeping_hits_answers_a_read_of_other_bytes_with_the_bytes_it_read() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let key = (0..KEYS)
        .find(|&key| pattern.fate(key) == Fate::Once)
        .unwrap();
    let (dir, shape) = (cycle.dir(), shape());
    let storages = Storages::default();
    let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED + 1, &shape.classes).unwrap();
    let (outcome, _) = read(&mut ops, key, pattern.class(key));
    let mismatched = (Outcome::Mismatched, true);
    assert_eq!((outcome, ops.verified.is_none()), mismatched);
    ops.keep_hits = true;
    let (outcome, _) = read(&mut ops, key, pattern.class(key));
    assert_eq!(
        outcome,
        Outcome::Mismatched,
        "the owner's own judgment is unchanged"
    );
    let kept = ops.verified.take().unwrap();
    assert_eq!((kept.version, kept.bytes), (1, pattern.content(key, 1)));
    let absent = (0..KEYS)
        .find(|&key| pattern.fate(key) == Fate::Invalidated)
        .unwrap();
    let (outcome, _) = read(&mut ops, absent, pattern.class(absent));
    assert_eq!((outcome, ops.verified.is_none()), (Outcome::Miss, true));
    drop(ops);
    clean_stop(&mut rig, tenure, &mut || Ok(())).unwrap();
}

const COUNTED: u64 = (3 << 32) + 2;

struct Counted(u32);

impl Call for Counted {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        self.0 += 1;
        Ok(Reply {
            session: COUNTED,
            replied: Replied::Acked,
        })
    }
}

#[test]
fn a_fill_under_a_held_ledger_sends_no_request_and_the_holders_row_stands() {
    let cycle = Cycle::new();
    let (dir, header) = (cycle.dir(), header(&cycle.base));
    let mut holder = Book::create(dir, &header).unwrap();
    holder.append(Op::Fill, 0, 1, COUNTED).unwrap();
    let mut counted = Counted(0);
    let refused = fill(&mut counted, dir, (&header, COUNTED), &pattern()).unwrap_err();
    assert_eq!(refused, "the ledger has another writer");
    assert_eq!(counted.0, 0);
    drop(holder);
    let (ledger, _) = cycle.ledger();
    let rows: Vec<_> = (ledger.lines.iter())
        .map(|line| (line.op, line.key, line.version))
        .collect();
    assert_eq!(rows, [(Op::Fill, 0, 1)]);
}

#[test]
fn a_fill_that_the_owner_refuses_names_the_status_the_owner_states() {
    struct Refusing(Option<&'static str>);
    impl Call for Refusing {
        fn call(&mut self, _: Request) -> Result<Reply, String> {
            Ok(Reply {
                session: COUNTED,
                replied: Replied::Refused,
            })
        }

        fn refused_as(&self) -> Option<&str> {
            self.0
        }
    }
    let rows = [
        (
            Some("ObjectPressure"),
            "the owner answered Refused as ObjectPressure to Act",
        ),
        (None, "the owner answered Refused to Act"),
    ];
    for (status, named) in rows {
        let cycle = Cycle::new();
        let (dir, header) = (cycle.dir(), header(&cycle.base));
        let refused = fill(&mut Refusing(status), dir, (&header, COUNTED), &pattern()).unwrap_err();
        assert!(refused.starts_with(named), "{refused}");
        assert!(cycle.ledger().0.lines.is_empty(), "{status:?}");
    }
}

#[test]
fn a_fill_whose_ledger_directory_sync_fails_sends_no_request() {
    use super::binding::{RecordStep, SCRIPT, Script, Scripted};
    let cycle = Cycle::new();
    let (dir, header) = (cycle.dir(), header(&cycle.base));
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
        reached: vec![],
        observe: Box::new(|_| {}),
    }));
    let mut counted = Counted(0);
    let refused = fill(&mut counted, dir, (&header, COUNTED), &pattern());
    let script = SCRIPT.take().unwrap();
    let left = format!("the ledger: InputOutputError; {}", super::ledger::LEFT);
    assert_eq!(refused, Err(left));
    assert_eq!(counted.0, 0);
    assert!(script.outcomes.is_empty(), "the directory sync was reached");
}

#[test]
fn check_refuses_a_peer_of_another_seed_before_its_first_request() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    let opening = cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let (theirs, _) = cycle.ledger();
    let mut foreign = theirs.clone();
    foreign.header.seed += 1;
    let peer = opening.clone();
    let scene = Scene {
        pattern: &pattern,
        open: &opening,
        clean: true,
        event: Event::Successor,
        peer: beside(&peer, &foreign),
        start_us: Some(0),
    };
    let (ledger, mut book) = cycle.ledger();
    let before = std::fs::read(cycle.dir().join(LEDGER)).unwrap();
    let mut counted = Counted(0);
    let refused = check(&scene, (ledger, &mut book), Some(&mut counted), &mut || {
        Some(9)
    });
    assert_eq!(
        refused,
        Err("the peer's ledger is of another seed or key count".to_owned())
    );
    assert_eq!(counted.0, 0);
    assert_eq!(std::fs::read(cycle.dir().join(LEDGER)).unwrap(), before);
}

type Lengths = Rc<std::cell::RefCell<HashMap<u64, Option<usize>>>>;

struct Reclassed<'c> {
    inner: &'c mut dyn Call,
    keys: [u64; 2],
    lengths: Lengths,
}

impl Call for Reclassed<'_> {
    fn call(&mut self, mut request: Request) -> Result<Reply, String> {
        let ours = self.keys.contains(&request.key);
        if request.op == Op::Fill && ours {
            request.class = 1 - request.class;
        }
        let reply = self.inner.call(request)?;
        if request.op == Op::Get && ours {
            let length = match &reply.replied {
                Replied::Hit { bytes, .. } => Some(bytes.len()),
                _ => None,
            };
            self.lengths.borrow_mut().insert(request.key, length);
        }
        Ok(reply)
    }
}

fn misclassed() -> [u64; 2] {
    let pattern = pattern();
    let kept = |class| {
        (0..KEYS)
            .find(|&key| pattern.fate(key) != Fate::Invalidated && pattern.class(key) == class)
            .unwrap()
    };
    [kept(0), kept(1)]
}

#[test]
fn a_read_past_the_requested_class_keeps_no_bytes() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let key = misclassed()[1];
    let (dir, shape) = (cycle.dir(), shape());
    let storages = Storages::default();
    let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.keep_hits = true;
    let (outcome, _) = read(&mut ops, key, 0);
    assert_eq!(outcome, Outcome::Mismatched);
    let kept = ops.verified.take().unwrap();
    assert!(kept.bytes.is_empty(), "{} bytes kept", kept.bytes.len());
    assert!(!pattern.intact(key, kept.version, &kept.bytes));
    drop(ops);
    clean_stop(&mut rig, tenure, &mut || Ok(())).unwrap();
}

#[test]
fn a_read_that_ends_on_a_failed_chunk_keeps_no_bytes_and_ends_check_with_an_error_for_its_key() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let key = misclassed()[1];
    let content = pattern.content(key, pattern.issued(key));
    let tail = &content[content.len() - 64..];
    let held: Vec<usize> = {
        let media = rig.media.borrow();
        let at = |at: &usize| media[*at..*at + tail.len()] == *tail;
        (0..media.len() - tail.len()).filter(at).collect()
    };
    assert_eq!(held.len(), 1, "the medium holds the record's tail once");
    rig.media.borrow_mut()[held[0] + 32] ^= 0x5a;
    let (dir, shape) = (cycle.dir(), shape());
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Warm);
    let mut tenure = tenure.unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.keep_hits = true;
    let (outcome, _) = read(&mut ops, key, pattern.class(key));
    assert_eq!((outcome, ops.verified.take()), (Outcome::Error, None));
    drop(ops);
    clean_stop(&mut rig, tenure, &mut || Ok(())).unwrap();
    let (opened, result) = cycle.checked(&mut rig, Event::Plain, None, plain);
    assert_eq!(opened.open, Opened::Warm);
    let named = format!("the owner answered Error to the read of key {key}");
    assert_eq!(result, Err(named));
}

#[test]
fn a_record_of_another_length_reaches_check_as_a_hit_that_fails_rule_1() {
    for admitted in [false, true] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        let (keys, lengths) = (misclassed(), Lengths::default());
        if admitted {
            dropped_then_admitted(&cycle, &mut rig);
        } else {
            let (_, filled) = cycle.tenure(&mut rig, End::Clean, |call| {
                let mut reclassed = Reclassed {
                    inner: call.unwrap(),
                    keys,
                    lengths: Lengths::default(),
                };
                let header = header(&cycle.base);
                fill(
                    &mut reclassed,
                    cycle.dir(),
                    (&header, cycle.session()),
                    &cycle.pattern,
                )
            });
            filled.unwrap();
        }
        let seen = Rc::clone(&lengths);
        let (opened, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
            Box::new(Reclassed {
                inner: call,
                keys,
                lengths: seen,
            })
        });
        let expected = if admitted { Opened::Cold } else { Opened::Warm };
        assert_eq!(opened.open, expected);
        let lengths = lengths.borrow();
        assert_eq!(
            lengths.get(&keys[0]),
            Some(&Some(0)),
            "a read past its class"
        );
        assert_eq!(
            lengths.get(&keys[1]),
            Some(&Some(0)),
            "a read short of its class"
        );
        assert_eq!(
            verdict(&result),
            (false, "check:1".to_owned()),
            "{admitted}"
        );
    }
}

#[test]
fn a_successor_filled_on_the_pattern_above_its_former_passes_rule_6s_version_clause() {
    use super::exercise::successor_pattern;
    use super::rules::{Answer, Case};
    use super::rules_tests::{B, takeover};
    let former = Cycle::new();
    let (first, second) = (arena(), arena());
    let (mut old, mut new) = (rig(&first), rig(&second));
    new.attempts = 40;
    let before = former.filled(&mut old, End::Clean);
    let (theirs, _) = former.ledger();
    let successor = Cycle::beside();
    let (after, based) = successor.tenure(&mut new, End::Clean, |call| {
        let dir = successor.dir();
        let last = last_start(dir).unwrap();
        let (noted, _) = opening(dir, last, &successor.base).unwrap().unwrap();
        let based = successor_pattern(pattern(), &noted, beside(&before, &theirs)).unwrap();
        let header = header(&successor.base);
        fill(
            call.unwrap(),
            dir,
            (&header, noted.session.unwrap()),
            &based,
        )
        .unwrap();
        based
    });
    assert!(after.session > before.session);
    let (own, _) = successor.ledger();
    let answers = vec![Answer::Miss; KEYS as usize];
    let case = Case {
        pattern: &based,
        ledger: &own,
        open: &after,
        clean: true,
        answers: &answers,
        event: Event::Successor,
        peer: beside(&before, &theirs),
        boundary: Some(
            takeover(
                (before.session.unwrap(), after.session.unwrap()),
                theirs.lines.last().map(|line| line.seq),
                &[],
            )
            .boundary(B)
            .unwrap(),
        ),
    };
    assert_eq!(
        case.successor(),
        Ok(Ok(())),
        "two ledgers filled on their whole patterns pass rule 6"
    );
    assert_eq!(
        successor_pattern(pattern(), &before, beside(&after, &own)).unwrap(),
        pattern(),
        "a peer of the higher session leaves the pattern as it is"
    );
    let second = (theirs.lines.iter())
        .position(|line| line.version == 2)
        .unwrap();
    let mut lost = theirs.clone();
    lost.lines.truncate(second);
    assert!(lost.lines.iter().all(|line| line.version == 1));
    let based = successor_pattern(pattern(), &after, beside(&before, &lost)).unwrap();
    assert!(
        based.acts().iter().all(|act| act.version > 2),
        "the successor stands above the lost second fill"
    );
    let fated = pattern();
    let invalidated = (theirs.lines.iter())
        .position(|line| line.op == Op::Invalidate && fated.fate(line.key) == Fate::Twice)
        .unwrap();
    let mut cut = theirs.clone();
    cut.lines.truncate(invalidated);
    assert!(cut.lines.iter().all(|line| line.version == 1));
    assert_eq!(
        successor_pattern(pattern(), &after, beside(&before, &cut)).unwrap(),
        pattern().starting_at(2).unwrap(),
        "the former's next act is an invalidation at version 1 of a key it would fill again"
    );
    let none = Ledger {
        header: theirs.header.clone(),
        lines: Vec::new(),
    };
    let peer = Peer {
        open: &before,
        ledger: &none,
        base: 3,
    };
    assert_eq!(
        successor_pattern(pattern(), &after, Some(peer)).unwrap(),
        pattern().starting_at(4).unwrap(),
        "a former of a header alone starts its pattern at the peer's base"
    );
    let based = pattern().starting_at(2).unwrap();
    let unfilled = Ledger {
        header: own.header.clone(),
        lines: Vec::new(),
    };
    let case = Case {
        pattern: &based,
        ledger: &unfilled,
        open: &after,
        clean: true,
        answers: &answers,
        event: Event::Successor,
        peer: beside(&before, &cut),
        boundary: Some(
            takeover(
                (before.session.unwrap(), after.session.unwrap()),
                cut.lines.last().map(|line| line.seq),
                &[],
            )
            .boundary(B)
            .unwrap(),
        ),
    };
    assert_eq!(case.successor(), Ok(Ok(())));
}

#[test]
fn each_optional_exercise_variable_is_read_once() {
    let pairs = [
        ("RUN", "made-run-1"),
        ("CYCLE", "4"),
        ("DEVICE", "/dev/nvme1n1"),
        ("BYTES", "1073741824"),
        ("STATE", "/var/lib/cell"),
        ("LIMIT_S", "60"),
        ("WC_MANIFEST", "/etc/kestrike/wc.json"),
        ("WORKLOAD", "/etc/kestrike/workload.json"),
        ("SEED", "7"),
        ("EVENT", "successor"),
    ];
    let all: HashMap<String, String> = (pairs.iter())
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), (*value).to_owned()))
        .collect();
    let number = "a whole number of digits alone, at most 18446744073709551615";
    let absolute = "an absolute path";
    let changing = [
        ("KESTRIKE_CELL_KEYS", "6x", "64", number),
        (
            "KESTRIKE_CELL_PEER_OPEN",
            "relative",
            "/peer/open",
            absolute,
        ),
        (
            "KESTRIKE_CELL_PEER_LEDGER",
            "relative",
            "/peer/ledger",
            absolute,
        ),
    ];
    for (refused, value, _, rule) in changing {
        let asked = std::cell::RefCell::new(HashMap::<String, u32>::new());
        let var = |name: &str| {
            let mut asked = asked.borrow_mut();
            let count = asked.entry(name.to_owned()).or_insert(0);
            *count += 1;
            match changing.iter().find(|(changed, ..)| *changed == name) {
                Some((changed, first, later, _)) => {
                    let valid = *changed != refused || *count > 1;
                    Some(if valid { *later } else { *first }.into())
                }
                None => all.get(name).map(Into::into),
            }
        };
        let worded = format!("{refused}: {value}: {rule}");
        assert_eq!(Exercise::read(&var), Err(worded));
    }
}

#[test]
fn an_untimed_hit_after_a_timed_first_hit_keeps_both_times() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    dropped_then_admitted(&cycle, &mut rig);
    cycle.clock.set(10_000_000);
    let timed = Rc::new(Cell::new(false));
    let (admitted, result) = cycle.checked(&mut rig, Event::Plain, None, |call| {
        cycle.clock.set(12_250_000);
        Box::new(Planted {
            inner: call,
            plant: move |_: &Request, reply: &mut Reply| {
                if let Replied::Hit { at_us, .. } = &mut reply.replied {
                    if timed.get() {
                        *at_us = None;
                    }
                    timed.set(true);
                }
            },
        })
    });
    assert_eq!((admitted.open, admitted.owner_file), (Opened::Cold, false));
    let value = result.unwrap();
    let pattern = pattern();
    let refilled = (0..KEYS)
        .filter(|&key| pattern.fate(key) != Fate::Invalidated)
        .count() as u64;
    let (first, last) = (refilled + 1, 2 * refilled);
    assert_eq!(
        (value["first_hit_ms"].as_u64(), value["refill_s"].as_f64()),
        (
            Some(2250 + first + KEYS * CHECK_US / 1_000),
            Some((2_250_000 + 1_000 * last + (KEYS + refilled) * CHECK_US) as f64 / 1e6)
        ),
        "{value}"
    );
}

const OTHER_GENERATION: u64 = 1 << 32;

#[test]
fn a_reply_under_another_session_than_the_open_record_s_ends_check_and_fill_ahead_of_its_row() {
    for step in [0, 1, 2] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        dropped_then_admitted(&cycle, &mut rig);
        let ledger = cycle.ledger().0;
        let refills = (0..KEYS).filter(|&key| filled(&ledger, key).is_some());
        let rows = [0, 0, refills.count()][step];
        let before = std::fs::read(cycle.dir().join(LEDGER)).unwrap();
        let mut at = 0;
        let (cold, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
            Box::new(Planted {
                inner: call,
                plant: move |request: &Request, reply: &mut Reply| {
                    let reached = match (at, request.op) {
                        (0, Op::Get) => 0,
                        (0, _) => 1,
                        (_, Op::Get) => 2,
                        _ => 3,
                    };
                    at = at.max(u32::from(request.op == Op::Fill));
                    if reached == step {
                        reply.session += OTHER_GENERATION;
                    }
                },
            })
        });
        assert_eq!(cold.open, Opened::Cold);
        assert!(
            result
                .as_ref()
                .is_err_and(|error| error.contains("the open record names session")),
            "step {step}: {result:?}"
        );
        let after = std::fs::read(cycle.dir().join(LEDGER)).unwrap();
        let added = after[before.len()..].iter().filter(|&&byte| byte == b'\n');
        assert_eq!(
            (after.starts_with(&before), added.count()),
            (true, rows),
            "step {step}"
        );
    }
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    let (_, filled) = cycle.tenure(&mut rig, End::Clean, |call| {
        let mut planted = Planted {
            inner: call.unwrap(),
            plant: |_: &Request, reply: &mut Reply| reply.session += OTHER_GENERATION,
        };
        let held = (&header(&cycle.base), cycle.session());
        fill(&mut planted, cycle.dir(), held, &cycle.pattern)
    });
    assert!(
        filled
            .as_ref()
            .is_err_and(|error| error.contains("the open record names session")),
        "{filled:?}"
    );
    assert!(cycle.ledger().0.lines.is_empty());
}

#[test]
fn a_replacement_at_a_lower_generation_is_refused_ahead_of_any_request() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    let first = cycle.filled(&mut rig, End::Clean);
    let before = std::fs::read(cycle.dir().join(LEDGER)).unwrap();
    let replaced = self::arena();
    let mut replacement = self::rig(&replaced);
    let lower = first.generation.unwrap() - 1;
    (replacement.generation, replacement.serial) = (lower, "vol0replaced".to_owned());
    let requests = Rc::new(Cell::new(0u32));
    let seen = Rc::clone(&requests);
    let (cold, result) = cycle.checked(&mut replacement, Event::Replace, None, move |call| {
        Box::new(Planted {
            inner: call,
            plant: move |_: &Request, _: &mut Reply| seen.set(seen.get() + 1),
        })
    });
    assert_eq!((cold.open, cold.generation), (Opened::Cold, Some(lower)));
    let older = "a line under a session above the judged open's, at a check of a replace";
    assert_eq!(result, Err(older.to_owned()));
    assert_eq!(requests.get(), 0);
    assert_eq!(std::fs::read(cycle.dir().join(LEDGER)).unwrap(), before);
}

#[test]
fn a_record_of_another_split_and_the_same_total_keeps_no_bytes_and_is_no_intact_hit() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let key = misclassed()[0];
    let own = classes()[0];
    let split = super::ops::Class {
        metadata: own.metadata * 2,
        body: own.body - own.metadata,
    };
    assert_eq!(split.staged(), own.staged());
    let classes = [split, classes()[1]];
    let (dir, shape) = (cycle.dir(), shape());
    let storages = Storages::default();
    let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.keep_hits = true;
    let (outcome, _) = read(&mut ops, key, 0);
    assert_eq!(outcome, Outcome::Mismatched);
    let kept = ops.verified.take().unwrap();
    assert_eq!(kept.version, pattern.issued(key));
    assert!(kept.bytes.is_empty(), "{} bytes kept", kept.bytes.len());
    let mut desk = Desk::new(&cycle.base.run, cycle.base.cycle, 9);
    let line = desk.ended(outcome, Some(kept), None);
    let Replied::Hit { version, bytes, .. } = parse_reply(line.trim_end(), 0).unwrap().replied
    else {
        panic!("the desk answers a completed read under its key as a hit: {line}");
    };
    let answer = super::rules::Answer::hit(&pattern, key, version, &bytes, None);
    assert!(
        matches!(&answer, super::rules::Answer::Hit(hit) if !hit.intact()),
        "{answer:?}"
    );
    drop(ops);
    clean_stop(&mut rig, tenure, &mut || Ok(())).unwrap();
}

#[test]
fn two_checks_of_one_open_behind_a_cut_under_a_raised_generation_both_read_check_7() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    let first = cycle.filled(&mut rig, End::Clean);
    let (dropped, ()) = cycle.tenure(&mut rig, End::Dropped, |_| ());
    assert_eq!(dropped.open, Opened::Warm);
    state::remove(cycle.dir(), state::OWNER).unwrap();
    let raised = first.generation.unwrap() + 2;
    rig.generation = raised;
    let path = cycle.dir().join(LEDGER);
    let before = std::fs::read(&path).unwrap();
    let (cold, (once, between, again)) = cycle.tenure(&mut rig, End::Clean, |call| {
        let call = call.unwrap();
        let once = cycle.judged(Event::Cut, None, Some(&mut *call));
        let between = std::fs::read(&path).unwrap();
        let again = cycle.judged(Event::Cut, None, Some(&mut *call));
        (once, between, again)
    });
    assert_eq!((cold.open, cold.generation), (Opened::Cold, Some(raised)));
    assert_eq!(verdict(&once), (false, "check:7".to_owned()));
    assert!(
        between.starts_with(&before) && between.len() > before.len(),
        "the first check appended its refills"
    );
    assert_eq!(verdict(&again), (false, "check:7".to_owned()));
    assert_eq!(std::fs::read(&path).unwrap(), between);
}

#[test]
fn an_identity_serial_that_is_empty_or_holds_a_space_or_a_line_feed_is_refused() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), &cycle.base);
    assert_eq!(
        serial_held(dir, base).as_deref(),
        Ok(super::sim::SERIAL),
        "no mappings record stands"
    );
    for serial in ["", "vol 0", "vol0\n", "vol=0", "vol0\u{e9}"] {
        let line = super::record::identity(base, serial, "nvme1n1");
        state::publish(&cycle.held(), super::record::IDENTITY, line.as_bytes()).unwrap();
        let refused = serial_held(dir, base);
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("the identity record's serial")),
            "{serial:?}: {refused:?}"
        );
    }
    let line = super::record::identity(base, "vol-0Ab", "nvme1n1");
    state::publish(&cycle.held(), super::record::IDENTITY, line.as_bytes()).unwrap();
    assert_eq!(serial_held(dir, base).as_deref(), Ok("vol-0Ab"));
}

#[test]
fn a_hit_s_reading_ahead_of_check_s_reading_at_its_receipt_gives_no_first_hit_time() {
    for (ahead, timed) in [(CHECK_US, true), (CHECK_US + 1, false)] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        cycle.filled(&mut rig, End::Clean);
        let mut first = true;
        let (warm, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
            Box::new(Planted {
                inner: call,
                plant: move |_: &Request, reply: &mut Reply| {
                    if let (true, Replied::Hit { at_us, .. }) = (first, &mut reply.replied) {
                        *at_us = at_us.map(|at| at + ahead);
                        first = false;
                    }
                },
            })
        });
        assert_eq!(warm.open, Opened::Warm);
        let value = result.unwrap();
        assert_eq!(verdict(&Ok(value.clone())), (true, warm.reason_code));
        let first_hit_ms = &value["first_hit_ms"];
        assert_eq!(first_hit_ms.is_u64(), timed, "{ahead} us ahead: {value}");
    }
}

#[test]
fn a_hit_s_reading_before_check_s_reading_ahead_of_its_request_gives_no_first_hit_time() {
    for (before, timed) in [(STEP_US, true), (STEP_US + 1, false)] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        cycle.filled(&mut rig, End::Clean);
        let mut first = true;
        let (warm, result) = cycle.checked(&mut rig, Event::Plain, None, |call| {
            cycle.clock.set(cycle.clock.get() + 2 * STEP_US);
            Box::new(Planted {
                inner: call,
                plant: move |_: &Request, reply: &mut Reply| {
                    if let (true, Replied::Hit { at_us, .. }) = (first, &mut reply.replied) {
                        *at_us = at_us.map(|at| at - before);
                        first = false;
                    }
                },
            })
        });
        assert_eq!(warm.open, Opened::Warm);
        let value = result.unwrap();
        assert_eq!(verdict(&Ok(value.clone())), (true, warm.reason_code));
        let first_hit_ms = &value["first_hit_ms"];
        let pattern = pattern();
        let misses_ahead = (0..KEYS)
            .take_while(|&key| pattern.fate(key) == Fate::Invalidated)
            .count() as u64;
        let since_start = timed.then_some((2 * STEP_US + misses_ahead * CHECK_US) / 1_000);
        assert_eq!(
            first_hit_ms.as_u64(),
            since_start,
            "{before} us before: {value}"
        );
    }
}

#[test]
fn a_clock_check_cannot_read_ahead_of_a_request_or_at_a_receipt_nulls_the_span_that_reading_bounds()
{
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    dropped_then_admitted(&cycle, &mut rig);
    let (admitted, values) = cycle.tenure(&mut rig, End::Clean, |call| {
        let call = call.unwrap();
        [None, Some(true), Some(false)].map(|unreadable| {
            let mut readable = at_a_send_then_at_its_receipt(Rc::clone(&cycle.clock));
            let mut sending = false;
            let mut now = || {
                sending = !sending;
                readable().filter(|_| unreadable != Some(sending))
            };
            cycle
                .judged_by(Event::Plain, None, Some(&mut *call), &mut now)
                .unwrap()
        })
    });
    assert_eq!((admitted.open, admitted.owner_file), (Opened::Cold, false));
    let spans = values.each_ref().map(|value| {
        assert_eq!(value["ok"].as_bool(), Some(true), "{value}");
        (value["first_hit_ms"].is_u64(), value["refill_s"].is_f64())
    });
    assert_eq!(
        spans,
        [(true, true), (false, true), (false, false)],
        "every reading, none ahead of a request, none at a receipt: {values:?}"
    );
}

#[test]
fn a_check_reads_the_cycle_s_clock_at_each_send_hit_and_receipt_and_no_reading_is_below_the_one_before()
 {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let readings = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (stamped, read) = (Rc::clone(&readings), Rc::clone(&readings));
    let (warm, result) = cycle.tenure(&mut rig, End::Clean, |call| {
        let mut planted = Planted {
            inner: call.unwrap(),
            plant: move |_: &Request, reply: &mut Reply| {
                if let Replied::Hit { at_us, .. } = &reply.replied {
                    stamped.borrow_mut().extend(*at_us);
                }
            },
        };
        let mut fixture = at_a_send_then_at_its_receipt(Rc::clone(&cycle.clock));
        let mut now = || {
            let reading = fixture();
            read.borrow_mut().extend(reading);
            reading
        };
        cycle.judged_by(Event::Plain, None, Some(&mut planted), &mut now)
    });
    assert_eq!(warm.open, Opened::Warm);
    assert_eq!(verdict(&result), (true, warm.reason_code));
    let pattern = pattern();
    let hits = (0..KEYS)
        .filter(|&key| pattern.fate(key) != Fate::Invalidated)
        .count();
    let readings = readings.borrow();
    assert_eq!(
        readings.len(),
        2 * KEYS as usize + hits,
        "a send and a receipt for every key and the owner's reading of every hit: {readings:?}"
    );
    assert!(readings.is_sorted(), "{readings:?}");
}

#[test]
fn a_hit_of_other_bytes_or_of_a_stale_version_is_passed_over_for_the_first_hit_time() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let hits: Vec<u64> = (0..KEYS)
        .filter(|&key| pattern.fate(key) != Fate::Invalidated)
        .collect();
    let (last, ahead) = hits.split_last().unwrap();
    let fates = |fate| {
        ahead
            .iter()
            .filter(|&&key| pattern.fate(key) == fate)
            .count()
    };
    assert!(fates(Fate::Once) > 0 && fates(Fate::Twice) > 0, "{hits:?}");
    let (last, planted) = (*last, self::pattern());
    let (warm, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, reply: &mut Reply| {
                let Replied::Hit { version, bytes, .. } = &mut reply.replied else {
                    return;
                };
                match planted.fate(request.key) {
                    _ if request.key == last => {}
                    Fate::Twice => (*version, *bytes) = (1, planted.content(request.key, 1)),
                    _ => bytes[0] ^= 1,
                }
            },
        })
    });
    assert_eq!(warm.open, Opened::Warm);
    let value = result.unwrap();
    assert_eq!(verdict(&Ok(value.clone())), (false, "check:1".to_owned()));
    assert_eq!(
        value["first_hit_ms"].as_u64(),
        Some(hits.len() as u64 + last * CHECK_US / 1_000),
        "the first counted hit is the last key's: {value}"
    );
}

#[test]
fn a_refilled_key_whose_next_read_hits_other_bytes_or_a_stale_version_leaves_refill_s_null() {
    let planted = pattern();
    let twice = key_of(Fate::Twice);
    for (stale, code) in [
        (None, None),
        (Some(false), Some("check:1")),
        (Some(true), Some("check:1")),
    ] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        dropped_then_admitted(&cycle, &mut rig);
        let mut refilled = false;
        let content = planted.content(twice, 1);
        let (admitted, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
            Box::new(Planted {
                inner: call,
                plant: move |request: &Request, reply: &mut Reply| {
                    refilled |= request.op == Op::Fill;
                    let Replied::Hit { version, bytes, .. } = &mut reply.replied else {
                        return;
                    };
                    match stale {
                        Some(true) if refilled && request.key == twice => {
                            (*version, *bytes) = (1, content.clone());
                        }
                        Some(false) if refilled && request.key == twice => bytes[0] ^= 1,
                        _ => {}
                    }
                },
            })
        });
        assert_eq!((admitted.open, admitted.owner_file), (Opened::Cold, false));
        let value = result.unwrap();
        let reason = code.map_or(admitted.reason_code, str::to_owned);
        assert_eq!(verdict(&Ok(value.clone())), (code.is_none(), reason));
        assert!(value["first_hit_ms"].is_u64(), "{stale:?}: {value}");
        let refill_s = &value["refill_s"];
        assert_eq!(refill_s.is_f64(), stale.is_none(), "{stale:?}: {value}");
    }
}

#[test]
fn a_ledger_append_that_fails_behind_an_acknowledgment_ends_fill_and_check_with_no_row() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    let acked = Rc::new(Cell::new(0u32));
    let seen = Rc::clone(&acked);
    let (_, filled) = cycle.tenure(&mut rig, End::Clean, |call| {
        let mut counted = Planted {
            inner: call.unwrap(),
            plant: move |_: &Request, reply: &mut Reply| {
                seen.set(seen.get() + u32::from(reply.replied == Replied::Acked));
            },
        };
        let held = (&header(&cycle.base), cycle.session());
        super::ledger::FAILED_SYNCS.set(1);
        fill(&mut counted, cycle.dir(), held, &cycle.pattern)
    });
    assert_eq!(filled, Err("the ledger: InputOutputError".to_owned()));
    assert_eq!(acked.get(), 1, "fill ends at the first failed append");
    assert!(cycle.ledger().0.lines.is_empty());

    let (cycle, arena) = (Cycle::beside(), self::arena());
    let mut rig = self::rig(&arena);
    dropped_then_admitted(&cycle, &mut rig);
    let before = std::fs::read(cycle.dir().join(LEDGER)).unwrap();
    let refills = Rc::new(Cell::new(0u32));
    let seen = Rc::clone(&refills);
    let (cold, result) = cycle.checked(&mut rig, Event::Plain, None, move |call| {
        Box::new(Planted {
            inner: call,
            plant: move |request: &Request, _: &mut Reply| {
                if request.op == Op::Fill {
                    seen.set(seen.get() + 1);
                    super::ledger::FAILED_SYNCS.set(u32::from(seen.get() == 1));
                }
            },
        })
    });
    assert_eq!(cold.open, Opened::Cold);
    assert_eq!(result, Err("the ledger: InputOutputError".to_owned()));
    assert_eq!(refills.get(), 1, "check ends at the first failed append");
    assert_eq!(std::fs::read(cycle.dir().join(LEDGER)).unwrap(), before);
}

#[test]
fn a_book_one_byte_short_of_a_row_s_room_sends_no_request_in_fill_and_in_check() {
    use super::ledger::{Line, MAX_LEDGER};
    let scratch = Scratch::new();
    let path = scratch.path().join("book");
    let file = || {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap()
    };
    let row = |key, version, session| {
        let line = Line {
            seq: 0,
            op: Op::Fill,
            key,
            version,
            session,
        };
        serde_json::to_string(&line).unwrap().len() as u64 + 1
    };
    let size = Err("the line would take the ledger past its size".to_owned());
    let pattern = pattern();
    let first = pattern.acts()[0];
    let len = MAX_LEDGER - row(first.key, first.version, COUNTED);
    let mut counted = Counted(0);
    let mut short = Book::unlocked(file(), &path, KEYS, len + 1);
    let sent = super::exercise::filled(&mut counted, &mut short, COUNTED, &pattern);
    assert_eq!((sent, counted.0), (size.clone(), 0));
    file().set_len(len).unwrap();
    let mut exact = Book::unlocked(file(), &path, KEYS, len);
    let sent = super::exercise::filled(&mut counted, &mut exact, COUNTED, &pattern);
    assert_eq!(
        (sent, counted.0),
        (size.clone(), 1),
        "the row that fits is sent, and the next is not"
    );

    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    dropped_then_admitted(&cycle, &mut rig);
    let refills = Rc::new(Cell::new(0u32));
    let seen = Rc::clone(&refills);
    let (cold, result) = cycle.tenure(&mut rig, End::Clean, |call| {
        let mut counted = Planted {
            inner: call.unwrap(),
            plant: move |request: &Request, _: &mut Reply| {
                seen.set(seen.get() + u32::from(request.op == Op::Fill));
            },
        };
        let noted = cycle.noted();
        let ledger = cycle.ledger().0;
        let key = (0..KEYS)
            .find(|&key| filled(&ledger, key).is_some())
            .unwrap();
        let version = filled(&ledger, key).unwrap();
        let len = MAX_LEDGER - row(key, version, noted.session.unwrap()) + 1;
        let mut short = Book::unlocked(file(), &path, KEYS, len);
        let scene = Scene {
            pattern: &pattern,
            open: &noted,
            clean: false,
            event: Event::Plain,
            peer: None,
            start_us: None,
        };
        check(
            &scene,
            (ledger, &mut short),
            Some(&mut counted),
            &mut || Some(9),
        )
    });
    assert_eq!(cold.open, Opened::Cold);
    assert_eq!((result.map(drop), refills.get()), (size, 0));
}

#[test]
fn the_owner_s_limit_leaves_an_eighth_at_or_above_its_rig_s_patience_for_a_close() {
    use super::exercise::stoppable;
    use crate::storage::warm_cycle::{Patience, Rig};
    type Bound<'a, 'l> = super::device::Spdk<'a, 'l>;
    let Patience::Wall(patience) = <Bound<'_, '_> as Rig<'_>>::PATIENCE else {
        panic!("the rig over a bound volume waits by wall time");
    };
    let least = patience.as_secs() * 16;
    assert_eq!(patience.subsec_nanos(), 0, "{patience:?}");
    let refused = format!(
        "KESTRIKE_CELL_LIMIT_S: {}: an eighth of the limit holds twice the rig's patience, Wall({}s)",
        least - 1,
        patience.as_secs()
    );
    assert_eq!(stoppable::<Bound<'_, '_>>(least - 1), Err(refused));
    assert_eq!(stoppable::<Bound<'_, '_>>(least), Ok(()));
    assert_eq!(stoppable::<Bound<'_, '_>>(u64::MAX), Ok(()));
    assert!(USAGE.contains(&format!("below {least} on a bound volume")));
    assert_eq!(stoppable::<Sim<'_>>(1), Ok(()));
    let sixteenth_of_a_second = std::time::Duration::from_nanos(62_500_000);
    let one_more = sixteenth_of_a_second + std::time::Duration::from_nanos(1);
    assert!(super::exercise::closes(
        1,
        Patience::Wall(sixteenth_of_a_second)
    ));
    assert!(!super::exercise::closes(1, Patience::Wall(one_more)));
}

#[test]
fn a_refused_record_that_names_a_session_leaves_the_reads_unpinned_and_a_hit_fails_rule_5() {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    superseded_by_a_later_generation(&cycle, &mut rig, End::Clean);
    let (returned, _) = cycle.checked(&mut rig, Event::Return, None, plain);
    assert_eq!(
        (returned.open, returned.reason_code.as_str()),
        (Opened::Refused, STALE)
    );
    let noted = (returned.session).expect("the refused record names the session its open drew");
    let pattern = pattern();
    let scene = Scene {
        pattern: &pattern,
        open: &returned,
        clean: true,
        event: Event::Return,
        peer: None,
        start_us: Some(0),
    };
    for hits in [false, true] {
        let (ledger, mut book) = cycle.ledger();
        let versions = (0..KEYS).map(|key| filled(&ledger, key).filter(|_| hits));
        let mut owner = Hitting {
            reads: 0,
            others: 0,
            session: noted + 2,
            versions: versions.collect(),
        };
        let answered = check(&scene, (ledger, &mut book), Some(&mut owner), &mut || {
            Some(u64::MAX)
        });
        let expected = match hits {
            false => (true, STALE.to_owned()),
            true => (false, "check:5".to_owned()),
        };
        assert_eq!(verdict(&answered), expected, "hits: {hits}");
        assert_eq!((owner.reads, owner.others), (KEYS, 0));
    }
}

#[test]
fn a_clean_end_record_with_no_accepted_open_or_with_no_start_is_refused_by_clean() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), &cycle.base);
    let judged = Opening {
        open: Opened::Cold,
        reason_code: "Open".to_owned(),
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file: false,
        run: base.run.clone(),
        cycle: base.cycle,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: super::rules::Composition::Fixture,
        clock: super::rules::Clock::Scripted,
    };
    let refused = super::owner::OpenRecord {
        open: Opened::Refused,
        reason: None,
        reason_code: "Layout".to_owned(),
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file: false,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let start = |ordinal| start_record(base, ordinal, BOOT, (5, None, None), true);
    let ended = |ordinal, ended| cycle.publish("end", ordinal, &end_record(base, ordinal, ended));
    let read = || clean(dir, 9, &judged, base);
    let unopened = "reads a clean stop of a start with no accepted open";

    cycle.publish("start", 1, &start(1));
    cycle.publish("tenure", 1, &tenure_record(base, 1));
    ended(1, Ended::Failed);
    assert_eq!(read(), Ok(false), "a start that entered and left no open");
    ended(1, Ended::Clean);
    let no_open = read();
    assert!(
        no_open
            .as_ref()
            .is_err_and(|error| error.contains(unopened)),
        "a clean end record beside no open record: {no_open:?}"
    );
    let pending = |ordinal| {
        let text = super::exercise::pending_end_record(base, ordinal);
        cycle.publish("end", ordinal, &text);
    };
    pending(1);
    let no_open = read();
    assert!(
        no_open
            .as_ref()
            .is_err_and(|error| error.contains(unopened)),
        "a pending clean end record beside no open record: {no_open:?}"
    );
    ended(1, Ended::Failed);

    let accepted = super::owner::OpenRecord {
        open: Opened::Cold,
        reason_code: "Open".to_owned(),
        ..refused.clone()
    };
    cycle.publish("start", 2, &start(2));
    cycle.publish("open", 2, &open_record(base, 2, &accepted));
    ended(2, Ended::Clean);
    assert_eq!(read(), Ok(true), "an accepted open that ended clean");

    cycle.publish("start", 3, &start(3));
    cycle.publish("open", 3, &open_record(base, 3, &refused));
    ended(3, Ended::Failed);
    assert_eq!(read(), Ok(true), "a refused start is passed by");
    ended(3, Ended::Clean);
    let refused_open = read();
    assert!(
        refused_open
            .as_ref()
            .is_err_and(|error| error.contains(unopened)),
        "a clean end record beside a refused open: {refused_open:?}"
    );
    pending(3);
    let refused_open = read();
    assert!(
        refused_open
            .as_ref()
            .is_err_and(|error| error.contains(unopened)),
        "a pending clean end record beside a refused open: {refused_open:?}"
    );
    ended(3, Ended::Failed);

    ended(4, Ended::Failed);
    assert_eq!(
        read(),
        Err("no start record stands".to_owned()),
        "an end record with no start record"
    );
}

#[test]
fn an_owner_below_the_ledger_s_last_session_of_its_own_generation_is_refused_under_replace_and_cut_ahead_of_any_request()
 {
    let (cycle, arena) = (Cycle::new(), arena());
    let mut rig = rig(&arena);
    dropped_then_admitted(&cycle, &mut rig);
    let requests = Rc::new(Cell::new(0u32));
    let seen = Rc::clone(&requests);
    let path = cycle.dir().join(LEDGER);
    let (cold, (own, checks, before)) = cycle.tenure(&mut rig, End::Clean, |call| {
        let own = cycle.noted().session.unwrap();
        let (ledger, mut book) = cycle.ledger();
        let key = (0..KEYS)
            .find(|&key| filled(&ledger, key).is_some())
            .unwrap();
        let version = filled(&ledger, key).unwrap();
        book.append(Op::Fill, key, version, own + 2).unwrap();
        drop(book);
        let before = std::fs::read(&path).unwrap();
        let mut counted = Planted {
            inner: call.unwrap(),
            plant: move |_: &Request, _: &mut Reply| seen.set(seen.get() + 1),
        };
        let checks = [(Event::Replace, "replace"), (Event::Cut, "cut")]
            .map(|(event, word)| (cycle.judged(event, None, Some(&mut counted)), word));
        (own, checks, before)
    });
    assert_eq!(
        (cold.open, cold.generation),
        (Opened::Cold, Some(own >> 32))
    );
    for (result, word) in checks {
        let older =
            format!("a line under a session above the judged open's, at a check of a {word}");
        assert_eq!(result, Err(older));
    }
    assert_eq!(requests.get(), 0);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn an_owner_below_the_ledger_s_last_session_is_judged_with_no_refill_under_return_and_successor() {
    for (event, code) in [(Event::Return, "check:5"), (Event::Successor, "check:6")] {
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        dropped_then_admitted(&cycle, &mut rig);
        let refills = Rc::new(Cell::new(0u32));
        let seen = Rc::clone(&refills);
        let path = cycle.dir().join(LEDGER);
        let (cold, (judged, before)) = cycle.tenure(&mut rig, End::Clean, |call| {
            let own = cycle.noted().session.unwrap();
            let (ledger, mut book) = cycle.ledger();
            let key = (0..KEYS)
                .find(|&key| filled(&ledger, key).is_some())
                .unwrap();
            let version = filled(&ledger, key).unwrap();
            book.append(Op::Fill, key, version, own + 2).unwrap();
            drop(book);
            let before = std::fs::read(&path).unwrap();
            let mut counted = Planted {
                inner: call.unwrap(),
                plant: move |request: &Request, _: &mut Reply| {
                    if request.op == Op::Fill {
                        seen.set(seen.get() + 1);
                    }
                },
            };
            (cycle.judged(event, None, Some(&mut counted)), before)
        });
        assert_eq!(cold.open, Opened::Cold, "{code}");
        let result = judged.expect(code);
        assert_eq!(result["ok"], false, "{code}: {result}");
        assert_eq!(result["reason_code"], code, "{result}");
        assert_eq!(result["refill_s"], Value::Null, "{code}: {result}");
        assert_eq!(refills.get(), 0, "{code}: no refill is asked");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{code}");
    }
}

#[test]
fn an_owner_s_class_of_no_byte_is_refused_by_local_new() {
    let (scratch, arena) = (Scratch::new(), arena());
    let mut rig = rig(&arena);
    let (dir, shape) = (scratch.path(), shape());
    let storages = Storages::default();
    let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let empty = super::ops::Class {
        metadata: 0,
        body: 0,
    };
    let classes = [classes()[0], empty];
    assert!(Local::new(&mut rig, &mut tenure, SEED, &classes).is_none());
    assert!(Local::new(&mut rig, &mut tenure, SEED, &shape.classes).is_some());
    clean_stop(&mut rig, tenure, &mut || Ok(())).unwrap();
}

#[test]
fn a_read_that_ends_in_the_drain_keeps_no_bytes_for_its_discarded_reply() {
    let (cycle, arena) = (Cycle::under(state_scratch()), arena());
    let mut rig = rig(&arena);
    cycle.filled(&mut rig, End::Clean);
    let pattern = pattern();
    let key = (0..KEYS)
        .find(|&key| pattern.fate(key) != Fate::Invalidated && pattern.class(key) == 1)
        .unwrap();
    let length = classes()[1].staged();
    let mut served = |read: bool| {
        let (dir, shape) = (cycle.dir(), shape());
        let storages = Storages::default();
        let (_, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
        let request = Request {
            op: Op::Get,
            key,
            version: 0,
            class: 1,
        };
        let mut client = one_request(dir, request);
        let requested = move || !read || client();
        let before = crate::instrument::allocated_bytes();
        let served = super::exercise::serve(
            &mut rig,
            dir,
            (&shape, SEED),
            (&cycle.base.run, cycle.base.cycle),
            tenure.unwrap(),
            requested,
            (|| Some(0), || true, 60),
        );
        let allocated = crate::instrument::allocated_bytes() - before;
        assert!(served.is_ok(), "{:?}", served.err().map(|cut| cut.what));
        allocated
    };
    let (idle, read) = (served(false), served(true));
    assert!(
        read < idle + length,
        "{read} bytes with a read of {length} bytes in the drain, {idle} with none"
    );
}

/// The entries that the draw and the take of one authority add to a state directory that holds a mappings file
/// and the owner lock. The directory stands beside the test executable, where the store admits it.
fn drawn_names() -> Vec<String> {
    use super::binding::{OwnerLock, Record};
    let scratch = super::device_tests::BuildScratch::new();
    let dir = scratch.path();
    Record::sample().write(&scratch.anchored());
    let mut lock = OwnerLock::acquire(dir).unwrap();
    let names = || -> std::collections::BTreeSet<String> {
        let entries = std::fs::read_dir(dir).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.collect()
    };
    let before = names();
    for draw in super::device::authorities(&mut lock, 1) {
        assert!(draw.unwrap().take(&lock).is_ok(), "the authority's take");
    }
    names().difference(&before).cloned().collect()
}

#[test]
fn an_owner_s_tenure_on_a_stand_in_writes_the_names_its_reserve_lists() {
    use super::binding::OwnerLock;
    use super::commands::{announced, end_published, entered, held_last, taken, yielded};
    use super::exercise::{OWNER_REMAINDER, OWNER_RESERVE};
    use std::collections::BTreeSet;
    const BOOT: &str = super::binding::BOOT;
    let _quiet = super::binding::spawn_quiet();
    let (scratch, arena) = (state_scratch(), arena());
    let mut rig = rig(&arena);
    let (dir, shape, base) = (scratch.path(), shape(), base(scratch.path()));
    let start = start_record(&base, 1, BOOT, (1, None, None), true);
    state::publish(
        &scratch.anchored(),
        &record_name("start", 1),
        start.as_bytes(),
    )
    .unwrap();
    let names = || -> BTreeSet<String> {
        let entries = std::fs::read_dir(dir).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.collect()
    };
    let lock = OwnerLock::acquire(dir).unwrap();
    let before = names();
    let seen = std::cell::RefCell::new(BTreeSet::new());
    let note = || seen.borrow_mut().extend(names());
    let lock = entered(&base, 1, lock, None).unwrap();
    note();
    let (lock, ()) = held_last(&base, 1, (lock, ()), |()| Ok(())).unwrap();
    taken(dir, 1, BOOT, true).unwrap();
    note();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    assert!(announced(&base, 1, &record, "a digest").is_ok());
    note();
    let mut client = one_fill(dir, key_of(Fate::Once));
    let requested = || {
        note();
        client()
    };
    let served = super::exercise::serve(
        &mut rig,
        dir,
        (&shape, SEED),
        (&base.run, base.cycle),
        tenure.unwrap(),
        requested,
        (|| Some(0), || true, 60),
    );
    assert!(served.is_ok(), "{:?}", served.err().map(|cut| cut.what));
    note();
    let release = |lock: OwnerLock| -> Result<(), String> {
        drop(lock);
        Ok(())
    };
    let hold = |_: &Path| panic!("a proven stop holds no process");
    let custody = (1, Some(BOOT.to_owned()), true);
    let stopped = super::measure::Stopped::Clean;
    assert!(yielded(dir, custody, stopped, lock, release, hold));
    assert_eq!(end_published(&base, 1, Ended::Clean), 0);
    note();
    let wrote: Vec<String> = seen.borrow().difference(&before).cloned().collect();
    let listed = [
        "cell-end.1",
        "cell-open.1",
        "cell-owner",
        "cell-owner-scope",
        "cell-ready.1",
        "cell-tenure.1",
        "cell-took.1",
        "cell-unstopped",
        "owner.sock",
    ];
    assert_eq!(
        wrote, listed,
        "the names of a tenure whose release is a stand-in"
    );
    let left: Vec<String> = names().difference(&before).cloned().collect();
    let kept = [
        "cell-end.1",
        "cell-open.1",
        "cell-owner",
        "cell-owner-scope",
        "cell-ready.1",
        "cell-tenure.1",
    ];
    assert_eq!(left, kept, "the entries a clean tenure leaves");
    let handed = ".create(descriptor_path(&state).join(HANDOFF))?;";
    let release = include_str!("binding.rs").matches(handed).count();
    assert_eq!(release, 1, "the release's handoff directory");
    let store = drawn_names();
    assert_eq!(
        store,
        [crate::soak::STORE_DIR],
        "the names of an authority's draw"
    );
    let behind = wrote.len() - 1 + release + store.len() + 1;
    assert_eq!(behind, OWNER_REMAINDER, "behind the attach");
    assert_eq!(behind + 2, OWNER_RESERVE, "with the tenure record");
}

#[test]
fn a_cycle_whose_root_names_another_directory_publishes_its_records_into_the_directory_it_holds() {
    let cycle = Cycle::beside();
    let root = cycle.dir().to_owned();
    let held = super::device_tests::beside_a_substitute(&root, Path::new(""), || {
        cycle.publish("open", 1, "{}\n");
    });
    for name in [record_name("open", 1), record_name("tenure", 1)] {
        assert!(held.contains(&name.clone().into()), "{name}: {held:?}");
    }
}

#[test]
fn a_generation_that_returns_behind_a_later_one_is_refused_as_a_stale_session() {
    let rows = [
        (true, 1, false),
        (true, 1, true),
        (true, 2, false),
        (true, 2, true),
        (false, 1, false),
        (false, 1, true),
        (false, 2, false),
        (false, 2, true),
    ];
    for (clean, later, checked) in rows {
        let row = format!("clean {clean}, later {later}, checked {checked}");
        let (cycle, arena) = (Cycle::new(), arena());
        let mut rig = rig(&arena);
        let own = rig.generation;
        let end = if clean { End::Clean } else { End::Dropped };
        let first = cycle.filled(&mut rig, end);
        rig.generation = own + later;
        let newer = match checked {
            true => cycle.checked(&mut rig, Event::Plain, None, plain).0,
            false => cycle.tenure(&mut rig, End::Clean, |_| ()).0,
        };
        assert_eq!(
            (newer.open, newer.generation),
            (Opened::Cold, Some(own + later)),
            "premise: the later generation opens the medium, {row}"
        );
        let last = cycle.ledger().0.lines.last().map(|line| line.session);
        assert_eq!(
            last == newer.session,
            checked && !clean,
            "premise: the later generation's refills alone put its session on the ledger's last line, {row}"
        );
        rig.generation = own;
        let (returned, result) = cycle.checked(&mut rig, Event::Plain, None, plain);
        assert_eq!(
            (returned.open, returned.reason_code.as_str()),
            (Opened::Refused, "StaleSession"),
            "{row}"
        );
        assert_eq!(returned.generation, first.generation, "{row}");
        let value = result.as_ref().expect("a check with no event");
        assert_eq!(value.get("order"), None, "{row}");
        assert_eq!(verdict(&result), (false, "check:open".to_owned()), "{row}");
        let (again, result) = cycle.checked(&mut rig, Event::Return, None, plain);
        assert_eq!(
            (again.open, again.reason_code.as_str()),
            (Opened::Refused, "StaleSession"),
            "{row}"
        );
        let value = result.expect("a check of a return");
        assert_eq!(
            verdict(&Ok(value.clone())),
            (true, "StaleSession".to_owned()),
            "{row}"
        );
        let order = if checked && !clean {
            "shown"
        } else {
            "unshown"
        };
        assert_eq!(value["order"], order, "{row}");
        let control = cycle.judged_under(Event::Return, Arm::Control);
        assert_eq!(verdict(&control), (false, "check:open".to_owned()), "{row}");
    }
}

/// The five lines are written out here by hand, for the run `made-run-1`, cycle 4 and start 1 of [`base`].
#[test]
fn an_end_record_reads_with_a_cause_and_without_one_and_a_cause_outside_its_form_is_no_end_record()
{
    use super::exercise::{caused_end_record, ended, ending, pending_end_record};
    const CLEAN: &str =
        "{\"cycle\":4,\"form\":1,\"ordinal\":1,\"run\":\"made-run-1\",\"status\":0}\n";
    const FAILED: &str =
        "{\"cycle\":4,\"form\":1,\"ordinal\":1,\"run\":\"made-run-1\",\"status\":1}\n";
    const PENDING: &str = concat!(
        "{\"cycle\":4,\"form\":1,\"ordinal\":1,\"pending\":true,",
        "\"run\":\"made-run-1\",\"status\":0}\n"
    );
    const CAUSED: &str = concat!(
        "{\"cause\":\"Exit::Rerun(ControllerEvent): DeviceRequest\",\"cycle\":4,\"form\":1,\"ordinal\":1,",
        "\"run\":\"made-run-1\",\"status\":1}\n"
    );
    const LAUNCHED: &str = concat!(
        "{\"cause\":\"Exit::Rerun(ControllerEvent): DeviceRequest\",\"cycle\":4,\"form\":1,",
        "\"launch\":\"0123456789abcdef0123456789abcdef\",\"ordinal\":1,\"run\":\"made-run-1\",\"status\":1}\n"
    );
    let id = "0123456789abcdef0123456789abcdef";
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), &cycle.base);
    assert_eq!(end_record(base, 1, Ended::Clean), CLEAN);
    assert_eq!(end_record(base, 1, Ended::Failed), FAILED);
    assert_eq!(pending_end_record(base, 1), PENDING);
    let lost = "Exit::Rerun(ControllerEvent): DeviceRequest";
    assert_eq!(caused_end_record(base, 1, lost).as_deref(), Some(CAUSED));
    let launched = Base {
        launch: Some(super::inputs::Launch {
            id: id.to_owned(),
            state: (1, 1),
        }),
        ..base.clone()
    };
    let stated = caused_end_record(&launched, 1, lost);
    assert_eq!(stated.as_deref(), Some(LAUNCHED));
    assert_eq!(ended(dir, 1, base), Ok(None), "no end record");
    let written = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_798_106_403_700);
    let lodge = |line: &str| {
        cycle.publish("end", 1, line);
        let path = dir.join(record_name("end", 1));
        let entry = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        entry.set_modified(written).unwrap();
    };
    for (line, status, claimed, cause) in [
        (CLEAN, 0, true, None),
        (FAILED, 1, false, None),
        (PENDING, 1, true, None),
        (CAUSED, 1, false, Some(lost.to_owned())),
        (LAUNCHED, 1, false, Some(lost.to_owned())),
    ] {
        lodge(line);
        assert_eq!(ending(dir, 1, base), Ok(Some((status, claimed))), "{line}");
        assert_eq!(end_status(dir, 1, base), Ok(Some(status)), "{line}");
        assert_eq!(
            ended(dir, 1, base),
            Ok(Some((
                cause,
                (line == LAUNCHED).then(|| id.to_owned()),
                written
            ))),
            "{line}"
        );
    }
    let longest = "c".repeat(256);
    let line = CAUSED.replace(lost, &longest);
    assert_eq!(
        caused_end_record(base, 1, &longest).as_deref(),
        Some(&*line)
    );
    lodge(&line);
    assert_eq!(
        ended(dir, 1, base),
        Ok(Some((Some(longest), None, written)))
    );
    assert_eq!(caused_end_record(base, 1, &"c".repeat(257)), None);
    assert_eq!(caused_end_record(base, 1, ""), None);
    let refused = Err("cell-end.1 is no record of this run, cycle and ordinal".to_owned());
    for (what, line) in [
        (
            "a cause of 257 bytes",
            CAUSED.replace(lost, &"c".repeat(257)),
        ),
        ("an empty cause", CAUSED.replace(lost, "")),
        ("a launch of another form", LAUNCHED.replace(id, "0123")),
        (
            "a cause that is a number",
            CAUSED.replace("\"Exit::Rerun(ControllerEvent): DeviceRequest\"", "7"),
        ),
        (
            "a cause that is null",
            CAUSED.replace("\"Exit::Rerun(ControllerEvent): DeviceRequest\"", "null"),
        ),
        (
            "a cause beside a clean status",
            CAUSED.replace("\"status\":1", "\"status\":0"),
        ),
        (
            "a cause beside the pending member",
            CAUSED.replace("\"ordinal\":1,", "\"ordinal\":1,\"pending\":true,"),
        ),
        (
            "a cause stated twice",
            CAUSED.replace("{\"cause\"", "{\"cause\":\"Exit::Stopped\",\"cause\""),
        ),
        (
            "a cause behind a space",
            CAUSED.replace("{\"cause\":", "{\"cause\": "),
        ),
        (
            "a caused line of another ordinal",
            CAUSED.replace("\"ordinal\":1", "\"ordinal\":2"),
        ),
        (
            "a caused line of another cycle",
            CAUSED.replace("\"cycle\":4", "\"cycle\":5"),
        ),
        (
            "a caused line of another run",
            CAUSED.replace("made-run-1", "made-run-2"),
        ),
        (
            "a caused line with no line feed",
            CAUSED.trim_end().to_owned(),
        ),
        (
            "a clean line of another run",
            CLEAN.replace("made-run-1", "made-run-2"),
        ),
    ] {
        lodge(&line);
        assert_eq!(ending(dir, 1, base), refused, "{what}");
        assert_eq!(ended(dir, 1, base), Ok(None), "{what}");
    }
}

/// Whether `token` is an identifier or a keyword.
fn worded(token: &str) -> bool {
    let mut letters = token.chars();
    letters
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && letters.all(|letter| letter.is_alphanumeric() || letter == '_')
}

/// Whether `text` has the form of a record's kind: lowercase words joined by hyphens.
fn kind_formed(text: &str) -> bool {
    let word = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase());
    text.split('-').all(word)
}

/// The text between the quotes of `token`, a plain string literal.
fn quoted(token: &str) -> Option<&str> {
    token.strip_prefix('"')?.strip_suffix('"')
}

/// The index behind the `>` that closes the angle bracket at `open`. The `>` of an arrow closes nothing.
fn angled(tokens: &[&str], open: usize) -> usize {
    let (mut depth, mut at) = (0_usize, open);
    loop {
        match tokens[at] {
            "<" => depth += 1,
            ">" if tokens[at - 1] != "-" => depth -= 1,
            _ => {}
        }
        at += 1;
        if depth == 0 {
            return at;
        }
    }
}

/// The token slices between the commas of the group that the bracket at `open` opens, and the index behind the
/// bracket that closes it. A comma inside an inner bracket, or inside the angle brackets of a type or of a
/// turbofish, splits nothing. In a parameter list, which `typed` tells, each `<` opens a type's arguments; in a
/// call's arguments the `<` behind `::` alone does.
fn grouped<'t, 's>(tokens: &'t [&'s str], open: usize, typed: bool) -> (Vec<&'t [&'s str]>, usize) {
    let (mut depth, mut angles, mut from, mut parts) = (0_usize, 0_usize, open + 1, Vec::new());
    for (at, token) in tokens.iter().enumerate().skip(open) {
        match *token {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth -= 1;
                if depth == 0 {
                    parts.extend((from < at).then(|| &tokens[from..at]));
                    return (parts, at + 1);
                }
            }
            "<" if typed || angles > 0 || tokens[at - 1] == "::" => angles += 1,
            ">" if angles > 0 && tokens[at - 1] != "-" => angles -= 1,
            "," if depth == 1 && angles == 0 => {
                parts.push(&tokens[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    unreachable!("a source closes each bracket that it opens")
}

/// A function of a source: its name, the names of its parameters behind a receiver, whether it takes a receiver,
/// and the tokens of its body.
struct Function<'t, 's> {
    name: &'s str,
    params: Vec<Option<&'s str>>,
    receiver: bool,
    body: &'t [&'s str],
}

fn functions<'t, 's>(tokens: &'t [&'s str]) -> Vec<Function<'t, 's>> {
    let mut found = Vec::new();
    for (at, window) in tokens.windows(3).enumerate() {
        let [key, name, next] = *window else { continue };
        if key != "fn" || !worded(name) {
            continue;
        }
        let open = match next {
            "<" => angled(tokens, at + 2),
            _ => at + 2,
        };
        if tokens.get(open) != Some(&"(") {
            continue;
        }
        let (params, mut behind) = grouped(tokens, open, true);
        let receiver = params.first().is_some_and(|first| {
            let pattern = first.iter().take_while(|token| **token != ":");
            pattern.into_iter().any(|token| *token == "self")
        });
        let named = params.iter().skip(usize::from(receiver));
        let params = named.map(|param| {
            let name = param.iter().copied().find(|token| *token != "mut");
            name.filter(|name| worded(name))
        });
        let params = params.collect();
        while tokens
            .get(behind)
            .is_some_and(|token| !["{", ";"].contains(token))
        {
            behind += 1;
        }
        let body = match tokens.get(behind) {
            Some(&"{") => &tokens[behind + 1..grouped(tokens, behind, false).1 - 1],
            _ => &tokens[..0],
        };
        found.push(Function {
            name,
            params,
            receiver,
            body,
        });
    }
    found
}

/// Each call in `tokens`: the called name, whether it is called as a method, and its arguments.
fn calls<'t, 's>(tokens: &'t [&'s str]) -> Vec<(&'s str, bool, Vec<&'t [&'s str]>)> {
    let mut found = Vec::new();
    for (at, name) in tokens.iter().enumerate() {
        if !worded(name) || (at > 0 && tokens[at - 1] == "fn") {
            continue;
        }
        let turbofish = tokens.get(at + 1) == Some(&"::") && tokens.get(at + 2) == Some(&"<");
        let open = match turbofish {
            true => angled(tokens, at + 2),
            false => at + 1,
        };
        if tokens.get(open) == Some(&"(") {
            let method = at > 0 && tokens[at - 1] == ".";
            found.push((*name, method, grouped(tokens, open, false).0));
        }
    }
    found
}

/// The kinds under which the sources of the cell and of the gated code name a record `cell-<kind>.<ordinal>`, each
/// with the first source that names it. The scan reads each Rust source of the two trees that is no file of cases.
/// A source names a kind in three ways. It gives [`record_name`] the kind as a text: a string literal, or a
/// constant of the two trees that holds one, found in the naming source, else beside it, else in either tree. It
/// gives such a text to a function that hands its own parameter on as the kind, to [`record_name`] or to another
/// such function, which the scan follows to the end. Or it spells the name whole in a format string,
/// `cell-<kind>.{..}`. A call counts for a function only where it gives as many arguments as that function takes,
/// a method's call for a function with a receiver and every other call for one without, and for the function of
/// its own source where that source holds one of the name.
///
/// The scan reads names and no types. A kind that reaches [`record_name`] only out of a list that a loop walks is
/// not read there, and is read where a source names it in one of the three ways; at this tree the lists of the
/// readers are walked so, and no writer publishes out of one.
fn record_kinds() -> std::collections::BTreeMap<String, String> {
    use crate::oracle::guard_tests::{literal_tokens, sources};
    let tests =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/storage/device/spdk/hardware_tests");
    let mut read = Vec::new();
    for tree in ["cell", "gated"] {
        sources(&tests, &tests.join(tree), &mut read);
    }
    let cases = |part: &str| {
        let stem = part.strip_suffix(".rs").unwrap_or(part);
        stem == "tests" || stem.ends_with("_tests")
    };
    read.retain(|(name, _)| !name.split('/').any(cases));
    read.sort();
    let files: Vec<(&str, Vec<&str>)> = (read.iter())
        .map(|(name, text)| (name.as_str(), literal_tokens(text)))
        .collect();
    let parsed: Vec<Vec<Function<'_, '_>>> =
        files.iter().map(|(_, tokens)| functions(tokens)).collect();
    // Each row of a name is a function that takes a kind: its source, the parameter that holds the kind, whether it
    // takes a receiver, and the count of its parameters.
    type Taking = (usize, usize, bool, usize);
    let mut taking: std::collections::BTreeMap<&str, Vec<Taking>> = Default::default();
    let own = parsed.iter().enumerate().flat_map(|(file, functions)| {
        let named = functions
            .iter()
            .filter(|function| function.name == "record_name");
        named.filter_map(move |function| {
            let kind = function
                .params
                .iter()
                .position(|param| *param == Some("kind"))?;
            Some((file, kind, function.receiver, function.params.len()))
        })
    });
    taking.insert("record_name", own.collect());
    assert_eq!(
        taking["record_name"].len(),
        1,
        "one function builds a record's name of a kind"
    );
    // The places of the kind among the arguments of a call of `name` in the source `file`.
    let placed = |taking: &std::collections::BTreeMap<&str, Vec<Taking>>,
                  file: usize,
                  (name, method, given): (&str, bool, usize)| {
        let own = parsed[file].iter().any(|function| function.name == name);
        let rows = taking.get(name).into_iter().flatten();
        let rows = rows.filter(move |(at, ..)| !own || *at == file);
        let fits = rows.filter_map(move |&(_, kind, receiver, params)| {
            (receiver == method && params == given).then_some(kind)
        });
        fits.collect::<Vec<usize>>()
    };
    let called: Vec<Vec<_>> = (parsed.iter())
        .map(|functions| {
            functions
                .iter()
                .map(|function| calls(function.body))
                .collect()
        })
        .collect();
    loop {
        let mut grown = Vec::new();
        for (file, functions) in parsed.iter().enumerate() {
            for (function, calls) in functions.iter().zip(&called[file]) {
                for (name, method, given) in calls {
                    for at in placed(&taking, file, (*name, *method, given.len())) {
                        let [passed] = given[at] else { continue };
                        let kind = function
                            .params
                            .iter()
                            .position(|param| *param == Some(*passed));
                        let row =
                            kind.map(|kind| (file, kind, function.receiver, function.params.len()));
                        let known = |row: &Taking| {
                            taking
                                .get(function.name)
                                .is_some_and(|rows| rows.contains(row))
                        };
                        grown.extend(
                            row.filter(|row| !known(row))
                                .map(|row| (function.name, row)),
                        );
                    }
                }
            }
        }
        if grown.is_empty() {
            break;
        }
        for (name, row) in grown {
            let rows = taking.entry(name).or_default();
            if !rows.contains(&row) {
                rows.push(row);
            }
        }
    }
    let constants: Vec<Vec<(&str, &str)>> = (files.iter())
        .map(|(_, tokens)| {
            let stated = |at: usize| {
                let typed = match &tokens[at + 2..] {
                    [":", "&", "'", "static", "str", "=", text, ..] => Some(text),
                    [":", "&", "str", "=", text, ..] => Some(text),
                    _ => None,
                };
                Some((tokens[at + 1], quoted(typed?)?))
            };
            let consts = (0..tokens.len().saturating_sub(2)).filter(|at| tokens[*at] == "const");
            consts.filter_map(stated).collect()
        })
        .collect();
    let directory = |file: usize| {
        files[file]
            .0
            .rsplit_once('/')
            .map_or("", |(directory, _)| directory)
    };
    let valued = |file: usize, name: &str| {
        let of = |keep: &dyn Fn(usize) -> bool| -> Vec<&str> {
            let kept = constants.iter().enumerate().filter(|(at, _)| keep(*at));
            let rows = kept.flat_map(|(_, rows)| rows.iter().filter(|(stated, _)| *stated == name));
            rows.map(|(_, value)| *value).collect()
        };
        let steps: [&dyn Fn(usize) -> bool; 3] = [
            &|at| at == file,
            &|at| directory(at) == directory(file),
            &|_| true,
        ];
        steps.into_iter().map(of).find(|values| !values.is_empty())
    };
    let mut found = std::collections::BTreeMap::new();
    for (file, (source, tokens)) in files.iter().enumerate() {
        let mut names = |kind: &str| {
            found
                .entry(kind.to_owned())
                .or_insert_with(|| (*source).to_owned());
        };
        for (name, method, given) in calls(tokens) {
            for at in placed(&taking, file, (name, method, given.len())) {
                let path = given[at]
                    .iter()
                    .enumerate()
                    .all(|(place, token)| match place % 2 {
                        0 => worded(token),
                        _ => *token == "::",
                    });
                match given[at] {
                    [text] if quoted(text).is_some_and(kind_formed) => names(quoted(text).unwrap()),
                    [.., constant] if path && !constant.chars().any(char::is_lowercase) => {
                        // A constant that no source of the two trees states as a text is named as it stands,
                        // so the case that sorts the kinds fails by it.
                        let values = valued(file, constant);
                        let values = values.unwrap_or_else(|| vec![*constant]);
                        values.into_iter().for_each(&mut names);
                    }
                    _ => {}
                }
            }
        }
        for text in tokens.iter().filter_map(|token| quoted(token)) {
            let spelled = text
                .strip_prefix("cell-")
                .and_then(|rest| rest.split_once(".{"));
            let spelled = spelled.filter(|(kind, rest)| {
                let held = rest.strip_suffix('}');
                let plain = |held: &str| {
                    held.bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
                };
                kind_formed(kind) && held.is_some_and(plain)
            });
            if let Some((kind, _)) = spelled {
                names(kind);
            }
        }
    }
    found
}

/// The kinds that an owner's process writes and [`OWNED`](super::exercise::OWNED) leaves out by its rule, each
/// with its writer: the tenure record, which each reader of the list reads beside the list, and four that an
/// owner's command leaves ahead of its entry, so that an entry of one shows no entered tenure.
const BESIDE_THE_LIST: [(&str, &str); 5] = [
    (
        "tenure",
        "the owner's entry under the owner lock, `entered` of `cell/commands.rs`",
    ),
    (
        "armed",
        "the gated owner's step ahead of its tenure record, `Armed::lodged`; `start` confirms it",
    ),
    (
        "takeover",
        "the gated owner's step ahead of its tenure record, `lodged` of `gated/takeover/form.rs`",
    ),
    (
        "process",
        "the command of the binding's gated owner ahead of its tenure, `recording` of `cell/binding/kinds/gated.rs`",
    ),
    (
        "cut-ring",
        "the gated owner's command ahead of its entry, `armed_in` of `gated/cut/mod.rs`: a mapped ring",
    ),
];

/// The kinds that a command publishes and no owner does, each with the command.
const COMMANDS: [(&str, &str); 17] = [
    ("start", "`start`, the record of the start that it launches"),
    (
        "check",
        "`check` and each gated check, the report that it files",
    ),
    ("reuse", "the gated `reuse`, its tally"),
    (
        "settle",
        "the gated `reuse` behind a kill, what the late completions settled",
    ),
    (
        "second-fill",
        "the gated `fill` of a returned host, its claim of the second fill",
    ),
    (
        "ask",
        "the gated `fill`, `reuse` and `check` of a crash, their ask of the owner's record",
    ),
    ("boundary", "the gated steps `mark`, `refused` and `probe`"),
    (
        "takeover-ask",
        "the takeover's commands `pending`, `successor`, `overwrite`, `readback` and `late`",
    ),
    ("handoff-ask", "`handoff`, what it asks of the first owner"),
    ("handoff-resolved", "`handoff_resolve`"),
    ("damage", "`damage`, the record of its step"),
    ("struck", "`damage`, its attempt"),
    ("generation", "the gated `replace` step and the zone loop"),
    (
        "intent",
        "`start` under the event `replace`, ahead of its bind",
    ),
    ("root", "the root step `blank`"),
    ("restored", "the root step `return`"),
    ("loop", "the zone loop"),
];

/// A record that only an entered owner writes counts in every reader of such records, which take their kinds from
/// [`OWNED`](super::exercise::OWNED). So each kind under which the sources name a record stands in that list, or
/// in one of the two lists of this case, which name the kinds that the list leaves out by its rule: those of an
/// owner's process that show no entered tenure, and those that a command publishes. A kind that a writer brings
/// and no list holds fails the case by its name and its first source, so the change that brings it sorts it: an
/// entered owner's into the list with its readers, and each other here with its writer. No list holds a kind twice
/// or one that no source names.
#[test]
fn each_kind_of_record_that_the_sources_name_stands_in_the_owner_s_list_or_is_sorted_here_with_its_writer()
 {
    use super::exercise::OWNED;
    let named = record_kinds();
    let beside = BESIDE_THE_LIST
        .iter()
        .chain(&COMMANDS)
        .map(|(kind, _)| *kind);
    let sorted: Vec<&str> = OWNED.into_iter().chain(beside).collect();
    let unsorted: Vec<String> = (named.iter())
        .filter(|(kind, _)| !sorted.contains(&kind.as_str()))
        .map(|(kind, source)| format!("cell-{kind}.<ordinal>, named in {source}"))
        .collect();
    assert_eq!(
        unsorted,
        Vec::<String>::new(),
        "a kind that no list sorts: an entered owner's joins `OWNED` and its readers, each other this case"
    );
    let unnamed: Vec<&str> = (sorted.iter().copied())
        .filter(|kind| !named.contains_key(*kind))
        .collect();
    assert_eq!(unnamed, Vec::<&str>::new(), "a kind that no source names");
    let mut once = sorted.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), sorted.len(), "a kind in two lists: {sorted:?}");
}
