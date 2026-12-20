//! The data round's order: "a ready request with at most `DATA_BURST` frames left is visited ahead of a longer one the cursor stands at", "after `AHEAD_RUN` such visits the cursor's request takes its turn", and "a visit ahead of the cursor's order leaves the cursor at the request whose turn it is", through a throttled visit, through a batch the transport takes in part and through a visit whose request ends between two rounds.
//!
//! Each case holds one peer's requests in table slots filled in order, every read delivered whole, and names a frame by its request's wire slot, its kind and its index. The expected orders are written out by hand from the three rules; each case names the order the rule's absence would give.

use crate::storage::EngineBudget;

use super::frame::{Header, Kind};
use super::pace::Shaper;
use super::requests::{RequestId, RequestTable};
use super::serve::{AHEAD_RUN, DATA_BURST, GetOutcome, Manifest, ReadEnd, ServeConfig};
use super::serve_tests::{CONFIG, Core, get, payload, session};
use super::session::{Admitted, Caps};

type Chunk = Box<[u8]>;

/// One frame: its request's wire slot, its kind and its index.
type Framed = (u16, Kind, u32);

/// Fragments of a request no single visit ends.
const LONG: u32 = 20;

/// The one peer's session over `slots` wire slots.
fn admitted(slots: u32) -> Admitted {
    Admitted {
        caps: Caps { slots, window: 32 },
        ..session(32)
    }
}

/// A core over one peer holding one request per entry of `fragments`, in table slots and wire slots `0..`, each granted and retaining that many full fragments.
fn holding(fragments: &[u32]) -> Core<Chunk> {
    let slots = fragments.len() as u32;
    let config = ServeConfig { slots, ..CONFIG };
    let table = RequestTable::new(slots, 1, slots);
    let mut core = Core::new(config, table, 1, 128, 0, 4, &mut EngineBudget::new(1 << 22)).unwrap();
    let admitted = admitted(slots);
    for (slot, &count) in fragments.iter().enumerate() {
        let GetOutcome::Read { id, .. } = core.get(admitted, &get(slot as u16, 0, 32), 0) else {
            panic!("a new request");
        };
        assert_eq!(usize::from(id.slot()), slot, "table slots fill in order");
        core.read_started(id);
        let body = count as usize * 8192;
        let manifest = Manifest {
            allocation: 7,
            metadata_len: 0,
            body_len: body as u32,
        };
        core.chunk(id, manifest, 0..body as u64, payload(body).into(), &[], 0);
        core.read_done(id, ReadEnd::Complete(manifest), 0);
    }
    core
}

/// One poll at `now_us` whose transport takes the first `take` frames: the frames it took.
fn round(core: &mut Core<Chunk>, now_us: u64, take: usize) -> Vec<Framed> {
    let mut sent = Vec::new();
    core.poll(now_us, 128, |frames| {
        frames
            .take(take)
            .map(|out| {
                sent.push((
                    RequestId::from_wire(out.header.request).slot(),
                    out.header.kind,
                    out.header.index,
                ));
            })
            .count()
    });
    sent
}

/// The frames of one visit to wire slot `slot`: its START when `start`, then its fragments `data`.
fn visit(slot: u16, start: bool, data: std::ops::Range<u32>) -> Vec<Framed> {
    start
        .then_some((slot, Kind::Start, 0))
        .into_iter()
        .chain(data.map(|index| (slot, Kind::Data, index)))
        .collect()
}

/// The first visit of a long request and the visits that send the rest of it.
fn long_first(slot: u16) -> Vec<Framed> {
    visit(slot, true, 0..DATA_BURST as u32 - 1)
}

fn long_rest(slot: u16) -> [Vec<Framed>; 2] {
    let first = DATA_BURST as u32 - 1;
    [
        visit(slot, false, first..first + DATA_BURST as u32),
        visit(slot, false, first + DATA_BURST as u32..LONG),
    ]
}

/// A request one visit ends goes ahead of a longer one the cursor stands at: with a 20-fragment request in slot 0 and a two-fragment request in slot 1, the round sends the short request's START and both fragments, then the long request's bursts. A round in the cursor's order alone sends the long request's first burst ahead of the short request.
#[test]
fn a_request_one_visit_ends_goes_ahead_of_a_longer_one_at_the_cursor() {
    let mut core = holding(&[LONG, 2]);
    let [second, third] = long_rest(0);
    assert_eq!(
        round(&mut core, 0, usize::MAX),
        [visit(1, true, 0..2), long_first(0), second, third].concat()
    );
    core.check_indexes();
}

/// What a request has left decides, whatever its object's size: a nine-fragment request in slot 1 has ten frames left and waits its turn behind slot 0's first burst, and once its own first burst leaves two fragments it goes ahead of slot 0's second burst. An order by the object's size sends slot 0's second burst ahead of those two fragments.
#[test]
fn a_request_goes_ahead_once_one_visit_ends_what_it_has_left() {
    let mut core = holding(&[LONG, 9]);
    let [second, third] = long_rest(0);
    assert_eq!(
        round(&mut core, 0, usize::MAX),
        [
            long_first(0),
            visit(1, true, 0..7),
            visit(1, false, 7..9),
            second,
            third
        ]
        .concat()
    );
    core.check_indexes();
}

/// After `AHEAD_RUN` visits ahead of it the cursor's request takes its turn: with a 20-fragment request in slot 0 and `AHEAD_RUN + 2` one-fragment requests behind it, the first `AHEAD_RUN` short requests go ahead, slot 0 sends its first burst, and the last two short requests follow in the cursor's order. A round with no such bound sends every short request ahead of slot 0's first frame.
#[test]
fn the_cursors_request_takes_its_turn_after_the_run_of_visits_ahead() {
    let run = u16::from(AHEAD_RUN);
    let mut fragments = vec![LONG];
    fragments.extend(std::iter::repeat_n(1, usize::from(run) + 2));
    let mut core = holding(&fragments);
    let mut expected: Vec<Framed> = (1..=run).flat_map(|slot| visit(slot, true, 0..1)).collect();
    expected.extend(long_first(0));
    expected.extend((run + 1..=run + 2).flat_map(|slot| visit(slot, true, 0..1)));
    expected.extend(long_rest(0).concat());
    assert_eq!(round(&mut core, 0, usize::MAX), expected);
    core.check_indexes();
}

/// A batch the transport takes in part leaves the cursor at the request whose turn it is: slots 0 and 2 hold 20-fragment requests and slot 1 a two-fragment one, and the transport takes the first frame alone, the short request's START. The next round sends the short request's two fragments, then slot 0's first burst and slot 2's, since the cursor still stands at slot 0. Slot 0's second burst leaves it five fragments, which go ahead of slot 2's second burst. A settle that moves the cursor to the unsent frame's slot sends slot 2's first burst ahead of slot 0's.
#[test]
fn a_batch_taken_in_part_leaves_the_cursor_at_the_request_whose_turn_it_is() {
    let mut core = holding(&[LONG, 2, LONG]);
    assert_eq!(round(&mut core, 0, 1), [(1, Kind::Start, 0)]);
    core.check_indexes();
    let ([second, third], [fifth, sixth]) = (long_rest(0), long_rest(2));
    assert_eq!(
        round(&mut core, 0, usize::MAX),
        [
            visit(1, false, 0..2),
            long_first(0),
            long_first(2),
            second,
            third,
            fifth,
            sixth
        ]
        .concat()
    );
    core.check_indexes();
}

/// A visit ahead of the cursor's order that the shaper throttles resumes first, and the cursor's request follows it. The bucket holds 131,072 bytes, a START takes 234 and a full fragment 8,426. Slots 1 to 3 hold seven-fragment requests, eight frames and 59,216 bytes each, between 20-fragment requests in slots 0 and 4. The first round sends slots 1 and 2 whole, which leaves 12,640 bytes, then slot 3's START and first fragment, which leave 3,980, and the shaper refuses slot 3's second fragment. With the bucket full again, the next round sends slot 3's six remaining fragments, 50,556 bytes; no short request is left, so slot 0 takes its turn with its first burst, 59,216 bytes; the 21,300 bytes left admit slot 4's START and two fragments. A throttle that moves the cursor to slot 3 sends slot 4's first burst ahead of slot 0's.
#[test]
fn a_throttled_visit_ahead_resumes_first_and_the_cursors_request_follows() {
    let mut core = holding(&[LONG, 7, 7, 7, LONG]);
    core.control(0, Some(0));
    core.control(Shaper::CONTROL_US, Some(1));
    assert_eq!(core.report().shaped_bytes_per_s, Shaper::FLOOR);
    let at = Shaper::CONTROL_US;
    assert_eq!(
        round(&mut core, at, usize::MAX),
        [
            visit(1, true, 0..7),
            visit(2, true, 0..7),
            visit(3, true, 0..1)
        ]
        .concat()
    );
    core.check_indexes();
    // 300 microseconds at the floor's 500 bytes each refill more than the bucket holds.
    assert_eq!(
        round(&mut core, at + 300, usize::MAX),
        [visit(3, false, 1..7), long_first(0), visit(4, true, 0..2)].concat()
    );
    core.check_indexes();
}

/// A batch taken in part keeps the run of visits ahead: slot 0 holds a 20-fragment request and the `AHEAD_RUN + 2` slots behind it one-fragment requests, and the transport takes the first `AHEAD_RUN - 1` short requests and the START of the next, so the last visit of the run and slot 0's first burst behind it go unsent. The next round sends that request's fragment, which completes the run, then slot 0's first burst, then the last two short requests in the cursor's order. A settle that leaves the run at the zero slot 0's unsent burst set sends the last two short requests ahead of slot 0 again.
#[test]
fn a_batch_taken_in_part_keeps_the_run_of_visits_ahead() {
    let run = u16::from(AHEAD_RUN);
    let mut fragments = vec![LONG];
    fragments.extend(std::iter::repeat_n(1, usize::from(run) + 2));
    let mut core = holding(&fragments);
    let mut taken: Vec<Framed> = (1..run).flat_map(|slot| visit(slot, true, 0..1)).collect();
    taken.extend(visit(run, true, 0..0));
    assert_eq!(round(&mut core, 0, taken.len()), taken);
    core.check_indexes();
    let mut expected = visit(run, false, 0..1);
    expected.extend(long_first(0));
    expected.extend((run + 1..=run + 2).flat_map(|slot| visit(slot, true, 0..1)));
    expected.extend(long_rest(0).concat());
    assert_eq!(round(&mut core, 0, usize::MAX), expected);
    core.check_indexes();
}

/// A visit counts toward the run once it staged a frame, whatever becomes of the rest of it: slot 0 holds a 20-fragment request and the `AHEAD_RUN + 1` slots behind it one-fragment requests; the transport takes the first `AHEAD_RUN - 1` short requests and the START of the next, and that request's client then cancels it. The run stands complete, so the next round sends slot 0's first burst ahead of the last short request. A count that only a visit's last frame raises lets the last short request ahead of slot 0.
#[test]
fn a_visit_ahead_counts_once_it_staged_a_frame() {
    let run = u16::from(AHEAD_RUN);
    let mut fragments = vec![LONG];
    fragments.extend(std::iter::repeat_n(1, usize::from(run) + 1));
    let mut core = holding(&fragments);
    let mut taken: Vec<Framed> = (1..run).flat_map(|slot| visit(slot, true, 0..1)).collect();
    taken.extend(visit(run, true, 0..0));
    assert_eq!(round(&mut core, 0, taken.len()), taken);
    let cancel = Header {
        kind: Kind::Cancel,
        ..get(run, 0, 32)
    };
    core.cancel(admitted(fragments.len() as u32), &cancel, 0);
    core.check_indexes();
    let mut expected = long_first(0);
    expected.extend(visit(run + 1, true, 0..1));
    expected.extend(long_rest(0).concat());
    assert_eq!(round(&mut core, 0, usize::MAX), expected);
    core.check_indexes();
}
