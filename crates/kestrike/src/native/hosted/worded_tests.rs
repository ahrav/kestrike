//! The engine's refusals in words: each sentence holds the values its error carries and the number of the constant that states its bound, and the pool's sentence names the bound that failed.

use super::worded::Worded;
use crate::net::driver::DriverError;
use crate::net::{
    ClientConfigField, ClientError, EndpointConfigError, FRAGMENT_LEN, FRAME_OVERHEAD,
    FetchCoreError, KeyError, MAX_DATAGRAM, SourcesError,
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

/// The engine client refuses its receive pool by three bounds under one kind, and the sentence names the ones that failed, each with the values it read: fewer data buffers than fetch boxes, a reserve below the ring plus a batch, and a data room below one datagram. Each of the first three rows fails one bound and meets the other two at equality, and the fourth fails all three with five counts that differ from each other. A value that meets all three, which the engine's check does not form, states its six values.
///
/// The case rejects a sentence that names a bound its values meet, one that leaves out the ring, which no field of the configuration states, one that reads the reserve against the ring alone, and one that prints one count in another's place.
#[test]
fn the_pool_s_sentence_names_each_bound_that_failed_with_the_values_it_read() {
    let room = u32::try_from(MAX_DATAGRAM).expect("a datagram's bytes");
    let boxes = "the receive pool's 15 data buffers are fewer than the fetch boxes, `clients.fetch.boxes`, 16";
    let reserve = "the reserve of 19 buffers, `dataplane.reserve`, is below the transport's receive ring of 12 plus one batch, `clients.batch`, of 8";
    let short = format!(
        "a receive buffer's data room of {} bytes is shorter than one datagram, {MAX_DATAGRAM} bytes",
        room - 1
    );
    assert_eq!(pool([15, 16, 20, 12, 8, room]), boxes);
    assert_eq!(pool([16, 16, 19, 12, 8, room]), reserve);
    assert_eq!(pool([16, 16, 20, 12, 8, room - 1]), short);
    assert_eq!(
        pool([15, 16, 19, 12, 8, room - 1]),
        format!("{boxes}; {reserve}; {short}")
    );
    assert_eq!(
        pool([17, 16, 21, 12, 8, room + 1]),
        format!(
            "the receive pool is refused with 17 data buffers for 16 fetch boxes, a reserve of 21 buffers for a receive ring of 12 and a batch of 8, and a data room of {} bytes",
            room + 1
        ),
        "a value none of whose bounds reads as failed states its six values"
    );
}

/// A budget's refusal reads as the bytes its refused charge needed in all, the use and the charge together, beside the limit, under each error that carries one, and each names what the budget does not hold.
///
/// The case rejects a sentence that prints the last charge where the bytes needed stand: with 60 bytes charged, a charge of 50 needs 110. It rejects one error's sentence printed for another's, a budget's refusal that drops its bytes, and a sentence that prints a sum past a count of bytes as a total: 60 charged and a charge of `usize::MAX` state no number of bytes needed, and neither does that charge over a use of zero, which a sentence that only asks whether the two add would print as a total.
#[test]
fn a_budget_s_sentence_reads_the_bytes_needed_and_not_the_last_charge() {
    let exceeded = EngineBudgetExceeded {
        limit: 100,
        used: 60,
        requested: 50,
    };
    let needed = "110 bytes are needed, 60 charged and 50 more, and the limit is 100";
    assert_eq!(Worded(&exceeded).to_string(), needed);
    // A charge of `usize::MAX`, the mark of a count that cannot be formed, over 60 bytes charged: the sum passes a count of bytes, so the sentence states no total.
    let uncounted = EngineBudgetExceeded {
        requested: usize::MAX,
        ..exceeded
    };
    assert_eq!(
        Worded(&uncounted).to_string(),
        "the bytes needed pass what a count of bytes holds, with 60 charged, and the limit is 100"
    );
    // The same mark over a use of zero, the value the configuration's checks form where the entries' own bytes cannot be counted: the two would add to a number, and the sentence still states no total.
    let from_nothing = EngineBudgetExceeded {
        limit: 1,
        used: 0,
        requested: usize::MAX,
    };
    assert_eq!(
        Worded(&from_nothing).to_string(),
        "the bytes needed pass what a count of bytes holds, with 0 charged, and the limit is 1"
    );
    let limit = "the budget, `dataplane.engine_bytes`, does not hold";
    let client = "the engine client refused its build";
    let rows = [
        (
            Worded(&SourcesError::Budget(exceeded)).to_string(),
            format!("{limit} the source slots' records: {needed}"),
        ),
        (
            Worded(&DriverError::Budget(exceeded)).to_string(),
            format!(
                "{limit} the driver's table, its hub, what it holds of each endpoint or a client's request table: {needed}"
            ),
        ),
        (
            Worded(&DriverError::Client(ClientError::Keys(KeyError::Budget(
                exceeded,
            ))))
            .to_string(),
            format!("{client}: {limit} the key ring: {needed}"),
        ),
        (
            Worded(&DriverError::Client(ClientError::Fetch(
                FetchCoreError::Budget(exceeded),
            )))
            .to_string(),
            format!("{client}: {limit} the client's request structures: {needed}"),
        ),
        (
            Worded(&DriverError::Client(ClientError::Budget(exceeded))).to_string(),
            format!("{client}: {limit} the client's sessions and its turn's scratch: {needed}"),
        ),
    ];
    for (read, sentence) in rows {
        assert_eq!(read, sentence);
    }
}

/// A validator's refusal reads as a sentence with the value it carries and the number of the constant that states its bound, and prints no kind's name alone.
///
/// The case rejects a sentence whose number differs from the number its constant holds, and one that prints the refusal's `Debug` form. It compares printed numbers, so a number written out that equals its constant's passes.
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

/// The two refusals of the fetch boxes beside the pool's each read as their own bound: the request driver's, of boxes that together pass the receive view's data capacity, with the two fields and the pool's retired buffers that form that capacity, and the engine client's, of boxes below one fetch window. Of the two, a start's driver stage reaches neither by a value its configuration states: the configuration's checks refuse boxes below the window, and boxes that together pass the receive pool's count less the reserve, ahead of every stage. The request driver's stands for a receive view whose data capacity a retired buffer lowered, and the engine client's in its own construction.
///
/// The case rejects a sentence of the one printed for the other, a driver's sentence that names the capacity by no field of the configuration, and one that names the pool's count less the reserve as that capacity with no word of the pool's retired buffers or of the floor at zero.
#[test]
fn the_two_refusals_of_the_fetch_boxes_each_read_as_their_own_bound() {
    assert_eq!(
        Worded(&DriverError::Boxes).to_string(),
        "the clients' fetch boxes, `clients.fetch.boxes`, together pass the data capacity of the receive view, the count of the `PacketReceive` pool of `dataplane.pools` less `dataplane.reserve` and less each retired buffer of that pool, and no less than zero"
    );
    let below = DriverError::Client(ClientError::Fetch(FetchCoreError::Boxes));
    assert_eq!(
        Worded(&below).to_string(),
        "the engine client refused its build: the fetch boxes, `clients.fetch.boxes`, hold fewer than one fetch window, `clients.fetch.window` as the engine clamps it"
    );
}

/// The engine client's refusal of a retry interval of zero reads by the interval's own field, under the request driver's build as a start's driver stage prints it.
///
/// The case rejects one sentence for both intervals, and a sentence that prints the kind and names no field.
#[test]
fn a_refused_retry_interval_reads_by_its_own_field() {
    let read = [
        ClientConfigField::FetchRetryUs,
        ClientConfigField::UploadRetryUs,
    ]
    .map(|field| Worded(&DriverError::Client(ClientError::Config(field))).to_string());
    assert_eq!(
        read,
        [
            "the engine client refused its build: the fetch retry interval, `clients.fetch.retry_us`, is zero",
            "the engine client refused its build: the upload retry interval, `clients.upload.retry_us`, is zero",
        ]
    );
}
