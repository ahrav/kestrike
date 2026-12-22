//! O-CUSTODY: no GET is released while the device holds one
//! of its chunks. `ServeCore::release_drained` passes over an ended GET until the hold returns and
//! `ServeCore::reap` drops the chunk.
//!
//! Both tests run a real `ServeCore` through the `Core` wrapper of net/serve_tests.rs, over its chunk type
//! `Tx`. `Tx::device_held` reads a flag the test owns: set, the device holds the chunk; cleared, the device
//! returned it. Every `release_drained` call passes a predicate that always permits, as
//! an owner whose read drained does, so only the device hold can keep a request.
//!
//! - `an_ended_get_is_not_released_while_a_device_holds_its_chunk`: GET A retains a chunk whose flag is
//!   set, GET B a chunk whose flag is clear, and a CANCEL ends each. `release_drained` then releases one
//!   request, B, and passes over A: A keeps its table slot and its chunk, and a second call releases
//!   nothing. Once the test clears A's flag, `reap` reports one request, A's chunk is gone and
//!   `release_drained` releases A.
//! - `an_ended_get_with_no_device_hold_is_released_at_once`: the control. The same steps for GET A with
//!   the flag clear from the start: the first `release_drained` after the CANCEL releases it.

use std::cell::Cell;
use std::rc::Rc;

use crate::storage::EngineBudget;

use super::frame::{Header, Kind};
use super::requests::{RequestId, RequestTable};
use super::serve::{GetOutcome, Manifest};
use super::serve_tests::{CONFIG, Core, Tx, get, payload, session};
use super::served::Request;

/// The rule these tests check.
const RELEASED_UNDER_HOLD: &str = "a GET was released while the device held one of its chunks";

const WINDOW: u32 = 4;

const MANIFEST: Manifest = Manifest {
    allocation: 7,
    metadata_len: 0,
    body_len: 4 * 8192,
};

#[unit_fixture]
fn core() -> Core<Tx> {
    let table = RequestTable::<Request<Tx>>::new(4, 2, 2);
    Core::<Tx>::new(CONFIG, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20)).unwrap()
}

#[unit_fixture]
/// Admits a GET on wire slot `slot`, starts its read and hands it one chunk whose device hold is `hold`.
/// Returns the GET's header and its request id; the premise is that the request retains the chunk.
fn get_with_chunk(core: &mut Core<Tx>, slot: u16, hold: &Rc<Cell<bool>>) -> (Header, RequestId) {
    let request = get(slot, 0, WINDOW);
    let GetOutcome::Read { id, .. } = core.get(session(WINDOW), &request, 0) else {
        panic!("premise: the GET on wire slot {slot} is admitted as a new request");
    };
    core.read_started(id);
    core.chunk(
        id,
        MANIFEST,
        0..8192,
        Tx(payload(8192).into(), hold.clone()),
        &[],
        0,
    );
    assert_eq!(
        core.retained(id),
        1,
        "premise: the GET on wire slot {slot} retains its chunk"
    );
    (request, id)
}

/// Ends the GET of `request` by a CANCEL; the premise is that the request is ended and still in the table.
fn cancel(core: &mut Core<Tx>, request: &Header, id: RequestId) {
    core.cancel(
        session(WINDOW),
        &Header {
            kind: Kind::Cancel,
            ..*request
        },
        10,
    );
    assert!(
        core.is_ended(id) && core.requests().get(id).is_some(),
        "premise: the CANCEL ended the GET, which awaits its release"
    );
}

#[test]
fn an_ended_get_is_not_released_while_a_device_holds_its_chunk() {
    let mut core = core();
    let hold = Rc::new(Cell::new(true));
    let free = Rc::new(Cell::new(false));
    let (request_a, a) = get_with_chunk(&mut core, 1, &hold);
    let (request_b, b) = get_with_chunk(&mut core, 2, &free);
    cancel(&mut core, &request_a, a);
    cancel(&mut core, &request_b, b);
    assert_eq!(
        core.retained(a),
        1,
        "premise: the ended GET keeps the chunk the device holds"
    );

    let released = core.release_drained(|_| true);
    assert!(
        core.requests().get(a).is_some(),
        "{RELEASED_UNDER_HOLD}: the request left the table"
    );
    assert_eq!(
        released, 1,
        "{RELEASED_UNDER_HOLD}: only the GET with no device hold is released"
    );
    assert!(
        core.requests().get(b).is_none(),
        "the GET with no device hold is released at once"
    );
    assert_eq!(
        core.release_drained(|_| true),
        0,
        "{RELEASED_UNDER_HOLD}: a later pass released it"
    );
    assert!(
        core.is_ended(a) && core.requests().get(a).is_some(),
        "{RELEASED_UNDER_HOLD}: the request lost its table slot"
    );
    assert_eq!(core.retained(a), 1, "the held chunk stays with its request");
    assert_eq!(core.reap(), 0, "the device has returned nothing");
    core.check_indexes();

    hold.set(false);
    assert_eq!(core.reap(), 1, "the return ends the request's hold");
    assert_eq!(core.retained(a), 0, "the reap dropped the chunk");
    assert_eq!(
        core.release_drained(|_| true),
        1,
        "with the hold returned and the chunk reaped the GET is released"
    );
    assert!(core.requests().get(a).is_none());
    assert_eq!(core.reap(), 0, "no request holds a chunk");
    core.check_indexes();
}

#[test]
fn an_ended_get_with_no_device_hold_is_released_at_once() {
    let mut core = core();
    let free = Rc::new(Cell::new(false));
    let (request_a, a) = get_with_chunk(&mut core, 1, &free);
    cancel(&mut core, &request_a, a);
    assert_eq!(core.reap(), 0, "no request holds a chunk");
    assert_eq!(
        core.release_drained(|_| true),
        1,
        "an ended GET with no device hold is released by the first pass"
    );
    assert!(core.requests().get(a).is_none());
    assert_eq!(core.release_drained(|_| true), 0);
    core.check_indexes();
}
