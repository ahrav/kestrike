//! These cases exercise SNAPSHOT-HOLD during warm-volume bring-up. Each owner start uses a fresh segment reader backed by a simulated daemon.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use super::*;
use crate::host::duties::roll_tests::Trigger;
use crate::host::serve::loop_tests::{HOST_CLOCK, HostClock};
use crate::storage::portable::Reading;
use crate::storage::portable::daemon_sim::{DaemonClock, Writer};
use crate::storage::warm_sim::ONE_READING;
use crate::storage::{PhysicalClock, Trust, Untrusted};

const MILLISECOND_NS: u64 = 1_000_000;
const SECOND_NS: u64 = 1_000 * MILLISECOND_NS;
const ROUND_NS: u64 = MILLISECOND_NS;
const BOOTED_NS: u64 = 100 * SECOND_NS;
const TICK_NS: u64 = 10 * MILLISECOND_NS;
const PAST_TICK_NS: u64 = 3 * MILLISECOND_NS;
const BOUND_NS: u64 = 2_500 * MILLISECOND_NS;
const WAITING: Trust = Trust::Untrusted(Untrusted::NoWriterUpdate);
const HELD_FOR_NO_UPDATE: &str =
    "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoWriterUpdate";
const HELD_FOR_ORDER: &str =
    "LoadRefusal::Unrestorable cause=Clock reason=WriterOrder sub_reason=UnorderedWriter";

type HostNs = Arc<AtomicU64>;

struct Logged {
    inner: Box<dyn PhysicalClock>,
    now: HostNs,
    reads: Rc<RefCell<Vec<(u64, Trust)>>>,
}

impl crate::storage::portable::clock_seal::Sealed for Logged {}

impl PhysicalClock for Logged {
    fn scale(&self) -> crate::storage::ClockScale {
        self.inner.scale()
    }

    fn read(&mut self) -> Reading {
        let reading = self.inner.read();
        let at = self.now.load(Ordering::Relaxed);
        self.reads.borrow_mut().push((at, reading.trust));
        reading
    }
}

#[derive(Debug, Default)]
struct Seen {
    constructed: u64,
    reads: Vec<(u64, Trust)>,
}

impl Seen {
    fn waited(&self) -> (u64, Vec<Trust>) {
        let (last, earlier) = self.reads.split_last().expect("a provider reading");
        let earlier = earlier.iter().map(|(_, trust)| *trust).collect();
        (last.0 - self.constructed, earlier)
    }
}

/// Each reader starts `PAST_TICK_NS` after the next coarse tick with `writer(instant)`, where `instant` is the reader's start time. Each host monotonic read advances the shared clock by `ROUND_NS` and returns its new value.
fn under<R>(
    now: &HostNs,
    writer: impl Fn(u64) -> Writer + 'static,
    body: impl FnOnce() -> R,
) -> (R, Seen) {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            HOST_CLOCK.with(|host| host.replace(None));
        }
    }
    let _cleared = Cleared;
    let reads = Rc::new(RefCell::new(Vec::new()));
    let constructed = Rc::new(Cell::new(0));
    let (clock, log, at) = (Arc::clone(now), Rc::clone(&reads), Rc::clone(&constructed));
    let rounds = Arc::clone(now);
    let host = HostClock {
        provider: Box::new(move || {
            let instant = (clock.load(Ordering::Relaxed) / TICK_NS + 1) * TICK_NS + PAST_TICK_NS;
            clock.store(instant, Ordering::Relaxed);
            at.set(instant);
            Box::new(Logged {
                inner: DaemonClock::constructed(&clock, writer(instant)),
                now: Arc::clone(&clock),
                reads: Rc::clone(&log),
            })
        }),
        monotonic: Box::new(move || rounds.fetch_add(ROUND_NS, Ordering::Relaxed) + ROUND_NS),
    };
    HOST_CLOCK.with(|slot| slot.replace(Some(host)));
    let ran = body();
    let seen = Seen {
        constructed: constructed.get(),
        reads: reads.borrow().clone(),
    };
    (ran, seen)
}

/// When `0 < gap_ns < period_ns`, the writer's next update falls `gap_ns` after reader construction.
fn running(period_ns: u64, gap_ns: u64, ordered: bool) -> impl Fn(u64) -> Writer {
    move |constructed| Writer {
        period_ns,
        phase_ns: (constructed + gap_ns) % period_ns,
        stops_ns: u64::MAX,
        tick_ns: TICK_NS,
        ordered,
    }
}

fn stopped(constructed: u64) -> Writer {
    Writer {
        period_ns: 100 * MILLISECOND_NS,
        phase_ns: 0,
        stops_ns: constructed - SECOND_NS,
        tick_ns: TICK_NS,
        ordered: true,
    }
}

fn first_trusted(period_ns: u64, gap_ns: u64) -> u64 {
    match gap_ns >= TICK_NS - PAST_TICK_NS {
        true => gap_ns,
        false => gap_ns + period_ns,
    }
}

fn stopped_volume(seed: u64) -> ((Shared, Media), Held) {
    let mut held = warm_objects();
    let (mut choices, mut reached) = (Choices::of(seed), Reached::default());
    let base = warm_volume_certified(0);
    let cycled = contained((seed, 0), || {
        cycle(base, &mut held, &mut choices, &mut reached)
    });
    let (volume, named, _) = cycled.expect("the earlier tenure");
    assert!(named.is_some(), "the record names a checkpoint");
    (volume, held)
}

fn start(
    volume: &(Shared, Media),
    now: &HostNs,
    writer: impl Fn(u64) -> Writer + 'static,
) -> (Opened, Option<Fell>, Seen) {
    let restart = || restart_falling(&volume.0, &volume.1, (false, &Start::Owner), 1);
    let ((opened, fell), seen) = under(now, writer, restart);
    (opened, fell, seen)
}

fn booted() -> HostNs {
    Arc::new(AtomicU64::new(BOOTED_NS))
}

fn judged(opened: &Opened, held: &Held) -> Result<(), String> {
    let Opened::Live { warm, served, .. } = opened else {
        return Err(format!("OPENS: the start ended {opened:?}"));
    };
    if !warm {
        return Err("PATH: the start opened cold".to_owned());
    }
    for n in KEYS {
        let wanted = (held.get(&n)).map_or(Got::Missing, |bytes| Got::Bytes(bytes.clone()));
        if served.get(&n) != Some(&wanted) {
            let got = served.get(&n);
            return Err(format!("LEDGER: object {n} reads {got:?}"));
        }
    }
    Ok(())
}

fn held_until(seen: &Seen, last: Trust) -> u64 {
    let (waited, earlier) = seen.waited();
    let waiting = !earlier.is_empty() && earlier.iter().all(|trust| *trust == WAITING);
    assert!(waiting, "the load was held: {seen:?}");
    assert_eq!(seen.reads.last().map(|read| read.1), Some(last), "{seen:?}");
    waited
}

#[test]
fn a_start_that_samples_inside_one_update_of_the_daemon_holds_its_load_and_opens_warm_with_the_whole_ledger()
 {
    let (volume, held) = stopped_volume(1);
    let cases = [
        (100 * MILLISECOND_NS, 90 * MILLISECOND_NS),
        (500 * MILLISECOND_NS, 490 * MILLISECOND_NS),
        (2 * SECOND_NS, 1_990 * MILLISECOND_NS),
        (2 * SECOND_NS, MILLISECOND_NS),
    ];
    for (period, gap) in cases {
        let copy = (copied_store(&volume.0), copied_media(&volume.1));
        let (opened, _, seen) = start(&copy, &booted(), running(period, gap, true));
        assert_eq!(judged(&opened, &held), Ok(()), "{period} {gap}: {seen:?}");
        let waited = held_until(&seen, Trust::Trusted);
        assert_eq!(waited, first_trusted(period, gap), "{period} {gap}");
    }
}

#[test]
fn the_start_behind_a_roll_holds_its_load_and_opens_warm_with_the_whole_ledger() {
    let mut held = warm_objects();
    let (mut choices, mut reached) = (Choices::of(7), Reached::default());
    let rolled = crate::host::serve::tests::inline(|| {
        let base = warm_volume_certified(0);
        let roll = Some(Trigger::Handoff);
        run_cycle(base, &mut held, &mut choices, &mut reached, roll)
    });
    let (volume, ..) = rolled.expect("the rolling tenure");
    let writer = running(SECOND_NS, SECOND_NS / 2, true);
    let (opened, _, seen) = start(&volume, &booted(), writer);
    assert_eq!(judged(&opened, &held), Ok(()), "{seen:?}");
    assert_eq!(held_until(&seen, Trust::Trusted), SECOND_NS / 2);
}

#[test]
fn a_start_under_a_stopped_daemon_ends_held_for_the_clock_behind_the_bound_and_writes_no_device_byte()
 {
    let (volume, held) = stopped_volume(1);
    let before = (stored_record(&volume.0), volume.1.borrow().clone());
    let now = booted();
    let (opened, fell, seen) = start(&volume, &now, stopped);
    assert!(matches!(opened, Opened::Short { .. }), "{opened:?}");
    let fell = fell.expect("the bring-up ended short of Live");
    assert_eq!(fell.refusal, HELD_FOR_NO_UPDATE);
    assert!(matches!(fell.answer, Fallback::Held(_)), "{fell}");
    let span = held_until(&seen, WAITING) - (seen.reads[0].0 - seen.constructed);
    assert!(
        (BOUND_NS..BOUND_NS + 2 * ROUND_NS).contains(&span),
        "the hold ends at its bound: {span}"
    );
    let after = stored_record(&volume.0);
    let kept = (before.0.checkpoint, before.0.attempts + 1);
    assert_eq!((after.checkpoint, after.attempts), kept);
    assert!(
        *volume.1.borrow() == before.1,
        "the held start wrote the device"
    );
    let writer = running(100 * MILLISECOND_NS, 50 * MILLISECOND_NS, true);
    let (opened, _, seen) = start(&volume, &now, writer);
    assert_eq!(judged(&opened, &held), Ok(()), "{seen:?}");
}

#[test]
fn a_start_under_an_unordered_writer_holds_its_load_for_one_update_and_ends_held_for_the_writer_s_order()
 {
    let (volume, _) = stopped_volume(1);
    let media = volume.1.borrow().clone();
    let writer = running(SECOND_NS, SECOND_NS / 2, false);
    let (opened, fell, seen) = start(&volume, &booted(), writer);
    assert!(matches!(opened, Opened::Short { .. }), "{opened:?}");
    let fell = fell.expect("the bring-up ended short of Live");
    assert_eq!(fell.refusal, HELD_FOR_ORDER);
    let unordered = Trust::Untrusted(Untrusted::UnorderedWriter);
    assert_eq!(held_until(&seen, unordered), SECOND_NS / 2);
    assert!(
        *volume.1.borrow() == media,
        "the held start wrote the device"
    );
}

#[test]
fn a_start_at_each_phase_of_the_daemon_s_period_opens_warm_with_the_whole_ledger() {
    let (volume, held) = stopped_volume(2);
    let period = 100 * MILLISECOND_NS;
    let mut holds = 0;
    for phase in 0..20 {
        let gap = phase * period / 20;
        let copy = (copied_store(&volume.0), copied_media(&volume.1));
        let (opened, _, seen) = start(&copy, &booted(), running(period, gap, true));
        assert_eq!(judged(&opened, &held), Ok(()), "gap {gap}: {seen:?}");
        let first = seen.reads[0].0 - seen.constructed;
        let update = first_trusted(period, gap);
        let holds_load = seen.reads.len() > 1;
        assert_eq!(holds_load, first < update, "gap {gap}: {seen:?}");
        if holds_load {
            assert_eq!(held_until(&seen, Trust::Trusted), update, "gap {gap}");
        }
        holds += u32::from(holds_load);
    }
    assert!(holds >= 10, "{holds} of 20 starts held their load");
}

#[test]
fn control_a_start_that_judges_its_first_reading_inside_one_update_fails_to_open() {
    struct Planted;
    impl Drop for Planted {
        fn drop(&mut self) {
            ONE_READING.with(|plant| plant.set(false));
        }
    }
    let (volume, held) = stopped_volume(1);
    let planted = Planted;
    ONE_READING.with(|plant| plant.set(true));
    let writer = running(SECOND_NS, SECOND_NS / 2, true);
    let (opened, fell, seen) = start(&volume, &booted(), writer);
    drop(planted);
    let failed = judged(&opened, &held).expect_err("the planted start opened");
    assert!(
        failed.starts_with("OPENS: the start ended Short"),
        "{failed}"
    );
    let fell = fell.expect("the bring-up ended short of Live");
    assert_eq!(fell.refusal, HELD_FOR_NO_UPDATE);
    assert_eq!(seen.reads.len(), 1, "{seen:?}");
}
