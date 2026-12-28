//! Cases over the simulated reservation registry: the Reports a bounded owner sends, and what `window_ended` and `serving_member` return while its window stands, after it ends and after a withdrawal.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::super::super::device::{self, Bound, Sessions};
use super::super::super::device_tests::BuildScratch;
use super::super::super::phases::Bench;
use super::super::{Draw, OwnerLock, Record};
use super::{
    SERVING_WITHDRAWN, WINDOW_CLOSED, bounded_limits, draw_bounded, serving_member, window_ended,
};
use crate::bind::DeviceKind;
use crate::failover::evidence::Registrant;
use crate::failover::serving::{Operation, State};
use crate::storage::device::sim::SimControl;
use crate::storage::gate_fixture::{self, Control, Reserving, foreign, gate_log, own, ticks};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{
    BUFFER, DEPTH, ServingTime, TICK, device_with, open_stepping,
};
use crate::storage::{
    BufferArena, EngineBudget, ReservationLimits, ServingAuthority, Storage, Volume,
};

const PERIOD_US: u64 = 100_000;
const TURN_US: u64 = 10_000;

type Owned<'s, 'a> = Volume<'s, 'a, TestPlatform, Reserving>;
type Fixture<'s, 'a> = (&'s Storage<TestPlatform>, &'a BufferArena<TestPlatform>);

fn locked(record: &Record) -> (BuildScratch, OwnerLock) {
    let scratch = BuildScratch::new();
    record.write(&scratch.anchored());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    (scratch, lock)
}

/// The first authority a bench draws, with the limits the rig starts that session's driver under. `bounded` gives the bench the measure command's word.
fn drawn(bounded: bool) -> (ServingAuthority, ReservationLimits) {
    let (_scratch, mut lock) = locked(&Record::sample());
    let (env, arena) = (
        crate::native::Environment::detached(),
        gate_fixture::arena(),
    );
    let mut bench = Bound {
        sessions: Sessions::new(&mut lock),
        env: &env,
        arena: &arena,
        serial: String::new(),
        run: String::new(),
        cycle: 1,
        bytes: 0,
        depth: DEPTH,
        tick: super::super::super::super::TICK,
        bounded: false,
        budget: 0,
        unstopped: false,
        io: None,
        started: Vec::new(),
    };
    if bounded {
        bench.bounded();
    }
    bench.draw(1).expect("a draw");
    let session = bench.sessions.drawn.pop_front().expect("a session");
    drop(bench);
    let session = session.expect("a drawn session");
    let limits = session.limits().map_or_else(device::limits, Ok);
    let authority = session.take(&lock).expect("an authority").authority;
    (authority, limits.expect("limits"))
}

fn attached<'s, 'a>(
    (storage, arena): Fixture<'s, 'a>,
    (authority, limits): (ServingAuthority, ReservationLimits),
) -> (Owned<'s, 'a>, SimControl, Control) {
    let (disk, control) = device_with(7, BUFFER);
    let (disk, registry) = gate_fixture::reserving(disk);
    let clock = crate::storage::portable::scripted::ScriptedClock::trusted();
    let mut budget = EngineBudget::new(1 << 25);
    let disk = disk.with_limits(limits);
    let attached = Volume::attach(
        storage,
        arena,
        disk,
        clock,
        authority,
        DEPTH,
        TICK,
        &mut budget,
    );
    let volume = attached.map_err(|(error, _)| error).expect("attach");
    (volume, control, registry)
}

fn served<'s, 'a>(
    fixture: Fixture<'s, 'a>,
    drawn: (ServingAuthority, ReservationLimits),
) -> (Owned<'s, 'a>, SimControl, Control) {
    let (mut volume, control, registry) = attached(fixture, drawn);
    let turn = |volume: &mut Owned<'s, 'a>| {
        ticks(volume, &control, 1);
        assert_eq!(window_ended(volume), None);
    };
    open_stepping(&mut volume, |turns| turns < 4096, turn);
    (volume, control, registry)
}

/// A live bounded owner whose serving clock the case advances.
struct Owner<'s, 'a> {
    volume: Owned<'s, 'a>,
    control: SimControl,
    registry: Control,
    time: Rc<Cell<u64>>,
}

impl<'s, 'a> Owner<'s, 'a> {
    fn bounded(fixture: Fixture<'s, 'a>) -> Self {
        let _ = serving_member();
        let (mut volume, control, registry) = served(fixture, drawn(true));
        let time = Rc::new(Cell::new(volume.serving_now()));
        volume.set_serving_clock(Box::new(ServingTime(Rc::clone(&time))));
        Self {
            volume,
            control,
            registry,
            time,
        }
    }

    fn turn(&mut self, by_us: u64) -> Option<&'static str> {
        self.time.set(self.time.get() + by_us);
        ticks(&mut self.volume, &self.control, 1);
        window_ended(&mut self.volume)
    }

    /// Turns of `TURN_US` until the owner submits a Report, whose answer the registry then withholds. Returns that turn's reading.
    fn withheld(&mut self) -> u64 {
        let sent = self.registry.borrow().reports();
        while self.registry.borrow().reports() == sent {
            assert_eq!(self.turn(TURN_US), None);
        }
        self.registry.borrow_mut().budget = Some(0);
        self.time.get()
    }
}

/// Over one second of the serving clock, which the case advances in 100 turns of 10,000 us, the bounded owner submits ten Reports, each one period of 100,000 us behind the last, and serves at every look. The owner paces a Report from the reading at the last one's submit, so the readings alone decide the count and the gaps. The count starts after the open, so only submissions inside that second count.
#[test]
fn a_bounded_owner_sends_a_report_each_period_for_a_second_and_serves() {
    let fixture = (&gate_fixture::storage(), &gate_fixture::arena());
    let mut owner = Owner::bounded(fixture);
    let (begun, mut submits) = (owner.time.get(), Vec::new());
    let mut sent = owner.registry.borrow().reports();
    for turn in 0..100 {
        assert_eq!(owner.turn(TURN_US), None, "turn {turn}");
        let now = owner.registry.borrow().reports();
        if now != sent {
            assert_eq!(now, sent + 1, "one Report a turn at most");
            (sent, _) = (now, submits.push(owner.time.get() - begun));
        }
    }
    assert_eq!(submits.len(), 10, "{submits:?}");
    let spaced = (submits.windows(2)).all(|pair| pair[1] - pair[0] == PERIOD_US);
    assert!(spaced, "{submits:?}");
    assert_eq!(owner.volume.authority_state(), State::Serving);
    let token = owner.volume.serving_token();
    let admitted = owner.volume.admit_authority(Operation::Get, token);
    assert!(admitted.is_ok(), "{admitted:?}");
    let stated = serving_member().expect("the looks judged a Report window");
    assert_eq!(stated["period_us"], PERIOD_US);
    assert_eq!(stated["deadline_us"], 1_000_000);
    let reports = &stated["reports"];
    let ended = reports["ended"].as_u64().unwrap();
    assert!(
        ended >= 9,
        "nine of the ten had a turn behind them: {stated}"
    );
    assert_eq!(reports["given_up"], 0, "{stated}");
}

/// On the boot clock the bounded owner has a Report behind its open certified, and every look until then returns `None`. The case waits for that one Report and holds no count or gap to the host's scheduling: a window start moves only to the submit of a certified Report. An owner whose clock stands still sends none and never reaches its window's end, so the case gives the Report five seconds of the host's clock.
#[test]
fn a_bounded_owner_on_the_boot_clock_has_a_further_report_certified_and_serves() {
    let fixture = (&gate_fixture::storage(), &gate_fixture::arena());
    let _ = serving_member();
    let (mut volume, control, _registry) = served(fixture, drawn(true));
    let (begun, opened) = (Instant::now(), volume.serving_window().0);
    while volume.serving_window().0 == opened {
        let waited = begun.elapsed();
        assert!(waited < Duration::from_secs(5), "no Report in {waited:?}");
        ticks(&mut volume, &control, 1);
        assert_eq!(window_ended(&mut volume), None);
    }
    assert_eq!(volume.authority_state(), State::Serving);
    let stated = serving_member().expect("the looks judged a Report window");
    assert_eq!(stated["clock"], "boottime");
    assert!(stated["reports"]["ended"].as_u64() >= Some(1), "{stated}");
    assert_eq!(stated["reports"]["given_up"], 0, "{stated}");
}

/// The sessions a stand of `io2` draws come from `Sessions::new` with the rig's own limits. Their authority receives the gate's three commands and, over a quarter second of the boot clock, no further one.
#[test]
fn the_sessions_a_stand_of_io2_draws_send_the_gate_s_three_commands_alone() {
    let stand = include_str!("../../io2/stand.rs");
    assert_eq!(stand.matches("Sessions::new(self.lock)").count(), 2);
    assert_eq!(stand.matches(".bounded()").count(), 0);
    let fixture = (&gate_fixture::storage(), &gate_fixture::arena());
    let (authority, limits) = drawn(false);
    assert_eq!(Ok(limits), ReservationLimits::new(2, 2, 10, 10));
    let (mut volume, control, registry) = served(fixture, (authority, limits));
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_millis(250) {
        ticks(&mut volume, &control, 1);
        assert_eq!(window_ended(&mut volume), None);
    }
    assert_eq!(registry.borrow().log[..], gate_log());
    assert_eq!(volume.authority_state(), State::Serving);
}

/// The registry withholds one Report's answer past its deadline of 1,000,000 us and answers the next. The look returns `None` at every turn, the member counts one Report given up, and the window's start moves past the withheld submit.
#[test]
fn a_late_report_behind_which_a_clean_one_comes_is_given_up_and_ends_nothing() {
    let fixture = (&gate_fixture::storage(), &gate_fixture::arena());
    let mut owner = Owner::bounded(fixture);
    let submitted = owner.withheld();
    for turn in 0..105 {
        assert_eq!(owner.turn(TURN_US), None, "turn {turn}");
    }
    owner.registry.borrow_mut().budget = None;
    for turn in 0..3 {
        assert_eq!(owner.turn(TURN_US), None, "turn {turn} behind the release");
    }
    let start = owner.volume.serving_window().0;
    assert!(start > Some(submitted), "{start:?} against {submitted}");
    let stated = serving_member().expect("the looks judged a Report window");
    let reports = &stated["reports"];
    assert_eq!(reports["given_up"], 1, "{stated}");
    let (sent, ended) = (reports["sent"].as_u64(), reports["ended"].as_u64());
    assert!(sent > ended, "{stated}");
}

/// With every answer withheld, the look returns `None` at each turn whose reading is under the end of the window the last clean Report opened, and `window-closed` at the first reading at or past it.
#[test]
fn reports_withheld_until_the_window_has_ended_read_window_closed_at_its_end() {
    let fixture = (&gate_fixture::storage(), &gate_fixture::arena());
    let mut owner = Owner::bounded(fixture);
    owner.withheld();
    let end = owner.volume.serving_window().1.expect("an open window");
    let closed = loop {
        let ended = owner.turn(PERIOD_US);
        if owner.time.get() >= end {
            break ended;
        }
        assert_eq!(ended, None, "at {} under {end}", owner.time.get());
    };
    assert_eq!(closed, Some(WINDOW_CLOSED));
    assert_eq!(owner.volume.authority_state(), State::Serving);
}

/// A volume that passed its gate and was never formatted stays `Recovering`. With every answer withheld, the look reads `window-closed` at the first reading at or past the end of the window the gate's Report opened, and `None` under it.
#[test]
fn a_recovering_owner_whose_window_ends_reads_window_closed_at_its_end() {
    let fixture = (&gate_fixture::storage(), &gate_fixture::arena());
    let (mut volume, control, registry) = attached(fixture, drawn(true));
    while volume.serving_window().1.is_none() {
        ticks(&mut volume, &control, 1);
    }
    registry.borrow_mut().budget = Some(0);
    let end = volume.serving_window().1.expect("an open window");
    let time = Rc::new(Cell::new(volume.serving_now()));
    volume.set_serving_clock(Box::new(ServingTime(Rc::clone(&time))));
    let closed = loop {
        time.set(time.get() + PERIOD_US);
        ticks(&mut volume, &control, 1);
        assert_eq!(volume.authority_state(), State::Recovering);
        let ended = window_ended(&mut volume);
        if time.get() >= end {
            break ended;
        }
        assert_eq!(ended, None, "at {} under {end}", time.get());
    };
    assert_eq!(closed, Some(WINDOW_CLOSED));
}

/// A Report that shows another host as holder withdraws the owner, and the look reads `serving-withdrawn` within three periods.
#[test]
fn a_report_that_shows_another_holder_reads_serving_withdrawn() {
    let fixture = (&gate_fixture::storage(), &gate_fixture::arena());
    let mut owner = Owner::bounded(fixture);
    assert_eq!(owner.turn(TURN_US), None);
    {
        let mut registry = owner.registry.borrow_mut();
        registry.entries[0].holder = false;
        let (cntlid, pair) = (11, foreign());
        registry.entries.push(Registrant {
            cntlid,
            pair,
            holder: true,
        });
    }
    let ended = (0..30).find_map(|_| owner.turn(TURN_US));
    assert_eq!(ended, Some(SERVING_WITHDRAWN));
    assert_eq!(owner.volume.authority_state(), State::Withdrawn);
}

/// A Report whose answer the registry withholds for 30 turns stays the one Report outstanding. The member's longest answer time is the 31 turns from that Report's submit to the look behind its answer, and its longest gap between two window starts is the 31 turns the next Report waited ahead of its own submit.
#[test]
fn a_report_that_waits_behind_a_full_queue_shows_its_wait_in_the_longest_answer_time() {
    let fixture = (&gate_fixture::storage(), &gate_fixture::arena());
    let mut owner = Owner::bounded(fixture);
    for _ in 0..30 {
        assert_eq!(owner.turn(TURN_US), None);
    }
    owner.withheld();
    let sent = owner.registry.borrow().reports();
    for _ in 0..30 {
        assert_eq!(owner.turn(TURN_US), None);
        assert_eq!(owner.registry.borrow().reports(), sent, "one at a time");
    }
    owner.registry.borrow_mut().budget = None;
    for _ in 0..3 {
        assert_eq!(owner.turn(TURN_US), None);
    }
    let stated = serving_member().expect("the looks judged a Report window");
    assert_eq!(stated["answer_us"]["max"], 31 * TURN_US, "{stated}");
    assert_eq!(stated["answer_us"]["p99"], 31 * TURN_US, "{stated}");
    assert_eq!(stated["start_gap_us_max"], 31 * TURN_US, "{stated}");
    assert_eq!(serving_member(), None, "the member empties the tally");
}

/// On single reach the measure command's draw defers its take as every bench's draw does, so the kinds `nvme` and `hdd` attach the record-basis tenure and receive no reservation command.
#[test]
fn the_bounded_draw_of_nvme_and_of_hdd_is_the_deferred_draw_of_every_bench() {
    let single = [
        (DeviceKind::Nvme, "AWS1F2E3D4C5B6A7980", 0xcd01),
        (DeviceKind::Hdd, "vol0123456789abcdef0", 0x8061),
    ];
    for (kind, serial, device) in single {
        let mut record = Record::sample();
        let nvme = record.0.nvme.as_mut().expect("a volume");
        (nvme.kind, nvme.pci) = (kind, (0x1d0f, device));
        nvme.serial = serial.to_owned();
        let (_scratch, mut lock) = locked(&record);
        for drawn in [
            draw_bounded(&mut lock.0, own()),
            super::super::draw(&mut lock.0, own()),
        ] {
            assert!(matches!(drawn, Draw::Deferred { .. }), "{kind:?}");
        }
    }
}
