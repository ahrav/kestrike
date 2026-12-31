//! The engine's refusals in words: the text a hosted refusal's line holds for an error of the engine, the request driver or the arena under it.
//!
//! Invariants owned by this module:
//!
//! - WORDED HERE, FOR THE HOSTED LINES ALONE: [`Worded`] is this module's own type over a borrowed error, so the types of the engine, the request driver and the storage layer hold no trait implementation for these lines. The lines of a refused configuration and of a refused stage hold these words for the error under them.
//! - A NUMBER COMES FROM ITS CONSTANT OR ITS ERROR: a bound's number is read from the constant that states it and a value from the error that carries it, so no sentence copies a number.
//! - THE BYTES NEEDED, NOT THE LAST CHARGE: a budget's refusal reads as the bytes its refused charge needed in all, the budget's use and that charge together, beside the limit. The charge alone understates what the limit is to hold whenever the budget was in use. Where the charge is `usize::MAX`, the mark of a count that cannot be formed, whatever the use reads, or where the use and the charge together pass what a count of bytes holds, the sentence states no total: it says that the bytes needed pass a count of bytes and gives the bytes charged and the limit.
//! - THE POOL'S LINE NAMES THE BOUND THAT FAILED: the engine client refuses its receive pool by three bounds under one kind, which carries the six values they read. The sentence forms each bound from those values as the kind's own text states it and names the ones that fail, each with its values, the transport's receive ring among them, which no field of the configuration states. A value none of whose bounds reads as failed, which the engine's check does not form, reads as the six values, so the line never stands without a cause.
//!
//! A kind no hosted start reaches, as a key set of several principals, reads as one general sentence: the typed value holds what the sentence leaves out.

use std::fmt::{self, Display, Formatter};

use crate::net::driver::{DriverError, INVALIDATED_INBOX};
use crate::net::{
    ClientConfigField, ClientError, EndpointConfigError, EntropyError, FRAGMENT_LEN,
    FRAME_OVERHEAD, FetchCoreError, KeyError, MAX_DATAGRAM, MAX_REQUEST_SLOTS, MAX_SLOT_CAP,
    MAX_WINDOW, PacketPoolError, SourcesError,
};
use crate::storage::{BufferConfigError, EngineBudgetExceeded, IO_UNIT};

/// An error of the engine, the request driver or the arena, borrowed to be printed as a sentence inside a hosted refusal's line.
pub(super) struct Worded<'a, T>(pub(super) &'a T);

/// Writes the one sentence of a start's budget that does not hold `what`, with the budget's own refusal: every worded line of a budget's refusal under a stage, of the clients' memory, the source slots, the request driver and the engine client, names the limit's field and the bytes needed the same way.
pub(super) fn short_of(
    f: &mut Formatter<'_>,
    what: &str,
    exceeded: &EngineBudgetExceeded,
) -> fmt::Result {
    let needed = Worded(exceeded);
    write!(
        f,
        "the budget, `dataplane.engine_bytes`, does not hold {what}: {needed}"
    )
}

/// THE BYTES NEEDED, NOT THE LAST CHARGE.
impl Display for Worded<'_, EngineBudgetExceeded> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let EngineBudgetExceeded {
            limit,
            used,
            requested,
        } = *self.0;
        // A charge of `usize::MAX` marks a count that cannot be formed, also over a use of zero, where the sum would form.
        let counted = requested != usize::MAX;
        match used.checked_add(requested).filter(|_| counted) {
            Some(needed) => write!(
                f,
                "{needed} bytes are needed, {used} charged and {requested} more, and the limit is {limit}"
            ),
            None => write!(
                f,
                "the bytes needed pass what a count of bytes holds, with {used} charged, and the limit is {limit}"
            ),
        }
    }
}

/// The arena's validator, whose refusals name the dataplane's nodes or its pools.
impl Display for Worded<'_, BufferConfigError> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.0 {
            BufferConfigError::EmptyNodeMask => f.write_str("the mask names no node"),
            BufferConfigError::NoPools => f.write_str("the list holds no pool"),
            BufferConfigError::DuplicateKind(kind) => {
                write!(f, "the list holds the `{kind:?}` pool more than once")
            }
            BufferConfigError::ZeroCount(kind) => {
                write!(f, "the `{kind:?}` pool holds no buffer")
            }
            BufferConfigError::ZeroBufferLen(kind) => {
                write!(f, "the `{kind:?}` pool's buffers hold no byte")
            }
            BufferConfigError::MisalignedBufferLen { kind, buffer_len } => write!(
                f,
                "the `{kind:?}` pool's buffers of {buffer_len} bytes are no power of two of at least {IO_UNIT} bytes that divides the page size, `dataplane.page`"
            ),
            BufferConfigError::BackingOverflow => f.write_str(
                "the pools' bytes, with their padding and rounded up to the page size, `dataplane.page`, overflow",
            ),
            BufferConfigError::BackingTooLarge { backing_len } => write!(
                f,
                "the pools' backing of {backing_len} bytes passes the largest extent of one mapping, {} bytes",
                isize::MAX
            ),
        }
    }
}

/// The endpoint's validator, whose refusals name the client's caps, its batch, the dataplane's pools or its reserve.
impl Display for Worded<'_, EndpointConfigError> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        use EndpointConfigError as Endpoint;
        match self.0 {
            Endpoint::NoPeers => f.write_str("the endpoint's shape names no peer"),
            Endpoint::RequestSlots => write!(
                f,
                "the request slots, `slots`, are zero or above {MAX_REQUEST_SLOTS}"
            ),
            Endpoint::PeerRequests => f.write_str(
                "the requests of one peer are zero or, over every peer, pass the request slots, `slots`",
            ),
            Endpoint::MissingKind(kind) => write!(f, "the list holds no `{kind:?}` pool"),
            Endpoint::ReceiveRoom { data_room } => write!(
                f,
                "a `PacketReceive` buffer's data room of {data_room} bytes is shorter than one frame: a datagram of {MAX_DATAGRAM} bytes behind {FRAME_OVERHEAD} bytes of headers"
            ),
            Endpoint::Batch => {
                f.write_str("the batch is zero or above the receive reserve, `dataplane.reserve`")
            }
            Endpoint::Ring {
                reserve,
                ring,
                batch,
            } => write!(
                f,
                "the reserve of {reserve} buffers is below the stated receive ring of {ring} plus one batch, `clients.batch`, of {batch}"
            ),
            Endpoint::Receive(PacketPoolError::Reserve) => f.write_str(
                "the reserve is not below the count of the `PacketReceive` pool of `dataplane.pools`",
            ),
            Endpoint::Receive(PacketPoolError::Kind) => {
                f.write_str("the list holds no `PacketReceive` pool")
            }
            Endpoint::Receive(PacketPoolError::Layout) => f.write_str(
                "a `PacketReceive` buffer holds no data room behind the native object layout",
            ),
            Endpoint::Receive(PacketPoolError::InUse) => {
                f.write_str("another view holds the `PacketReceive` pool")
            }
            Endpoint::Overflow => {
                f.write_str("the endpoint's charge for these caps overflows a count of bytes")
            }
        }
    }
}

/// The source slots' refusals, of the arena's `ReadResponse` pool a put sends from.
impl Display for Worded<'_, SourcesError> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.0 {
            SourcesError::Count => f.write_str(
                "the source slots asked pass the arena's `ReadResponse` buffers or the count a frame's slot index names",
            ),
            SourcesError::Capacity => write!(
                f,
                "a `ReadResponse` buffer is shorter than one fragment, {FRAGMENT_LEN} bytes"
            ),
            SourcesError::Exhausted => f.write_str(
                "fewer `ReadResponse` buffers are free than the source slots asked, or the arena refused one",
            ),
            SourcesError::Budget(exceeded) => short_of(f, "the source slots' records", exceeded),
        }
    }
}

/// The request driver's refusal of its build.
impl Display for Worded<'_, DriverError> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.0 {
            DriverError::Entries => f.write_str(
                "the driver's table would hold no operation, or its memory was reserved for another count of entries than the configuration's",
            ),
            DriverError::Clients => f.write_str(
                "there is no client, there are more than a peer index names, or the memory holds another count of boards and sources than there are clients",
            ),
            DriverError::Slots => f.write_str("`slots` is no slot list over the clients"),
            DriverError::Batch => write!(
                f,
                "a client's batch, `clients.batch`, is above {INVALIDATED_INBOX}, the INVALIDATED frames the engine keeps between two turns"
            ),
            DriverError::BackoffCeiling => f.write_str(
                "`backoff_ceiling_us` lies below a client's opening time, or that time is zero or past its range",
            ),
            DriverError::SilenceFloor => f.write_str(
                "`silence_floor_us` lies below the larger retry interval of a client's fetch and upload",
            ),
            DriverError::Boxes => f.write_str(
                "the clients' fetch boxes, `clients.fetch.boxes`, together pass the data capacity of the receive view, the count of the `PacketReceive` pool of `dataplane.pools` less `dataplane.reserve`",
            ),
            DriverError::Routes => f.write_str(
                "the shard route table holds fewer routes than the slots need, or no place for a slot's declared shard",
            ),
            DriverError::Nonce => f.write_str("the boot-nonce fill handed two clients one nonce"),
            DriverError::Budget(exceeded) => short_of(
                f,
                "the driver's table, its hub, what it holds of each endpoint or a client's request table",
                exceeded,
            ),
            DriverError::Client(refused) => {
                write!(f, "the engine client refused its build: {}", Worded(refused))
            }
        }
    }
}

/// The engine client's refusal of its build. THE POOL'S LINE NAMES THE BOUND THAT FAILED.
impl Display for Worded<'_, ClientError> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match *self.0 {
            ClientError::Entropy(EntropyError::Unavailable { code }) => write!(
                f,
                "the system gave no boot nonce: its entropy call failed with error number {code}, 0 for a short fill"
            ),
            ClientError::Entropy(EntropyError::Zero) => {
                f.write_str("the system gave a boot nonce of all zeros")
            }
            ClientError::Entropy(EntropyError::Refused { .. }) => {
                f.write_str("a simulated entropy source refused the boot nonce's draw")
            }
            ClientError::Entropy(EntropyError::Repeated) => {
                f.write_str("the entropy source gave one value to two draws")
            }
            ClientError::Keys(KeyError::Budget(exceeded)) => short_of(f, "the key ring", &exceeded),
            ClientError::Keys(
                KeyError::Missing { .. }
                | KeyError::Malformed { .. }
                | KeyError::Unknown { .. }
                | KeyError::Duplicate { .. }
                | KeyError::Shared { .. }
                | KeyError::SameEpoch { .. }
                | KeyError::Count { .. },
            ) => f.write_str("the key ring refused the runtime's one key"),
            ClientError::Fetch(FetchCoreError::Budget(exceeded)) => {
                short_of(f, "the client's request structures", &exceeded)
            }
            ClientError::Fetch(FetchCoreError::Boxes) => f.write_str(
                "the fetch boxes, `clients.fetch.boxes`, hold fewer than one fetch window, `clients.fetch.window` as the engine clamps it",
            ),
            ClientError::Fetch(
                FetchCoreError::Board { .. }
                | FetchCoreError::BoardInUse
                | FetchCoreError::Paired
                | FetchCoreError::Sources { .. },
            ) => f.write_str("the engine refused the client's request structures"),
            ClientError::Budget(exceeded) => {
                short_of(f, "the client's sessions and its turn's scratch", &exceeded)
            }
            ClientError::Config(ClientConfigField::FetchRetryUs) => {
                f.write_str("the fetch retry interval, `clients.fetch.retry_us`, is zero")
            }
            ClientError::Config(ClientConfigField::UploadRetryUs) => {
                f.write_str("the upload retry interval, `clients.upload.retry_us`, is zero")
            }
            ClientError::Batch => f.write_str("the batch, `clients.batch`, is zero"),
            ClientError::Caps => write!(
                f,
                "a session cap of `clients.caps` lies outside the wire's range: `slots` in 1 through {MAX_SLOT_CAP}, `window` in 1 through {MAX_WINDOW}"
            ),
            ClientError::Pool {
                data_cap,
                boxes,
                reserve,
                ring,
                batch,
                data_room,
            } => {
                let mut and = "";
                if data_cap < boxes {
                    write!(
                        f,
                        "the receive pool's {data_cap} data buffers are fewer than the fetch boxes, `clients.fetch.boxes`, {boxes}"
                    )?;
                    and = "; ";
                }
                if u64::from(reserve) < u64::from(ring) + u64::from(batch) {
                    write!(
                        f,
                        "{and}the reserve of {reserve} buffers, `dataplane.reserve`, is below the transport's receive ring of {ring} plus one batch, `clients.batch`, of {batch}"
                    )?;
                    and = "; ";
                }
                if (data_room as usize) < MAX_DATAGRAM {
                    write!(
                        f,
                        "{and}a receive buffer's data room of {data_room} bytes is shorter than one datagram, {MAX_DATAGRAM} bytes"
                    )?;
                    and = "; ";
                }
                if and.is_empty() {
                    write!(
                        f,
                        "the receive pool is refused with {data_cap} data buffers for {boxes} fetch boxes, a reserve of {reserve} buffers for a receive ring of {ring} and a batch of {batch}, and a data room of {data_room} bytes"
                    )?;
                }
                Ok(())
            }
        }
    }
}
