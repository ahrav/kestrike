//! Client operations share a generation counter and wire-slot cap; refused admissions preserve namespace state.

use crate::storage::EngineBudget;

use super::client_namespace::{ClientNamespace, ClientRecord, IdentityPressure, Left, Receipt};
use super::datagram::PeerId;
use super::fetch::{FetchCoreError, Releases};
use super::frame::{Header, Kind, Status};
use super::namespace::{Operated, Operation};
use super::requests::{RequestCensus, RequestId, RequestPressure, RequestTable};
use super::serve::{Manifest, header};
use super::session::{Admitted, Caps};

struct Record {
    operation: Operation,
    peer: PeerId,
    wire: u64,
}

impl Operated for Record {
    fn operation(&self) -> Operation {
        self.operation
    }
}

impl ClientRecord for Record {
    fn peer(&self) -> PeerId {
        self.peer
    }

    fn wire(&self) -> u64 {
        self.wire
    }

    fn handed(&self) -> u32 {
        0
    }
}

fn namespace<'p>(
    releases: &'p Releases,
    table: RequestTable<Record>,
) -> ClientNamespace<'p, Record> {
    ClientNamespace::new(table, releases, &mut EngineBudget::new(1 << 20)).unwrap()
}

/// One admission's answer with the wire ID the namespace handed the record builder, which is `None` when the call returned before it built a record.
fn offer(
    requests: &mut ClientNamespace<'_, Record>,
    operation: Operation,
    peer: PeerId,
    cap: u32,
) -> (Result<RequestId, IdentityPressure>, Option<u64>) {
    let mut built = None;
    let answer = requests.admit(peer, cap, |wire| {
        built = Some(wire);
        Record {
            operation,
            peer,
            wire,
        }
    });
    (answer, built)
}

fn admit(
    requests: &mut ClientNamespace<'_, Record>,
    operation: Operation,
    peer: PeerId,
    cap: u32,
) -> Result<(RequestId, u64), IdentityPressure> {
    let (answer, built) = offer(requests, operation, peer, cap);
    Ok((answer?, built.expect("admission builds the record")))
}

fn census(requests: &ClientNamespace<'_, Record>) -> RequestCensus {
    requests.table().census()
}

#[test]
fn operations_share_the_slot_cap_and_the_generation_counter() {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(4, 1, 4));
    let peer = PeerId(0);
    let (get, get_wire) = admit(&mut requests, Operation::Get, peer, 1).unwrap();
    assert_eq!(RequestId::from_wire(get_wire).slot(), 0);
    let before = census(&requests);
    assert_eq!(
        admit(&mut requests, Operation::Put, peer, 1),
        Err(IdentityPressure::Requests(RequestPressure::Peer)),
        "the live GET holds the only wire slot"
    );
    assert_eq!(census(&requests), before);
    assert_eq!(requests.route(peer, get_wire, Operation::Get), Some(get));
    assert!(requests.release(get));
    let (put, put_wire) = admit(&mut requests, Operation::Put, peer, 1).unwrap();
    assert_eq!(RequestId::from_wire(put_wire).slot(), 0);
    assert_eq!(
        RequestId::from_wire(put_wire).generation(),
        RequestId::from_wire(get_wire).generation() + 1,
        "the cap refusal issued no generation"
    );
    for operation in [Operation::Get, Operation::Put] {
        assert_eq!(
            requests.route(peer, get_wire, operation),
            None,
            "a delayed frame of the GET reaches no request"
        );
    }
    assert_eq!(requests.route(peer, put_wire, Operation::Get), None);
    assert_eq!(requests.route(peer, put_wire, Operation::Put), Some(put));
    assert_eq!(requests.route(PeerId(1), put_wire, Operation::Put), None);
}

/// A table of one slot, which a live GET of peer 0 holds, refuses a PUT of peer 1 with `RequestPressure::Table` after the namespace read the next generation and built the record on peer 1's free wire slot 0. The refusal leaves the generation counter, the census and the routes as they were, and the PUT admitted after the GET's release carries the generation the refused call read. The history runs over a board with no near limit and over a board whose last generation is 1, where the admission after that PUT is refused `Generations` and changes nothing.
#[test]
fn refused_admissions_keep_the_generation_counter() {
    for limited in [false, true] {
        let releases = if limited {
            Releases::with_generation_limit(1, 1, &mut EngineBudget::new(1 << 20))
        } else {
            Releases::new(1, &mut EngineBudget::new(1 << 20))
        }
        .unwrap();
        let mut requests = namespace(&releases, RequestTable::new(1, 2, 1));
        let (first, wire) = admit(&mut requests, Operation::Get, PeerId(0), 1).unwrap();
        assert_eq!(RequestId::from_wire(wire).generation(), 0);
        let counter = releases.next_generation();
        assert_eq!(
            counter,
            Some(1),
            "{limited}: the admitted GET moved the counter by one"
        );
        let before = census(&requests);
        assert_eq!(
            before.live(),
            1,
            "{limited}: the GET holds the table's one slot"
        );
        let (refused, built) = offer(&mut requests, Operation::Put, PeerId(1), 1);
        let built =
            built.expect("the refused admission found a free wire slot and built its record");
        assert_eq!(
            (
                RequestId::from_wire(built).slot(),
                Some(RequestId::from_wire(built).generation())
            ),
            (0, counter),
            "{limited}: the refused call read the counter's generation for peer 1's free wire slot 0"
        );
        assert_eq!(
            refused,
            Err(IdentityPressure::Requests(RequestPressure::Table))
        );
        assert_eq!(
            releases.next_generation(),
            counter,
            "{limited}: the table refusal left the generation counter"
        );
        assert_eq!(census(&requests), before);
        assert_eq!(
            requests.route(PeerId(0), wire, Operation::Get),
            Some(first),
            "{limited}: the refusal left the live GET's wire slot"
        );
        assert_eq!(
            requests.route(PeerId(1), built, Operation::Put),
            None,
            "{limited}: the refused PUT holds no wire slot"
        );
        assert!(requests.release(first));
        let (second, put_wire) = admit(&mut requests, Operation::Put, PeerId(1), 1).unwrap();
        assert_eq!(
            (
                RequestId::from_wire(put_wire).slot(),
                RequestId::from_wire(put_wire).generation()
            ),
            (0, 1),
            "{limited}: the table refusal kept generation 1 for the next admission, on wire slot 0"
        );
        assert_eq!(
            requests.route(PeerId(1), put_wire, Operation::Put),
            Some(second)
        );
        assert_eq!(
            releases.next_generation(),
            (!limited).then_some(2),
            "{limited}: the admitted PUT moved the counter by one, to the board's end where it has one"
        );
        if limited {
            assert!(requests.release(second));
            let before = census(&requests);
            assert_eq!(
                admit(&mut requests, Operation::Get, PeerId(0), 1),
                Err(IdentityPressure::Generations)
            );
            assert_eq!(census(&requests), before);
            assert_eq!(before.live(), 0);
        }
    }
}

/// The sibling of the table refusal: over a table of two slots the same PUT of peer 1 is admitted beside the live GET, and the generation counter moves by one. The PUT admitted after both releases carries the generation after it, and a frame of the released PUT reaches no request.
#[test]
fn an_admitted_request_beside_a_live_one_moves_the_generation_counter_once() {
    let releases = Releases::new(2, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(2, 2, 1));
    let generation = |wire| RequestId::from_wire(wire).generation();
    let (get, get_wire) = admit(&mut requests, Operation::Get, PeerId(0), 1).unwrap();
    let counter = releases.next_generation();
    assert_eq!(counter, Some(generation(get_wire) + 1));
    let (beside, beside_wire) = admit(&mut requests, Operation::Put, PeerId(1), 1).unwrap();
    assert_eq!(
        (
            RequestId::from_wire(beside_wire).slot(),
            Some(generation(beside_wire))
        ),
        (0, counter)
    );
    assert_eq!(
        releases.next_generation(),
        Some(generation(beside_wire) + 1),
        "the admitted PUT moved the generation counter by one"
    );
    assert_eq!(census(&requests).live(), 2);
    assert_eq!(
        requests.route(PeerId(1), beside_wire, Operation::Put),
        Some(beside)
    );
    assert!(requests.release(get));
    assert!(requests.release(beside));
    let (put, put_wire) = admit(&mut requests, Operation::Put, PeerId(1), 1).unwrap();
    assert_eq!(
        (RequestId::from_wire(put_wire).slot(), generation(put_wire)),
        (0, generation(beside_wire) + 1),
        "the next admission carries the generation after the admitted PUT's"
    );
    assert_eq!(
        requests.route(PeerId(1), put_wire, Operation::Put),
        Some(put)
    );
    assert_eq!(requests.route(PeerId(1), beside_wire, Operation::Put), None);
}

#[test]
fn a_successor_namespace_continues_the_board() {
    let releases = Releases::new(2, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut first = namespace(&releases, RequestTable::new(2, 1, 2));
    let (_, wire) = admit(&mut first, Operation::Get, PeerId(0), 2).unwrap();
    let mut budget = EngineBudget::new(1 << 20);
    let refused =
        ClientNamespace::<Record>::new(RequestTable::new(2, 1, 2), &releases, &mut budget);
    assert!(matches!(refused, Err(FetchCoreError::BoardInUse)));
    assert_eq!(budget, EngineBudget::new(1 << 20));
    drop(first);
    let mut second = namespace(&releases, RequestTable::new(2, 1, 2));
    let (_, next) = admit(&mut second, Operation::Put, PeerId(0), 2).unwrap();
    assert!(RequestId::from_wire(next).generation() > RequestId::from_wire(wire).generation());
}

/// A caller's budget is charged for a namespace that was built, and for nothing else, and a refused build leaves its board as it stood. The table of eight request slots over two peers of four wire slots charges 1,472 bytes, as the case of the charge works out. A budget one byte short is refused ahead of the attachment: the board's number and the budget stand as they stood. A board at its last number refuses the attachment by a panic, which unwinds out of the constructor behind its charge: the budget of a direct caller, a hundred bytes of it spent beforehand, stands as it stood. That budget then builds its namespace on the board that refused the short one, which takes the next number.
#[test]
fn a_refused_build_leaves_the_caller_s_budget_and_the_board_as_they_stood() {
    let board = Releases::new(8, &mut EngineBudget::new(1 << 20)).unwrap();
    let number = board.board();
    let mut short = EngineBudget::new(1_471);
    let refused = ClientNamespace::<Record>::new(RequestTable::new(8, 2, 4), &board, &mut short);
    assert!(matches!(refused, Err(FetchCoreError::Budget(_))));
    assert_eq!(
        (board.board(), short),
        (number, EngineBudget::new(1_471)),
        "the refused charge attached nothing and charged nothing"
    );
    let mut budget = EngineBudget::new(1_572);
    budget.charge(100).unwrap();
    let spent = budget;
    let last = Releases::new(8, &mut EngineBudget::new(1 << 20)).unwrap();
    last.start_board_at(u64::MAX);
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ClientNamespace::<Record>::new(RequestTable::new(8, 2, 4), &last, &mut budget).is_ok()
    }));
    assert!(
        refused.is_err(),
        "premise: the board attaches no namespace behind its last number"
    );
    assert_eq!(
        budget, spent,
        "the refused attachment charged the caller nothing"
    );
    let built = ClientNamespace::<Record>::new(RequestTable::new(8, 2, 4), &board, &mut budget);
    assert!(
        built.is_ok(),
        "the board that refused the short budget is free, and the budget still holds the bytes of one namespace"
    );
    assert_eq!((board.board(), budget.used()), (number + 1, 1_572));
}

#[test]
fn routing_requires_the_admitting_peer() {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(4, 2, 2));
    let (id, wire) = admit(&mut requests, Operation::Get, PeerId(0), 2).unwrap();
    assert_eq!(requests.route(PeerId(0), wire, Operation::Get), Some(id));
    assert_eq!(requests.route(PeerId(1), wire, Operation::Get), None);
}

#[test]
fn wire_slots_past_one_word_go_lowest_first_below_the_cap() {
    let releases = Releases::new(130, &mut EngineBudget::new(1 << 22)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(130, 1, 130));
    let peer = PeerId(0);
    let ids: Vec<_> = (0..130)
        .map(|slot| {
            let (id, wire) = admit(&mut requests, Operation::Get, peer, 130).unwrap();
            assert_eq!(RequestId::from_wire(wire).slot(), slot);
            id
        })
        .collect();
    let full = Err(IdentityPressure::Requests(RequestPressure::Peer));
    assert_eq!(admit(&mut requests, Operation::Get, peer, 130), full);
    assert!(requests.release(ids[70]));
    assert_eq!(
        admit(&mut requests, Operation::Put, peer, 64),
        full,
        "every wire slot below the cap is held"
    );
    let (_, wire) = admit(&mut requests, Operation::Put, peer, 130).unwrap();
    assert_eq!(RequestId::from_wire(wire).slot(), 70);
    assert_eq!(
        admit(&mut requests, Operation::Get, PeerId(1), 130),
        full,
        "a peer outside the table has no wire slot"
    );
}

#[test]
fn an_exhausted_generation_refuses_before_a_full_table_or_wire_slot() {
    let releases = Releases::with_generation_limit(1, 0, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(1, 1, 1));
    let (_, wire) = admit(&mut requests, Operation::Put, PeerId(0), 1).unwrap();
    assert_eq!(RequestId::from_wire(wire).generation(), 0);
    let before = census(&requests);
    assert_eq!(before.live(), 1, "the upload holds the table's one slot");
    for operation in [Operation::Get, Operation::Put] {
        assert_eq!(
            admit(&mut requests, operation, PeerId(0), 1),
            Err(IdentityPressure::Generations),
            "{operation:?}"
        );
        assert_eq!(census(&requests), before);
    }
}

/// Refusal marks preserve admission capacity. Admissions take free slots below the cap in ascending order within each group: unmarked first, then marked. After exhaustion, `admit` reports `RequestPressure::Peer`.
#[test]
fn a_refusal_mark_orders_the_free_wire_slots_and_refuses_no_admission() {
    let peer = PeerId(0);
    for (held, marked, cap) in (0..16 * 16 * 6u32).map(|at| (at % 16, at / 16 % 16, at / 256)) {
        let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
        let mut requests = namespace(&releases, RequestTable::new(4, 1, 4));
        let all: Vec<_> = (0..4)
            .map(|_| admit(&mut requests, Operation::Get, peer, 4).unwrap())
            .collect();
        for (slot, (id, wire)) in all.iter().enumerate() {
            assert_eq!(usize::from(RequestId::from_wire(*wire).slot()), slot);
            if marked & 1 << slot != 0 {
                requests.mark_refused(peer, *wire);
            }
            if held & 1 << slot == 0 {
                assert!(requests.release(*id));
            }
        }
        let free = |with_mark: bool| {
            (0..4u32.min(cap))
                .filter(move |slot| held & 1 << slot == 0 && (marked & 1 << slot != 0) == with_mark)
        };
        let expected: Vec<u32> = free(false).chain(free(true)).collect();
        let taken: Vec<u32> =
            std::iter::from_fn(|| admit(&mut requests, Operation::Get, peer, cap).ok())
                .map(|(_, wire)| u32::from(RequestId::from_wire(wire).slot()))
                .collect();
        assert_eq!(
            taken, expected,
            "held {held:#06b}, marked {marked:#06b}, cap {cap}"
        );
        assert_eq!(
            admit(&mut requests, Operation::Get, peer, cap),
            Err(IdentityPressure::Requests(RequestPressure::Peer))
        );
    }
}

/// A marked free slot in a peer's first word yields to an unmarked free slot in its second word. Below a cap that excludes the second word's slot, admission takes the marked slot.
#[test]
fn a_marked_wire_slot_yields_to_an_unmarked_slot_of_a_later_word() {
    let releases = Releases::new(130, &mut EngineBudget::new(1 << 22)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(130, 1, 130));
    let peer = PeerId(0);
    let ids: Vec<_> = (0..130)
        .map(|_| admit(&mut requests, Operation::Get, peer, 130).unwrap())
        .collect();
    requests.mark_refused(peer, ids[3].1);
    assert!(requests.release(ids[3].0) && requests.release(ids[70].0));
    let (id, wire) = admit(&mut requests, Operation::Get, peer, 130).unwrap();
    assert_eq!(RequestId::from_wire(wire).slot(), 70);
    assert!(requests.release(id));
    let (_, wire) = admit(&mut requests, Operation::Get, peer, 70).unwrap();
    assert_eq!(RequestId::from_wire(wire).slot(), 3);
}

/// Taking a marked slot clears its mark, so after release it competes with other unmarked slots in slot order. `forget_refused` clears all refusal marks.
#[test]
fn a_taken_wire_slot_and_an_ended_session_clear_the_refusal_marks() {
    let releases = Releases::new(2, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(2, 1, 2));
    let peer = PeerId(0);
    let next = |requests: &mut ClientNamespace<'_, Record>| {
        let (id, wire) = admit(requests, Operation::Get, peer, 2).unwrap();
        (id, wire, RequestId::from_wire(wire).slot())
    };
    let (first, wire, _) = next(&mut requests);
    requests.mark_refused(peer, wire);
    assert!(requests.release(first));
    let (second, _, slot) = next(&mut requests);
    assert_eq!(slot, 1, "the marked slot is passed over");
    let (third, _, slot) = next(&mut requests);
    assert_eq!(slot, 0, "the marked slot is taken when every other is held");
    assert!(requests.release(second) && requests.release(third));
    let (fourth, wire, slot) = next(&mut requests);
    assert_eq!(slot, 0, "taking the slot cleared its mark");
    requests.mark_refused(peer, wire);
    assert!(requests.release(fourth));
    requests.forget_refused();
    assert_eq!(
        next(&mut requests).2,
        0,
        "the ended session cleared the mark"
    );
}

/// Taking a marked slot clears refusal marks across all words of that peer's row and preserves other peers' marks. Taking an unmarked slot preserves all refusal marks.
#[test]
fn a_taken_marked_wire_slot_clears_every_refusal_mark_of_its_peer_alone() {
    let releases = Releases::new(260, &mut EngineBudget::new(1 << 22)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(260, 2, 130));
    let [swept, kept] = [PeerId(0), PeerId(1)];
    let next = |requests: &mut ClientNamespace<'_, Record>, peer: PeerId| {
        let (id, wire) = admit(requests, Operation::Get, peer, 130).unwrap();
        (id, wire, RequestId::from_wire(wire).slot())
    };
    for (peer, marked) in [(swept, &[3, 70][..]), (kept, &[3][..])] {
        let ids: Vec<_> = (0..130).map(|_| next(&mut requests, peer)).collect();
        for slot in marked {
            requests.mark_refused(peer, ids[*slot].1);
        }
        assert!(requests.release(ids[3].0) && requests.release(ids[70].0));
    }
    let (first, _, slot) = next(&mut requests, kept);
    assert_eq!(slot, 70, "the unmarked slot is taken");
    assert!(requests.release(first));
    let (refused, wire, slot) = next(&mut requests, swept);
    assert_eq!(slot, 3, "the lower of two marked slots is taken");
    requests.mark_refused(swept, wire);
    assert!(requests.release(refused));
    assert_eq!(
        next(&mut requests, swept).2,
        70,
        "taking slot 3 cleared the mark of slot 70 in the row's second word"
    );
    assert_eq!(
        next(&mut requests, kept).2,
        70,
        "an unmarked slot taken by this peer and a marked slot taken by another left this peer's mark"
    );
}

const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 3,
    caps: Caps {
        slots: 4,
        window: 4,
    },
};

fn left(peer: u16, wire: u64, operation: Operation) -> Left {
    Left {
        peer: PeerId(peer),
        epoch: SESSION.epoch,
        wire,
        key: [7; 32],
        serial: 0,
        status: Status::Cancelled,
        operation,
    }
}

/// Admission takes free slots below `cap` in two groups: slots with pending ACKs in deadline order, then the remaining slots in slot-number order.
#[test]
fn the_next_request_takes_the_free_wire_slot_whose_receipt_waits_longest() {
    let peer = PeerId(0);
    let receipt = Receipt {
        manifest: Manifest {
            allocation: 1,
            metadata_len: 0,
            body_len: 1,
        },
        grant: 1,
    };
    // The last row's two times lie on the two sides of 2^63. The table ranks by the whole time: the slot whose final ACK is due a hundred microseconds short of 2^63 goes ahead of the slot whose final ACK is due a hundred behind it.
    let low: &[(usize, u64)] = &[(2, 500), (1, 700), (3, 900)];
    let mixed: &[(usize, u64)] = &[(1, (1 << 63) - 100), (0, (1 << 63) + 100)];
    for (completed, ripe_us, cap, expected) in [
        (low, 0, 4, vec![2, 1, 3, 0]),
        (low, 500, 4, vec![1, 3, 0, 2]),
        (low, 0, 2, vec![1, 0]),
        (low, 900, 4, vec![0, 1, 2, 3]),
        (mixed, 0, 4, vec![1, 0, 2, 3]),
    ] {
        let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
        let mut requests = namespace(&releases, RequestTable::new(4, 1, 4));
        let all: Vec<_> = (0..4)
            .map(|_| admit(&mut requests, Operation::Get, peer, 4).unwrap())
            .collect();
        for &(slot, due_us) in completed {
            requests.leave_received(left(0, all[slot].1, Operation::Get), receipt, due_us);
        }
        assert_eq!(
            admit(&mut requests, Operation::Get, peer, 4),
            Err(IdentityPressure::Requests(RequestPressure::Peer)),
            "a completed request holds its wire slot until it is released"
        );
        for (id, _) in &all {
            assert!(requests.release(*id));
        }
        requests.ripen(ripe_us);
        let taken: Vec<u32> =
            std::iter::from_fn(|| admit(&mut requests, Operation::Get, peer, cap).ok())
                .map(|(_, wire)| u32::from(RequestId::from_wire(wire).slot()))
                .collect();
        assert_eq!(taken, expected, "ACKs due by {ripe_us}, cap {cap}");
    }
}

/// Across word boundaries, admission takes free slots below `cap` in two groups: slots with pending ACKs in deadline order, then the remaining slots in slot-number order.
#[test]
fn the_next_request_takes_a_waiting_receipt_s_slot_past_one_word_of_wire_slots() {
    let peer = PeerId(0);
    let receipt = Receipt {
        manifest: Manifest {
            allocation: 1,
            metadata_len: 0,
            body_len: 1,
        },
        grant: 1,
    };
    let completed = [(70, 500), (3, 700), (129, 900)];
    for (cap, first) in [(130u32, vec![70u32, 3, 129]), (100, vec![70, 3])] {
        let releases = Releases::new(130, &mut EngineBudget::new(1 << 22)).unwrap();
        let mut requests = namespace(&releases, RequestTable::new(130, 1, 130));
        let all: Vec<_> = (0..130)
            .map(|_| admit(&mut requests, Operation::Get, peer, 130).unwrap())
            .collect();
        for (slot, due_us) in completed {
            requests.leave_received(left(0, all[slot].1, Operation::Get), receipt, due_us);
        }
        for (id, _) in &all {
            assert!(requests.release(*id));
        }
        let taken: Vec<u32> =
            std::iter::from_fn(|| admit(&mut requests, Operation::Get, peer, cap).ok())
                .map(|(_, wire)| u32::from(RequestId::from_wire(wire).slot()))
                .collect();
        let rest = (0..cap).filter(|slot| !first.contains(slot));
        let expected: Vec<u32> = first.iter().copied().chain(rest).collect();
        assert_eq!(taken, expected, "cap {cap}");
    }
}

/// The last time the receipt table keeps for a final ACK, `u64::MAX - 1`, worked by hand: the table's word for a slot is its final ACK's time, and `u64::MAX` where none waits.
const LAST_ACK_US: u64 = 18_446_744_073_709_551_614;

const RECEIPT: Receipt = Receipt {
    manifest: Manifest {
        allocation: 1,
        metadata_len: 0,
        body_len: 1,
    },
    grant: 1,
};

/// While its wait stands, a final ACK is counted once and the table's clock makes it due once: at its own time and at no earlier one, the times from 2^63 on among them, and a microsecond ahead of its time where that time is `u64::MAX`. No request is admitted and no frame answered between the leaving and the ticks, so the clock alone ends each wait. Each row gives the times the ACKs are left with, in wire-slot order, each with the time it becomes due at; a row of two times shows at its second tick that the first slot's word was cleared.
#[test]
fn a_final_ack_becomes_due_once_at_its_time_or_at_the_receipt_table_s_last_time() {
    let peer = PeerId(0);
    let rows: [&[(u64, u64)]; 4] = [
        &[(u64::MAX, LAST_ACK_US)],
        &[
            ((1 << 63) + 1_000, (1 << 63) + 1_000),
            ((1 << 63) + 2_000, (1 << 63) + 2_000),
        ],
        &[(LAST_ACK_US, LAST_ACK_US), ((1 << 63) - 1, (1 << 63) - 1)],
        &[(u64::MAX, LAST_ACK_US), (700, 700)],
    ];
    for row in rows {
        let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
        let mut requests = namespace(&releases, RequestTable::new(4, 1, 4));
        let all: Vec<_> = row
            .iter()
            .map(|_| admit(&mut requests, Operation::Get, peer, 4).unwrap())
            .collect();
        for ((_, wire), (left_us, _)) in all.iter().zip(row) {
            requests.leave_received(left(0, *wire, Operation::Get), RECEIPT, *left_us);
        }
        for (id, _) in &all {
            assert!(requests.release(*id));
        }
        let mut times: Vec<u64> = row.iter().map(|(_, due_us)| *due_us).collect();
        times.sort_unstable();
        times.dedup();
        assert_eq!(requests.ack_deadline(), Some(times[0]), "{row:?}");
        for due_us in times {
            requests.ripen(due_us - 1);
            assert_eq!(requests.take_left(), None, "{row:?}: ahead of {due_us}");
            requests.ripen(due_us);
            for ((_, wire), _) in all.iter().zip(row).filter(|(_, (_, at))| *at == due_us) {
                let due = left(0, *wire, Operation::Get);
                assert_eq!(requests.take_left(), Some(due), "{row:?}: at {due_us}");
                assert_eq!(
                    requests.receipt(&due),
                    Some(RECEIPT),
                    "{row:?}: the table keeps the receipt its final ACK carries"
                );
            }
            assert_eq!(requests.take_left(), None, "{row:?}: at {due_us}");
        }
        assert_eq!(
            requests.ack_deadline(),
            None,
            "{row:?}: each wait was counted once"
        );
    }
}

/// The receipt of the other peer in the case of the held slot, told from [`RECEIPT`] by each of its fields.
const EARLIER: Receipt = Receipt {
    manifest: Manifest {
        allocation: 2,
        metadata_len: 1,
        body_len: 2,
    },
    grant: 2,
};

/// A later request that takes a waiting receipt's wire slot keeps that receipt's final ACK out of `kept` while it holds the slot. Released ahead of the hand-over of its first frame, it leaves the final ACK waiting at its time, whatever the time, and its release puts the slot back in `kept`: the held slot leaves the time's word as it stood. The hand-over of the later request's first GET is what drops the receipt, which `a_get_on_the_wire_slot_of_a_completed_request_drops_the_kept_final_ack` of the fetch core's cases holds. A receipt of another peer, due one microsecond earlier, makes the table read every waiting word at its tick, once while the later request holds the slot and once behind its release.
#[test]
fn a_final_ack_outlives_a_later_request_released_ahead_of_its_first_hand_over() {
    let (peer, other_peer) = (PeerId(0), PeerId(1));
    for (left_us, due_us) in [
        (700, 700),
        ((1 << 63) - 1, (1 << 63) - 1),
        ((1 << 63) + 1_000, (1 << 63) + 1_000),
        (LAST_ACK_US, LAST_ACK_US),
        (u64::MAX, LAST_ACK_US),
    ] {
        for scan_while_held in [true, false] {
            let row = format!("left at {left_us}, scanned while held: {scan_while_held}");
            let releases = Releases::new(8, &mut EngineBudget::new(1 << 20)).unwrap();
            let mut requests = namespace(&releases, RequestTable::new(8, 2, 4));
            // The receipt waits on wire slot 1, above a free slot.
            let (lower, _) = admit(&mut requests, Operation::Get, peer, 4).unwrap();
            let (first, wire) = admit(&mut requests, Operation::Get, peer, 4).unwrap();
            assert_eq!(RequestId::from_wire(wire).slot(), 1, "{row}");
            let kept = left(0, wire, Operation::Get);
            requests.leave_received(kept, RECEIPT, left_us);
            assert!(requests.release(first));
            assert!(requests.release(lower));
            let (later, later_wire) = admit(&mut requests, Operation::Get, peer, 4).unwrap();
            assert_eq!(
                RequestId::from_wire(later_wire).slot(),
                1,
                "{row}: the later request takes the waiting receipt's wire slot"
            );
            // While the later request holds the slot, the waiting final ACK is out of `kept`: the admission of a further request of the peer does not make it due.
            let (further, _) = admit(&mut requests, Operation::Get, peer, 4).unwrap();
            assert!(
                !requests.left_due(),
                "{row}: the held slot's final ACK still waits"
            );
            // The other peer's receipt becomes due alone, one microsecond ahead of the receipt under the case, at a tick that reads every waiting word.
            let earlier = |requests: &mut ClientNamespace<'_, Record>| {
                let (id, wire) = admit(requests, Operation::Get, other_peer, 4).unwrap();
                let early = left(1, wire, Operation::Get);
                requests.leave_received(early, EARLIER, due_us - 1);
                assert!(requests.release(id));
                requests.ripen(due_us - 2);
                assert_eq!(requests.take_left(), None, "{row}: ahead of both times");
                requests.ripen(due_us - 1);
                assert_eq!(
                    (requests.take_left(), requests.take_left()),
                    (Some(early), None),
                    "{row}: the earlier receipt alone is due at its time"
                );
                assert_eq!(requests.receipt(&early), Some(EARLIER), "{row}");
            };
            if scan_while_held {
                earlier(&mut requests);
            }
            requests.leave(left(0, later_wire, Operation::Get));
            assert!(requests.release(later));
            assert!(requests.release(further));
            // The release put the slot back in `kept`: the next request takes it ahead of the free slot below it.
            let (again, again_wire) = admit(&mut requests, Operation::Get, peer, 4).unwrap();
            assert_eq!(
                RequestId::from_wire(again_wire).slot(),
                1,
                "{row}: the waiting receipt's slot ranks ahead of the free slot below it"
            );
            requests.leave(left(0, again_wire, Operation::Get));
            assert!(requests.release(again));
            if !scan_while_held {
                earlier(&mut requests);
            }
            assert_eq!(requests.ack_deadline(), Some(due_us), "{row}");
            requests.ripen(due_us - 1);
            assert_eq!(requests.take_left(), None, "{row}");
            requests.ripen(due_us);
            assert_eq!(
                (requests.take_left(), requests.take_left()),
                (Some(kept), None),
                "{row}"
            );
            assert_eq!(
                requests.receipt(&kept),
                Some(RECEIPT),
                "{row}: the table keeps the receipt its final ACK carries"
            );
            assert_eq!(
                requests.ack_deadline(),
                None,
                "{row}: the wait was counted once"
            );
        }
    }
}

/// A final ACK whose wire slot a later request holds becomes due at its own time while that request still holds the slot: the tick reads the time of a slot outside `kept` as it reads every other, so the old ACK is due ahead of the later request's first GET, whose hand-out would drop its receipt. The tick ends the wait and clears the slot's word, and the release of the later request brings back neither a second ACK nor a wait: with a receipt of another peer still waiting, the next request of the peer takes the free slot below the released one, and the closing tick makes that other receipt's ACK due alone. Each row gives the time the ACK is left with, the time the table keeps for it, a tick ahead of that time and the tick that makes the ACK due; the row of `u64::MAX`, which the table keeps at its last time, ticks at `u64::MAX - 2` and then at `u64::MAX`, past that time.
#[test]
fn a_final_ack_becomes_due_at_its_time_while_a_later_request_holds_its_wire_slot() {
    let peer = PeerId(0);
    for (left_us, due_us, ahead_us, tick_us) in [
        (700, 700, 699, 700),
        ((1 << 63) - 1, (1 << 63) - 1, (1 << 63) - 2, (1 << 63) - 1),
        (
            (1 << 63) + 1_000,
            (1 << 63) + 1_000,
            (1 << 63) + 999,
            (1 << 63) + 1_000,
        ),
        (LAST_ACK_US, LAST_ACK_US, LAST_ACK_US - 1, LAST_ACK_US),
        (u64::MAX, LAST_ACK_US, LAST_ACK_US - 1, u64::MAX),
    ] {
        for other_waits in [false, true] {
            let row = format!("left at {left_us}, another wait: {other_waits}");
            let releases = Releases::new(8, &mut EngineBudget::new(1 << 20)).unwrap();
            let mut requests = namespace(&releases, RequestTable::new(8, 2, 4));
            // The receipt waits on wire slot 1, above a free slot.
            let (lower, _) = admit(&mut requests, Operation::Get, peer, 4).unwrap();
            let (first, wire) = admit(&mut requests, Operation::Get, peer, 4).unwrap();
            assert_eq!(RequestId::from_wire(wire).slot(), 1, "{row}");
            let kept = left(0, wire, Operation::Get);
            requests.leave_received(kept, RECEIPT, left_us);
            assert!(requests.release(first));
            assert!(requests.release(lower));
            let (later, later_wire) = admit(&mut requests, Operation::Get, peer, 4).unwrap();
            assert_eq!(
                RequestId::from_wire(later_wire).slot(),
                1,
                "{row}: the later request takes the waiting receipt's wire slot"
            );
            requests.ripen(ahead_us);
            assert_eq!(requests.take_left(), None, "{row}: ahead of the time");
            assert_eq!(requests.ack_deadline(), Some(due_us), "{row}");
            requests.ripen(tick_us);
            assert_eq!(
                (requests.take_left(), requests.take_left()),
                (Some(kept), None),
                "{row}: the old final ACK is due at its time while the later request holds the slot"
            );
            assert_eq!(
                requests.receipt(&kept),
                Some(RECEIPT),
                "{row}: the table keeps the receipt its final ACK carries"
            );
            assert_eq!(
                requests.ack_deadline(),
                None,
                "{row}: the wait was counted once"
            );
            // In the second run a receipt of the other peer waits from here on, at the table's last time, so the table still counts a wait: the next admission ranks the slots by the receipts that wait, and the closing tick reads every word.
            let other = other_waits.then(|| {
                let (id, wire) = admit(&mut requests, Operation::Get, PeerId(1), 4).unwrap();
                let other = left(1, wire, Operation::Get);
                requests.leave_received(other, EARLIER, u64::MAX);
                assert!(requests.release(id));
                other
            });
            let deadline = other.map(|_| LAST_ACK_US);
            assert_eq!(
                (requests.ack_deadline(), requests.take_left()),
                (deadline, None),
                "{row}: ahead of the release no identity is due, and the other peer's wait alone counts"
            );
            // The later request ends with its first GET never handed over. Its release leaves the slot out of `kept`, with no time in its word: the next request of the peer takes the free slot below it.
            requests.leave(left(0, later_wire, Operation::Get));
            assert!(requests.release(later));
            let (_, next_wire) = admit(&mut requests, Operation::Get, peer, 4).unwrap();
            assert_eq!(
                RequestId::from_wire(next_wire).slot(),
                0,
                "{row}: the released slot ranks behind the free slot below it"
            );
            assert_eq!(
                (requests.ack_deadline(), requests.take_left()),
                (deadline, None),
                "{row}: ahead of the closing tick no identity is due, and the other peer's wait alone counts"
            );
            requests.ripen(u64::MAX);
            assert_eq!(
                (requests.take_left(), requests.take_left()),
                (other, None),
                "{row}: the closing tick makes no second final ACK due for the old receipt"
            );
            if let Some(other) = other {
                assert_eq!(
                    requests.receipt(&other),
                    Some(EARLIER),
                    "{row}: the table keeps the receipt the other peer's final ACK carries"
                );
            }
            assert_eq!(requests.ack_deadline(), None, "{row}: no wait is left");
        }
    }
}

fn fragment(wire: u64) -> Header {
    header(Kind::Data, wire, [7; 32])
}

#[test]
fn a_wire_slot_keeps_the_identity_of_the_last_request_ended_on_it_and_a_frame_of_that_identity_alone_draws_its_cancel()
 {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(4, 2, 4));
    let (first, second) = (2 << 48 | 5, 2 << 48 | 9);
    let get = left(0, first, Operation::Get);
    requests.leave(get);
    let other_peer = Admitted {
        peer: PeerId(1),
        ..SESSION
    };
    let other_session = Admitted {
        epoch: 4,
        ..SESSION
    };
    let other_key = header(Kind::Data, first, [8; 32]);
    for (session, frame) in [
        (other_peer, fragment(first)),
        (other_session, fragment(first)),
        (SESSION, other_key),
        (SESSION, fragment(second)),
        (SESSION, fragment(3 << 48 | 5)),
    ] {
        requests.answer(session, &frame);
        assert!(!requests.left_due(), "{session:?} {:#x}", frame.request);
    }
    requests.answer(SESSION, &fragment(first));
    requests.answer(SESSION, &fragment(first));
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(get), None)
    );

    requests.answer(SESSION, &fragment(first));
    let later = left(0, second, Operation::Get);
    requests.leave(later);
    assert!(
        !requests.left_due(),
        "a replaced identity's CANCEL is dropped"
    );
    requests.answer(SESSION, &fragment(first));
    assert!(!requests.left_due(), "a frame of the replaced identity");
    requests.answer(SESSION, &fragment(second));
    requests.unsend_left(first);
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(later), None)
    );
    requests.unsend_left(second);
    assert_eq!(
        requests.take_left(),
        Some(later),
        "a CANCEL put back is due again"
    );

    for outside in [
        left(0, 4 << 48 | 1, Operation::Get),
        left(2, 1, Operation::Get),
    ] {
        requests.leave(outside);
        requests.answer(SESSION, &fragment(outside.wire));
        assert!(
            !requests.left_due(),
            "an identity outside the wire slots is not kept"
        );
    }
    requests.answer(SESSION, &fragment(second));
    requests.forget_left();
    requests.answer(SESSION, &fragment(second));
    assert_eq!(requests.take_left(), None, "a forgotten identity");
}

#[test]
fn an_upload_s_identity_is_due_once_for_an_accepted_datagram_and_for_each_refused_put_of_its_peer()
{
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(4, 2, 4));
    let put = left(1, 1 << 48 | 6, Operation::Put);
    requests.leave(put);
    requests.answer(
        Admitted {
            peer: PeerId(1),
            ..SESSION
        },
        &fragment(put.wire),
    );
    requests.refused(PeerId(0));
    assert!(
        !requests.left_due(),
        "a START and another peer's refused PUT draw no PUT CANCEL"
    );
    requests.heard();
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(put), None)
    );
    requests.heard();
    assert!(
        !requests.left_due(),
        "one PUT CANCEL for the datagrams the client accepts"
    );
    requests.refused(PeerId(1));
    assert_eq!(requests.take_left(), Some(put));
    let get = left(1, 1 << 48 | 8, Operation::Get);
    requests.leave(get);
    requests.refused(PeerId(1));
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(put), None),
        "a GET ended on the upload's wire slot leaves the upload's identity"
    );
    let peer = Admitted {
        peer: PeerId(1),
        ..SESSION
    };
    requests.answer(peer, &fragment(get.wire));
    requests.refused(PeerId(1));
    assert_eq!(
        (
            requests.take_left(),
            requests.take_left(),
            requests.take_left()
        ),
        (Some(get), Some(put), None),
        "the slot's GET and its upload are due together"
    );
    requests.answer(peer, &fragment(get.wire));
    requests.settle(peer, &header(Kind::PutError, put.wire, put.key));
    requests.refused(PeerId(1));
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(get), None),
        "the owner's answer settles the upload and leaves the GET's due CANCEL"
    );
    let later = left(1, 1 << 48 | 9, Operation::Put);
    requests.leave(later);
    requests.answer(peer, &fragment(get.wire));
    requests.heard();
    assert_eq!(
        (
            requests.take_left(),
            requests.take_left(),
            requests.take_left()
        ),
        (Some(get), Some(later), None),
        "a frame of the slot's GET leaves its upload's wait for a datagram"
    );
    requests.unsend_left(later.wire);
    requests.unsend_left(get.wire);
    assert_eq!(
        (
            requests.take_left(),
            requests.take_left(),
            requests.take_left()
        ),
        (Some(get), Some(later), None),
        "each CANCEL put back is due again under its own wire ID"
    );
    requests.leave(left(1, 1 << 48 | 10, Operation::Get));
    requests.refused(PeerId(1));
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(later), None),
        "a later GET takes the place of the slot's GET alone"
    );
}

#[test]
fn an_upload_the_owner_never_answered_leaves_the_earlier_ended_upload_of_its_wire_slot_in_place() {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(4, 2, 4));
    let held = Left {
        serial: 5,
        ..left(0, 1 << 48 | 6, Operation::Put)
    };
    let unanswered = left(0, 1 << 48 | 7, Operation::Put);
    requests.leave(held);
    requests.heard();
    requests.leave(unanswered);
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(held), None),
        "an upload with no fill serial leaves the earlier upload's identity and its due PUT CANCEL"
    );
    requests.heard();
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(held), None),
        "the unanswered upload's end makes the earlier upload's PUT CANCEL due at the next datagram"
    );
    let answered = Left {
        serial: 9,
        ..left(0, 1 << 48 | 8, Operation::Put)
    };
    requests.leave(answered);
    requests.refused(PeerId(0));
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(answered), None),
        "an upload the owner answered takes the place of the earlier one"
    );
    requests.settle(
        SESSION,
        &header(Kind::PutError, answered.wire, answered.key),
    );
    requests.leave(unanswered);
    requests.heard();
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(unanswered), None),
        "an unanswered upload on a wire slot with no ended upload leaves its own identity"
    );
}

#[test]
fn an_upload_its_spent_resends_ended_marks_its_wire_slot_and_an_ended_get_marks_none() {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(4, 2, 4));
    let next = |requests: &mut ClientNamespace<'_, Record>, peer: u16| {
        let (id, wire) = admit(requests, Operation::Put, PeerId(peer), 4).unwrap();
        (id, wire, RequestId::from_wire(wire).slot())
    };
    let (get, wire, _) = next(&mut requests, 0);
    requests.leave(left(0, wire, Operation::Get));
    assert!(requests.release(get));
    let (first, wire, slot) = next(&mut requests, 0);
    assert_eq!(slot, 0, "an ended GET leaves its wire slot unmarked");
    let held = Left {
        serial: 5,
        ..left(0, wire, Operation::Put)
    };
    requests.leave(held);
    assert!(requests.release(first));
    let (other, _, slot) = next(&mut requests, 1);
    assert_eq!(slot, 0, "another peer's wire slot 0 carries no mark");
    assert!(requests.release(other));
    let later = [(); 4].map(|()| next(&mut requests, 0));
    assert_eq!(
        later.map(|(_, _, slot)| slot),
        [1, 2, 3, 0],
        "the ended upload's wire slot is taken behind every free unmarked one"
    );
    requests.leave(left(0, later[3].1, Operation::Put));
    for (id, _, _) in later {
        assert!(requests.release(id));
    }
    requests.heard();
    assert_eq!(
        (requests.take_left(), requests.take_left()),
        (Some(held), None),
        "the unanswered upload left the earlier upload's identity in place"
    );
    let (second, _, slot) = next(&mut requests, 0);
    assert_eq!(
        slot, 1,
        "an unanswered upload behind an earlier one marks the wire slot again"
    );
    assert!(requests.release(second));
    requests.forget_refused();
    assert_eq!(
        next(&mut requests, 0).2,
        0,
        "the ended session cleared the mark"
    );
}

#[test]
fn the_namespace_charges_two_identities_of_64_bytes_a_receipt_and_a_due_time_for_each_wire_slot() {
    let table = RequestTable::<Record>::new(8, 2, 4);
    let wire_slot = size_of::<u16>() + 2 * 64 + 32 + size_of::<u64>();
    let words = 7 * size_of::<u64>();
    assert_eq!(
        ClientNamespace::charge(&table),
        Some(2 * (4 * wire_slot + words))
    );
}

#[test]
fn due_identities_past_one_word_of_wire_slots_are_taken_lowest_first_for_each_peer() {
    let releases = Releases::new(130, &mut EngineBudget::new(1 << 22)).unwrap();
    let mut requests = namespace(&releases, RequestTable::new(130, 2, 130));
    let kept = [(0, 70), (1, 3), (1, 64), (1, 129)]
        .map(|(peer, slot)| left(peer, slot << 48 | 1, Operation::Put));
    for identity in kept.iter().rev() {
        requests.leave(*identity);
    }
    requests.heard();
    let taken: Vec<_> = std::iter::from_fn(|| requests.take_left()).collect();
    assert_eq!(taken, kept);
    requests.refused(PeerId(1));
    let taken: Vec<_> = std::iter::from_fn(|| requests.take_left()).collect();
    assert_eq!(taken, kept[1..], "the refused peer's identities alone");
}
