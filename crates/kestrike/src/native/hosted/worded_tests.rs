//! The engine's refusals in words: each sentence holds the values its error carries and the number of the constant that states its bound, and the pool's sentence names the bound that failed.

use super::worded::Worded;
use crate::net::driver::DriverError;
use crate::net::{
    ClientError, EndpointConfigError, FRAGMENT_LEN, FRAME_OVERHEAD, FetchCoreError, MAX_DATAGRAM,
    SourcesError,
};
use crate::storage::{BufferConfigError, EngineBudgetExceeded, IO_UNIT, PoolKind};

/// The engine client's refusal of a receive pool with these six values, as its sentence.
fn pool(values: [u32; 6]) -> String {
    let [data_cap, boxes, reserve, ring, batch, data_room] = values;
    let refused = ClientError::Pool {
        data_cap,
        boxes,
        reserve,
        ring,
        batch,
        data_room,
    };
    Worded(&refused).to_string()
}

/// The engine client refuses its receive pool by three bounds under one kind, and the sentence names the ones that failed, each with the values it read: fewer data buffers than fetch boxes, a reserve below the ring plus a batch, and a data room below one datagram. Each row fails one bound and meets the other two, and the fourth fails all three. A value that meets all three, which the engine's check does not form, states its six values.
///
/// The case rejects a sentence that names a bound its values meet, one that leaves out the ring, which no field of the configuration states, and one that reads the reserve against the ring alone.
#[test]
fn the_pool_s_sentence_names_each_bound_that_failed_with_the_values_it_read() {
    let room = u32::try_from(MAX_DATAGRAM).expect("a datagram's bytes");
    let boxes = "the receive pool's 15 data buffers are fewer than the fetch boxes, `clients.fetch.boxes`, 16";
    let reserve = "the reserve of 23 buffers, `dataplane.reserve`, is below the transport's receive ring of 16 plus one batch, `clients.batch`, of 8";
    let short = format!(
        "a receive buffer's data room of {} bytes is shorter than one datagram, {MAX_DATAGRAM} bytes",
        room - 1
    );
    assert_eq!(pool([15, 16, 24, 16, 8, room]), boxes);
    assert_eq!(pool([16, 16, 23, 16, 8, room]), reserve);
    assert_eq!(pool([16, 16, 24, 16, 8, room - 1]), short);
    assert_eq!(
        pool([15, 16, 23, 16, 8, room - 1]),
        format!("{boxes}; {reserve}; {short}")
    );
    assert_eq!(
        pool([16, 16, 24, 16, 8, room]),
        format!(
            "the receive pool is refused with 16 data buffers for 16 fetch boxes, a reserve of 24 buffers for a receive ring of 16 and a batch of 8, and a data room of {room} bytes"
        ),
        "a value none of whose bounds reads as failed states its six values"
    );
}

/// A budget's refusal reads as the bytes its refused charge needed in all, the use and the charge together, beside the limit, under each error that carries one.
///
/// The case rejects a sentence that prints the last charge where the bytes needed stand: with 60 bytes charged, a charge of 50 needs 110.
#[test]
fn a_budget_s_sentence_reads_the_bytes_needed_and_not_the_last_charge() {
    let exceeded = EngineBudgetExceeded {
        limit: 100,
        used: 60,
        requested: 50,
    };
    let needed = "110 bytes are needed, 60 charged and 50 more, and the limit is 100";
    assert_eq!(Worded(&exceeded).to_string(), needed);
    let limit = "the budget, `dataplane.engine_bytes`, does not hold";
    assert_eq!(
        Worded(&SourcesError::Budget(exceeded)).to_string(),
        format!("{limit} the source slots' records: {needed}")
    );
    let client = ClientError::Fetch(FetchCoreError::Budget(exceeded));
    assert_eq!(
        Worded(&DriverError::Client(client)).to_string(),
        format!(
            "the engine client refused its build: {limit} the client's request structures: {needed}"
        )
    );
}

/// A validator's refusal reads as a sentence with the value it carries and the number of the constant that states its bound, and prints no kind's name alone.
///
/// The case rejects a sentence that copies a bound's number in place of its constant's, and one that prints the refusal's `Debug` form.
#[test]
fn a_validator_s_sentence_holds_its_value_and_its_constant_s_number() {
    let short = EndpointConfigError::ReceiveRoom { data_room: 2048 };
    assert_eq!(
        Worded(&short).to_string(),
        format!(
            "a `PacketReceive` buffer's data room of 2048 bytes is shorter than one frame: a datagram of {MAX_DATAGRAM} bytes behind {FRAME_OVERHEAD} bytes of headers"
        )
    );
    let misaligned = BufferConfigError::MisalignedBufferLen {
        kind: PoolKind::ReadResponse,
        buffer_len: 5000,
    };
    assert_eq!(
        Worded(&misaligned).to_string(),
        format!(
            "the `ReadResponse` pool's buffers of 5000 bytes are no power of two of at least {IO_UNIT} bytes that divides the page size, `dataplane.page`"
        )
    );
    assert_eq!(
        Worded(&SourcesError::Capacity).to_string(),
        format!("a `ReadResponse` buffer is shorter than one fragment, {FRAGMENT_LEN} bytes")
    );
}

/// The two refusals of the fetch boxes that a start's driver stage reaches beside the pool's each read as their own bound: the request driver's, of boxes that together pass the receive view's data capacity, and the engine client's, of boxes below one fetch window.
///
/// The case rejects a sentence of the one printed for the other.
#[test]
fn the_two_refusals_of_the_fetch_boxes_each_read_as_their_own_bound() {
    assert_eq!(
        Worded(&DriverError::Boxes).to_string(),
        "the clients' fetch boxes, `clients.fetch.boxes`, together pass the data capacity of the receive view"
    );
    let below = DriverError::Client(ClientError::Fetch(FetchCoreError::Boxes));
    assert_eq!(
        Worded(&below).to_string(),
        "the engine client refused its build: the fetch boxes, `clients.fetch.boxes`, hold fewer than one fetch window, `clients.fetch.window` as the engine clamps it"
    );
}
