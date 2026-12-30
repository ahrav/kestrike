//! "A new shaper admits everything. Each [`Shaper::CONTROL_US`] the endpoint reports the device's exceeded
//! count: a count that rose shapes an unshaped shaper at seven eighths of its measured egress and otherwise lowers
//! the rate by an eighth, and a count that held raises it by [`Shaper::STEP`], so the rate saws just below the share
//! whose bursts the allowance queues, within [`Shaper::FLOOR`] and [`Shaper::CEILING`] bytes per second; the bucket
//! holds [`Shaper::BURST`] bytes. The egress a shaped interval measures is the shaper's own output, so only the
//! exceeded count moves the rate."
//!
//! The clause under test is "a count that held raises it by [`Shaper::STEP`]". The first test steps a real `ServeCore`
//! through `ServeCore::control` every `Shaper::CONTROL_US` (20 ms). The first step records the device's count. Over
//! the next interval the core stages two GETs' frames, about 17 MB, and the test adds up the wire bytes of the
//! frames it was handed. The count then rises once, which shapes the core at a rate R; the test computes R itself as
//! seven eighths of the bytes it counted over the interval, and checks that R lies strictly between the floor and
//! the ceiling. The count then holds for `HELD` further steps, and after step i the core's report must say
//! `R + i * Shaper::STEP`. One more rise must lower that rate by an eighth.
//!
//! Controls take the same steps without the held count. In the first the device reports no count (`None`) for the
//! same `HELD` steps: the rate stays R at each of them, so the raise belongs to the held count and not to the passing
//! of control periods, and the rise after them lowers R itself by an eighth. In the second the count never rises:
//! the same held counts leave the unshaped core unshaped. A fourth test takes the same steps on a bare `Shaper`,
//! charging egress through `Shaper::take`. The last test checks the raise against the ceiling of the quoted sentence:
//! a bare `Shaper` shaped half a step under [`Shaper::CEILING`] rises to the ceiling at the first held count and
//! stays there at the second.
//!
//! Two tests hold ONE-CUT of the shaper's comment, "a rise that a step reads less than two control periods behind a
//! cut lowers nothing", on a bare `Shaper` whose count rises at every step behind its first cut, and on one whose
//! count rises, holds and rises again. Each rate they expect is seven eighths of the rate before it, or that rate
//! and one [`Shaper::STEP`], worked by hand from the 875 MB/s of the first cut.
//!
//! Each test records what it sees into a value and asserts once at its end.

use crate::storage::EngineBudget;

use super::datagram::{FRAME_OVERHEAD, HEADER_LEN, PeerId};
use super::frame::Header;
use super::pace::Shaper;
use super::requests::RequestTable;
use super::serve::{GetOutcome, Manifest};
use super::serve_tests::{CONFIG, Core, get, payload, session};
use super::served::Request;
use super::session::Admitted;

type Chunk = Box<[u8]>;

/// Full 8 KiB fragments each of the two GETs retains: together about 17 MB on the wire, which leaves within one
/// control interval and measures about 863 MB/s.
const FRAGMENTS: u32 = 1024;

/// Control steps over which the device's count holds.
const HELD: u64 = 6;

/// What the device reports at the steps between the first rise of its count and the last.
#[derive(Clone, Copy)]
enum Between {
    /// The count the first rise left, again.
    Held,
    /// No count.
    Unreported,
}

/// What one run showed.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The reported rate after the first step, which records the count.
    recorded: u64,
    /// Seven eighths of the egress the test counted over the interval before the first rise, clamped as the
    /// property clamps it.
    cut: u64,
    /// The reported rate after the first rise.
    shaped: u64,
    /// The reported rate after each step between the rises.
    between: Vec<u64>,
    /// The reported rate after the last rise.
    lowered: u64,
}

/// An unshaped core that holds one GET per peer, each granted and retaining `FRAGMENTS` full fragments.
fn loaded_core() -> Core<Chunk> {
    let table = RequestTable::<Request<Chunk>>::new(4, 2, 2);
    let mut core = Core::new(CONFIG, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20)).unwrap();
    let body = FRAGMENTS as usize * 8192;
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: body as u32,
    };
    let request = Header {
        body_len: body as u32,
        ..get(1, 0, FRAGMENTS)
    };
    for peer in [0, 1] {
        let admitted = Admitted {
            peer: PeerId(peer),
            ..session(FRAGMENTS)
        };
        let GetOutcome::Read { id, .. } = core.get(admitted, &request, 0) else {
            panic!("a new request");
        };
        core.read_started(id);
        assert!(core.chunk(id, manifest, 0..body as u64, payload(body).into(), &[], 0));
    }
    core
}

/// Polls the core every 250 microseconds of the control interval that starts at `from_us`, sending every frame
/// it stages, and returns the frames' bytes on the wire.
fn interval_egress(core: &mut Core<Chunk>, from_us: u64) -> u64 {
    let mut bytes = 0;
    for at in (from_us..from_us + Shaper::CONTROL_US).step_by(250) {
        core.poll(at, 128, |frames| {
            frames
                .map(|out| {
                    let carried: usize = out.payload.iter().map(|slice| slice.bytes().len()).sum();
                    bytes += (FRAME_OVERHEAD + HEADER_LEN + carried) as u64;
                })
                .count()
        });
    }
    bytes
}

/// Seven eighths of `bytes` per control interval in bytes per second, within the floor and the ceiling.
fn first_cut(bytes: u64) -> u64 {
    let egress = bytes * 1_000_000 / Shaper::CONTROL_US;
    (egress - egress / 8).clamp(Shaper::FLOOR, Shaper::CEILING)
}

/// Steps a loaded core: a first count, an interval of egress, a rise of the count when `rise` is set and the
/// same count otherwise, `HELD` steps reporting `between`, and a last rise. The core is polled through every
/// interval.
fn stepped(rise: bool, between: Between) -> Seen {
    let mut core = loaded_core();
    let rate = |core: &Core<Chunk>| core.report().shaped_bytes_per_s;
    core.control(0, Some(40));
    let recorded = rate(&core);
    let bytes = interval_egress(&mut core, 0);
    let count = if rise { 41 } else { 40 };
    core.control(Shaper::CONTROL_US, Some(count));
    let shaped = rate(&core);
    let mut rates = Vec::new();
    for step in 2..2 + HELD {
        interval_egress(&mut core, (step - 1) * Shaper::CONTROL_US);
        core.control(
            step * Shaper::CONTROL_US,
            match between {
                Between::Held => Some(count),
                Between::Unreported => None,
            },
        );
        rates.push(rate(&core));
    }
    interval_egress(&mut core, (1 + HELD) * Shaper::CONTROL_US);
    core.control((2 + HELD) * Shaper::CONTROL_US, Some(count + 1));
    Seen {
        recorded,
        cut: first_cut(bytes),
        shaped,
        between: rates,
        lowered: rate(&core),
    }
}

/// The rate R that one interval of the loaded core's egress is cut to. Every test of the core shares it.
fn cut_rate() -> u64 {
    let wire = |carried: u64| (FRAME_OVERHEAD + HEADER_LEN) as u64 + carried;
    first_cut(2 * u64::from(FRAGMENTS) * wire(8192))
}

/// After one rise shapes the core at R, strictly inside the floor and the ceiling, a count that
/// holds raises the reported rate by `Shaper::STEP` at each control step, and one more rise lowers the raised
/// rate by an eighth.
#[test]
fn a_held_count_raises_the_cores_shaped_rate_by_the_step_at_each_control_step() {
    let cut = cut_rate();
    let raised = cut + HELD * Shaper::STEP;
    let seen = (
        stepped(true, Between::Held),
        Shaper::FLOOR < cut && raised < Shaper::CEILING,
    );
    let expected = Seen {
        recorded: Shaper::UNSHAPED,
        cut,
        shaped: cut,
        between: (1..=HELD).map(|step| cut + step * Shaper::STEP).collect(),
        lowered: raised - raised / 8,
    };
    assert_eq!(seen, (expected, true));
}

/// Control without the held count: the device reports no count for the same steps, so the rate stays R at each of
/// them, and the rise after them lowers R by an eighth.
#[test]
fn steps_without_a_count_keep_the_cores_shaped_rate() {
    let cut = cut_rate();
    let seen = stepped(true, Between::Unreported);
    let expected = Seen {
        recorded: Shaper::UNSHAPED,
        cut,
        shaped: cut,
        between: vec![cut; HELD as usize],
        lowered: (cut - cut / 8).max(Shaper::FLOOR),
    };
    assert_eq!(seen, expected);
}

/// Control without the first rise: a count that only ever held leaves the core unshaped through the same steps,
/// and the one rise at the end shapes it from the last interval's egress, which is none, at the floor.
#[test]
fn a_count_that_never_rose_leaves_the_core_unshaped() {
    let seen = stepped(false, Between::Held);
    let expected = Seen {
        recorded: Shaper::UNSHAPED,
        cut: cut_rate(),
        shaped: Shaper::UNSHAPED,
        between: vec![Shaper::UNSHAPED; HELD as usize],
        lowered: Shaper::FLOOR,
    };
    assert_eq!(seen, expected);
}

/// The same steps on a bare `Shaper`, its egress charged through `Shaper::take`: 20 MB over the interval before
/// the rise shape it at 875 MB/s, each held count adds `Shaper::STEP`, and the next rise takes an eighth off.
#[test]
fn a_held_count_raises_a_shapers_rate_by_the_step_at_each_control_step() {
    let mut shaper = Shaper::new(0);
    shaper.control(Shaper::CONTROL_US, Some(3));
    let recorded = shaper.rate();
    let taken = (0..2_500).all(|_| shaper.take(Shaper::CONTROL_US, 8_000));
    shaper.control(2 * Shaper::CONTROL_US, Some(4));
    let shaped = shaper.rate();
    let between: Vec<u64> = (3..3 + HELD)
        .map(|step| {
            shaper.control(step * Shaper::CONTROL_US, Some(4));
            shaper.rate()
        })
        .collect();
    shaper.control((3 + HELD) * Shaper::CONTROL_US, Some(5));
    let raised = 875_000_000 + HELD * Shaper::STEP;
    assert_eq!(
        (recorded, taken, shaped, between, shaper.rate()),
        (
            Shaper::UNSHAPED,
            true,
            875_000_000,
            (1..=HELD)
                .map(|step| 875_000_000 + step * Shaper::STEP)
                .collect(),
            raised - raised / 8,
        )
    );
}

/// A held count raises the rate to `Shaper::CEILING` and no further. One take of 285.6 MB over the interval before
/// the rise measures 14.28 GB/s and shapes the shaper at seven eighths of it, 12.495 GB/s, which is half a step under
/// the ceiling: the first held count adds that half step, and the second, from the ceiling, adds nothing.
#[test]
fn a_held_count_raises_a_shapers_rate_to_the_ceiling_and_no_further() {
    let mut shaper = Shaper::new(0);
    shaper.control(Shaper::CONTROL_US, Some(0));
    let taken = shaper.take(Shaper::CONTROL_US, 285_600_000);
    shaper.control(2 * Shaper::CONTROL_US, Some(1));
    let shaped = shaper.rate();
    shaper.control(3 * Shaper::CONTROL_US, Some(1));
    let held_once = shaper.rate();
    shaper.control(4 * Shaper::CONTROL_US, Some(1));
    let held_twice = shaper.rate();
    assert_eq!(
        (taken, shaped, held_once, held_twice),
        (
            true,
            Shaper::CEILING - Shaper::STEP / 2,
            Shaper::CEILING,
            Shaper::CEILING,
        )
    );
}

/// A bare `Shaper` shaped at 875 MB/s by the rise at its second step, as in the test of its held counts.
fn shaped_at_the_second_step() -> Shaper {
    let mut shaper = Shaper::new(0);
    shaper.control(Shaper::CONTROL_US, Some(3));
    assert!((0..2_500).all(|_| shaper.take(Shaper::CONTROL_US, 8_000)));
    shaper.control(2 * Shaper::CONTROL_US, Some(4));
    shaper
}

/// ONE-CUT under a count that rises at every step: the rise one control period behind a cut lowers nothing, and the
/// rise two periods behind it takes an eighth off, so the rate falls at each second step: 875 MB/s, then
/// 765.625 MB/s, then 669.921875 MB/s. A shaper that cut at every rise would read 765.625 MB/s at the third step,
/// and one whose passed rise began a new wait would still read 875 MB/s at the fourth.
#[test]
fn a_rise_right_behind_a_cut_lowers_nothing_and_the_rise_behind_it_cuts_again() {
    let mut shaper = shaped_at_the_second_step();
    let shaped = shaper.rate();
    let rises: Vec<u64> = (3..=6)
        .map(|step| {
            shaper.control(step * Shaper::CONTROL_US, Some(step + 2));
            shaper.rate()
        })
        .collect();
    assert_eq!(
        (shaped, rises),
        (
            875_000_000,
            vec![875_000_000, 765_625_000, 765_625_000, 669_921_875]
        )
    );
}

/// ONE-CUT passes over a rise and still records its count: behind the passed rise to 5 the same 5 is a held count,
/// which adds a step to 885 MB/s, where a shaper that kept 4 as its last count would read a second rise there. The
/// rise at the step behind the held one stands three periods behind the cut and takes an eighth off 885 MB/s.
#[test]
fn a_passed_rise_is_the_count_the_next_step_compares_with() {
    let mut shaper = shaped_at_the_second_step();
    let seen: Vec<u64> = [(3, 5), (4, 5), (5, 6)]
        .into_iter()
        .map(|(step, count)| {
            shaper.control(step * Shaper::CONTROL_US, Some(count));
            shaper.rate()
        })
        .collect();
    assert_eq!(seen, vec![875_000_000, 885_000_000, 774_375_000]);
}
