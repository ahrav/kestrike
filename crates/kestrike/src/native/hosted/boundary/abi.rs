//! The records and the numbers of `kestrike.h`, as the library's own build reads them: each `#[repr(C)]` type is one struct of the header, member for member, and each enumeration of the hosted client that the header numbers takes its numbers here.
//!
//! Invariants owned by this module:
//!
//! - ONE LAYOUT: every member of a record is a fixed-width integer, an array of them, a pointer or another record of this module, in the header's order, so the C compiler and this build lay a record out alike. No member is a `bool` or an `enum`.
//! - ZERO NAMES NOTHING: no enumeration and no presence member holds the number zero.
//! - A NUMBER STAYS: each enumeration is numbered by a match with no catch-all arm, so a later member of the hosted client stops the build here until it takes the next free number of its range, and moves none. Where a caller passes an enumeration in, a second match reads the word back, and it is the cases, over every member, that hold it to the first: the compiler holds the numbering's direction alone. An outcome's number is the one its own enumeration gives it, and the match holds its members alone.

use super::super::{
    ConfigError, KeyFunction, Outcome, Refusal, Rekeyed, Stage, StartError, Supervision,
    Taken as Found,
};
use crate::native::bringup::{self, ReleaseStage};
use crate::net::{EndpointConfigError, FetchLadderError, PacketPoolError, SessionState};
use crate::storage::{BufferConfigError, HugepageSize, PoolKind};

/// The generation of the interface's ABI: the header's constant, the second head word its initializer writes, and the version call's answer.
pub const VERSION: u32 = 7;
/// A call of the boundary that ran to its end and wrote its out-parameter, where it has one. What the handle answered, a refusal's cause among them, stands in that record.
pub const OK: i32 = 0;
/// A call the boundary refused for an argument: it wrote no out-parameter and changed nothing.
pub const REFUSED: i32 = 1;
/// A call whose body panicked, which the one guard caught.
pub const PANICKED: i32 = 2;
/// A start that found the process's one start taken: another start is under way, or an earlier one took it, whether it came up, was stopped since, or failed behind the point that spends it. It names no runtime and no token, and it is held for one loaded image of the library: a process that links the client directly and also loads this library is outside what the boundary promises.
pub const START_STARTED: i32 = 3;
/// A start the hosted client returned as contained: the one start error whose call writes its out-parameter, the stages the start holds and no runtime's token. The process is to stay alive until the host or the device is confirmed contained from outside.
pub const START_CONTAINED: i32 = 4;
/// A stop that returned on a containment's notice and read no release: beside a contained start the one answer other than [`OK`] whose call writes its out-parameter, the report with the containment's outcome, no release stage and the stages the start completed. The process is to stay alive until the host or the device is confirmed contained from outside. [`OK`] from a stop therefore says that the stop read its release and the process may end.
pub const STOP_CONTAINED: i32 = 5;
/// A start whose configuration record's head words differ from the library's own size and version: the configuration's start error, under a number no field of the handle's configuration holds.
pub const START_CONFIG_RECORD: i32 = 100;
/// A start whose count of entries is refused: by the handle's checks of `entries`, or by the boundary where it could not reserve its own places for that many entries. The two share the number, and neither spent the process's start.
pub(super) const START_CONFIG_ENTRIES: i32 = 122;
/// A presence member's value for a value that is absent.
pub const ABSENT: u32 = 1;
/// A presence member's value for a value that is present.
pub const PRESENT: u32 = 2;
/// The most elements a list of the configuration holds: the engine's own bound of its peers.
pub const LIST_CAP: u32 = u16::MAX as u32;
/// The most bytes a path of the configuration holds, and the most a controller's endpoint id.
pub const PATH_CAP: u32 = 4096;
/// The stages of the bring-up, which bound the stages a contained start's result and a contained stop's report name as held.
pub const STAGES: usize = 16;
/// A take found no terminal yet, ahead of the request's deadline: the request still runs. A wait never answers so.
pub const TAKEN_PENDING: u32 = 1;
/// A take or a wait found the request's one completion, which the tables keep under its ticket until its release.
pub const TAKEN_DONE: u32 = 2;
/// A take or a wait found no request under the ticket. The answer tells no ground from another; among them, its completion was taken, it was cancelled, its entry holds a later request, or the ticket never named one.
pub const TAKEN_GONE: u32 = 3;
/// A cancel ended nothing: its ticket named no request, as one whose completion was taken or that an earlier cancel ended.
pub const CANCEL_NOTHING: u32 = 1;
/// This cancel gave up its ticket's answer: an unread completion is discarded, and a later take or wait reads gone. It says nothing of what the request did at the owner: a cancelled put may still publish or have published, and an invalidate that was sent may have applied.
pub const CANCEL_ENDED: u32 = 2;

/// One pool of the arena: `kestrike_pool`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Pool {
    pub kind: u32,
    pub count: u32,
    pub buffer_len: u32,
}

/// One peer's address, its four octets in network order, and its base UDP port, a number in the host's byte order: `kestrike_peer`. A caller that copies from a `sockaddr_in` passes `ntohs(sin_port)`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Peer {
    pub address: [u8; 4],
    pub port: u16,
}

/// One slot of the hosted client, its shard and the endpoints that may serve it as a list: `kestrike_slot`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Slot {
    pub endpoints: *const u32,
    pub endpoints_count: u32,
    pub shard: u32,
}

/// The engine's client configuration for one peer, a member for each leaf value: `kestrike_client`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Client {
    pub fetch_retry_us: u64,
    pub upload_retry_us: u64,
    pub bootstrap_retry_us: u64,
    pub endpoint: u32,
    pub principal: u32,
    pub slots: u32,
    pub window: u32,
    pub fetch_attempts: u32,
    pub fetch_window: u32,
    pub fetch_boxes: u32,
    pub upload_attempts: u32,
    pub bootstrap_attempts: u32,
    pub batch: u32,
}

/// What a C caller starts from, a member for each leaf value of the handle's configuration behind the two head words: `kestrike_config`. `key_function` is a number of [`key_function`] and `supervisor` one of [`supervisor`]. A list is a pointer and a count, a path a pointer and a length in bytes, and the credential 32 bytes behind a pointer. `port`, the client's own base UDP port, is a number in the host's byte order, as a peer's is. The four members `controller_*` are the controller supervisor's channel, read only where `supervisor` numbers that one: its endpoint's id, bytes behind a pointer under their length as a path's are, and the two open descriptors its request is written to and its acknowledgement is read from, of which the build keeps duplicates of its own.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// The record's size in the caller's build, which the header's initializer writes.
    pub size: u32,
    /// The ABI version of the caller's header, which the header's initializer writes.
    pub version: u32,
    pub pools: *const Pool,
    pub nodes: *const u32,
    pub peers: *const Peer,
    pub hugepage_dir: *const u8,
    pub mappings: *const u8,
    pub key: *const u8,
    pub clients: *const Client,
    pub slots: *const Slot,
    pub controller_endpoint: *const u8,
    pub batch: u64,
    pub recovery_us: u64,
    pub teardown_us: u64,
    pub engine_bytes: u64,
    pub idle_sleep_us: u64,
    pub backoff_ceiling_us: u64,
    pub silence_floor_us: u64,
    pub pools_count: u32,
    pub nodes_count: u32,
    pub peers_count: u32,
    pub hugepage_dir_len: u32,
    pub mappings_len: u32,
    pub clients_count: u32,
    pub slots_count: u32,
    pub page: u32,
    pub reserve: u32,
    pub descriptors: u32,
    pub no_iommu: u32,
    pub principal: u32,
    pub key_epoch: u32,
    pub entries: u32,
    pub metadata_cap: u32,
    pub body_cap: u32,
    /// The key function, a number of the closed set: [`key_function`].
    pub key_function: u32,
    /// The supervisor, a number of the closed set: [`supervisor`].
    pub supervisor: u32,
    pub controller_endpoint_len: u32,
    pub controller_requests: i32,
    pub controller_acknowledgements: i32,
    pub port: u16,
}

/// The name of one started runtime, which its stop spends: `kestrike_runtime_token`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeToken {
    pub slot: u32,
    pub generation: u64,
}

/// The name of one runtime's handle, valid until the process exits: `kestrike_handle_token`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandleToken {
    pub slot: u32,
    pub generation: u64,
}

/// What a start writes: `kestrike_start_result`. A start that came up writes its runtime's token, with `held_present` absent. A contained start writes the all-zero token, which names nothing, and under `held_present` the stages it holds: `held_count` numbers of the bring-up's stages in the start's order, each a stage's number among the start errors, in the first places of `held`. A place behind the count reads zero.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartResult {
    pub runtime: RuntimeToken,
    pub held_present: u32,
    pub held_count: u32,
    pub held: [u32; STAGES],
}

/// What a stop left: `kestrike_stop_report`. `outcome` is the stop's outcome, under `outcome_present`, which reads present in every report: the stop's number behind the port's proven stop, the one the stop gave each request that had no terminal, but for a put that still waited in its entry, which ends as not started; and the containment's number where the release shows no proven stop, where the stop contained the runtime and those requests ended contained. `held` is the release stage the release is held at, under `held_present`. `stages_present` reads present where the stop returned on a containment's notice, with no release read, which is the stop that returns [`STOP_CONTAINED`]: `stages_count` numbers of the bring-up's stages the start completed stand in the first places of `stages`, each of which counts as held, and the process is to stay alive. Nothing is held only where both presence members read absent.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopReport {
    pub outcome_present: u32,
    pub held_present: u32,
    pub held: u32,
    pub stages_present: u32,
    pub stages_count: u32,
    pub stages: [u32; STAGES],
    pub outcome: u8,
}

/// One snapshot of the runtime's counters: `kestrike_counters_record`. The members `fetch_*` are the engine's fetch report, under `fetch_present`, and the members `refusals_*` are the request driver's counts of the gets the engine refused at admission, a get once for a cause, under `refusals_present`; an absent group's members read zero and say nothing. `strangers` counts the datagrams of no configured endpoint as the last finished turn left the count, and reads zero until a turn has finished. `key_epoch` and `rekeys_decided` are the pair of the last rekey decision that was written: the key epoch in force and the count of the rekeys a turn claimed and decided.
///
/// Three members of the fetch report are not plain counts of one event. `fetch_gets_per_datagram[k - 1]` counts the datagrams the transport took that carried `k` GET frames. `fetch_first_send_us` is a sum, in microseconds and saturating, of the time from each GET's admission to the poll in which the transport took its first GET frame. `fetch_first_sends` counts those times by size: bucket `k` starts at `2^k` microseconds, bucket 0 also counts zero, and the last bucket counts every time at or above its start.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CountersRecord {
    pub entries_in_use: u64,
    pub busy: u64,
    pub late_results: u64,
    pub fetch_get_retries: u64,
    pub fetch_ack_retries: u64,
    pub fetch_gap_acks: u64,
    pub fetch_parked_answers: u64,
    pub fetch_reordered: u64,
    pub fetch_dropped: u64,
    pub fetch_data_pressure: u64,
    pub fetch_complete: u64,
    pub fetch_missing: u64,
    pub fetch_pressure: u64,
    pub fetch_failed: u64,
    pub fetch_incomplete: u64,
    pub fetch_timed_out: u64,
    pub fetch_cancelled: u64,
    pub fetch_session_ended: u64,
    pub fetch_gets_per_datagram: [u64; 8],
    pub fetch_first_send_us: u64,
    pub fetch_first_sends: [u64; 24],
    pub refusals_no_session: u64,
    pub refusals_receive_pressure: u64,
    pub refusals_request_pressure: u64,
    pub refusals_unrouted: u64,
    pub strangers: u64,
    pub rekeys_decided: u64,
    pub fetch_present: u32,
    pub refusals_present: u32,
    pub key_epoch: u32,
}

/// One configured endpoint's row, as the last finished turn left it: `kestrike_peer_row`. `admitted` is a number of [`admitted`] and `state` one of [`session_state`]; `state` is where the client's latest opening stands and does not say whether a session serves, which `active_present` alone shows. `fault`, the shard the endpoint's last activating READY named in place of its slot's declared one, stands under `fault_present`. The active session's five members, `owner_nonce`, `shard`, `tenure_generation`, `tenure_epoch` and `tenure_host`, stand under `active_present` together; an absent member reads zero and says nothing.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerRow {
    pub activations: u64,
    pub tenure_generation: u64,
    pub slot: u32,
    pub admitted: u32,
    pub fault_present: u32,
    pub fault: u32,
    pub state: u32,
    pub active_present: u32,
    pub shard: u32,
    pub tenure_epoch: u32,
    pub owner_nonce: [u8; 16],
    pub tenure_host: [u8; 16],
}

/// The name of one request, the handle's own ticket member for member: `kestrike_ticket`. It is compared by its members, never by its bytes. It names a request within the handle it came from and holds no mark of that handle: a pair kept across a restart of the process, or passed beside another handle's token, can name another request.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
    pub entry: u32,
    pub generation: u64,
}

/// The name of one lent buffer of a handle, until its put or its release spends it: `kestrike_loan_token`. It names a loan within the handle it came from and holds no mark of that handle: a pair kept across a restart of the process, or passed beside another handle's token, can name another loan.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoanToken {
    pub slot: u32,
    pub generation: u64,
}

/// What a get, an invalidate and a put answer: `kestrike_submit_result`. The ticket stands under `ticket_present`; absent, the call was refused for `cause`, which reads zero beside a ticket. `attempted_us` is the handle's read of its clock for the call, for a put its lend's: the read stands behind the boundary's checks of the call's arguments and its lookup of the token, which may wait on the tables' lock. The deadline is judged at the handle's read of its clock for the submitting call, which for a get and an invalidate is the read `attempted_us` reports and for a put is a later one, at the put: so, while admission is open, a put made at or after its deadline is refused as invalid, also where its stamp stands ahead of the deadline. Behind a stop a put is refused as stopped, whatever its deadline. Its stamp is its lend's in either case.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubmitResult {
    pub ticket: Ticket,
    pub attempted_us: u64,
    pub ticket_present: u32,
    pub cause: u8,
}

/// What a lend answers: `kestrike_lend_result`. The loan stands under `loan_present`; absent, the lend was refused for `cause` at `attempted_us`, and both read zero beside a loan. `attempted_us` is the handle's read of its clock for the lend, which stands behind the boundary's check of the out-parameter and its lookup of the token, as a submit's does.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LendResult {
    pub loan: LoanToken,
    pub attempted_us: u64,
    pub loan_present: u32,
    pub cause: u8,
}

/// What a put states beside its loan: `kestrike_put`. The key is 32 bytes behind a pointer.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Put {
    pub key: *const u8,
    pub version: u64,
    pub intended_us: u64,
    pub deadline_us: u64,
    pub metadata_len: u32,
    pub body_len: u32,
    pub ttl_ms: u32,
}

/// One request's completion: `kestrike_completion`. `bytes` points to `metadata_len + body_len` bytes and is null where that sum is zero; the status, the endpoint, the allocation and the admission's time each stand under a presence member, and an absent one reads zero and says nothing. `bytes` points into the entry's buffer that the kept completion holds: it is valid from the take or the wait that wrote the record until `completion_release` names the request's ticket, and no longer, and a copy of the record keeps nothing alive.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Completion {
    pub bytes: *const u8,
    pub allocation: u64,
    pub intended_us: u64,
    pub attempted_us: u64,
    pub admitted_us: u64,
    pub decided_us: u64,
    pub end_us: u64,
    pub metadata_len: u32,
    pub body_len: u32,
    pub endpoint: u32,
    pub status_present: u32,
    pub endpoint_present: u32,
    pub allocation_present: u32,
    pub admitted_present: u32,
    pub status: u16,
    pub outcome: u8,
}

/// What a take or a wait found: `kestrike_taken`. `completion` says something only where `state` reads [`TAKEN_DONE`]; under the other two its presence members read absent and every other member zero.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taken {
    pub completion: Completion,
    pub state: u32,
}

/// What a rekey answers: `kestrike_rekey_result`. `result` is a number of [`rekeyed`]. `cause`, under `cause_present`, is the refusal's cause of a refused rekey, a number of [`cause`], and reads zero beside every other result. `decision`, under `decision_present`, is the value the counters' `rekeys_decided` takes when this rekey's decision is finished: present for each result of a rekey that a turn claimed, and zero beside one no turn claimed.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RekeyResult {
    pub decision: u64,
    pub result: u32,
    pub cause_present: u32,
    pub decision_present: u32,
    pub cause: u8,
}

/// The number `kestrike_start` returns for `error`: one for each kind, for a refused configuration one for each field name the handle gives, and for a refused stage the stage.
pub fn start_error(error: &StartError) -> i32 {
    match error {
        StartError::Config(refused) => config_error(refused),
        StartError::Started => START_STARTED,
        StartError::Stage(refusal) => stage(refusal.stage),
        StartError::Contained { .. } => START_CONTAINED,
    }
}

/// The number of the field `ConfigError::field` names for `error`, 101 to 126. A name keeps its number: 101 to 123 follow the order in which that function names those fields, and `slots`, `supervisor` and `clients.fetch.boxes`, which it names among them, hold the next free numbers, 124, 125 and 126, each in the order it came. One arm for each name, each kind of the handle's refusals and of the validators it calls written out.
fn config_error(error: &ConfigError) -> i32 {
    use BufferConfigError as Arena;
    use ConfigError as Refused;
    use EndpointConfigError as Endpoint;
    use PacketPoolError as Packets;
    match error {
        Refused::Arena(Arena::EmptyNodeMask) => 101, // `dataplane.nodes`
        Refused::Arena(
            Arena::NoPools
            | Arena::DuplicateKind(_)
            | Arena::ZeroCount(_)
            | Arena::ZeroBufferLen(_)
            | Arena::MisalignedBufferLen { .. }
            | Arena::BackingOverflow
            | Arena::BackingTooLarge { .. },
        )
        | Refused::Endpoint(
            Endpoint::MissingKind(_)
            | Endpoint::ReceiveRoom { .. }
            | Endpoint::Receive(Packets::Kind | Packets::Layout | Packets::InUse),
        )
        | Refused::Sources
        | Refused::PacketRoom(_) => 102, // `dataplane.pools`
        Refused::Recovery => 103,                    // `dataplane.recovery`
        Refused::Teardown => 104,                    // `dataplane.teardown`
        Refused::Port => 105,                        // `dataplane.port`
        Refused::PeerPort | Refused::Peers => 106,   // `dataplane.peers`
        Refused::HugepageDir => 107,                 // `dataplane.hugepage_dir`
        Refused::DataplaneBatch => 108,              // `dataplane.batch`
        Refused::Mappings(_) => 109,                 // `mappings`
        Refused::Clients => 110,                     // `clients`
        Refused::Principal => 111,                   // `principal`
        Refused::Batch | Refused::Endpoint(Endpoint::Batch) => 112, // `clients.batch`
        Refused::Endpoint(Endpoint::Receive(Packets::Reserve) | Endpoint::Ring { .. }) => 113, // `dataplane.reserve`
        Refused::Endpoint(
            Endpoint::NoPeers
            | Endpoint::RequestSlots
            | Endpoint::PeerRequests
            | Endpoint::Overflow,
        )
        | Refused::Caps => 114, // `clients.caps`
        Refused::FetchLadder(FetchLadderError::RetryUs { .. }) => 115, // `clients.fetch.retry_us`
        Refused::FetchLadder(FetchLadderError::Attempts { .. }) => 116, // `clients.fetch.attempts`
        Refused::BootstrapAttempts => 117, // `clients.bootstrap_attempts`
        Refused::BootstrapRetry => 118,    // `clients.bootstrap_retry_us`
        Refused::BackoffCeiling => 119,    // `backoff_ceiling_us`
        Refused::SilenceFloor => 120,      // `silence_floor_us`
        Refused::EntryRoom => 121,         // `body_cap`
        Refused::Entries | Refused::EntryBytes(_) => START_CONFIG_ENTRIES, // `entries`
        Refused::EngineBytes { .. } => 123, // `dataplane.engine_bytes`
        Refused::Slots => 124,             // `slots`
        // A later client's refusal has the number of its kind's field: the record has no member for the client's index.
        Refused::Client { refusal, .. } => config_error(refusal),
        Refused::Supervisor(_) => 125,                  // `supervisor`
        Refused::FetchBoxes(_) | Refused::Boxes => 126, // `clients.fetch.boxes`
    }
}

/// The number of a refused stage of a start, 200 to 218 in the start's order: the polling thread, the bring-up's sixteen, the client's memory and the driver.
fn stage(stage: Stage) -> i32 {
    use bringup::Stage as Up;
    match stage {
        Stage::Thread => 200,
        Stage::Dataplane(Up::Arena) => 201,
        Stage::Dataplane(Up::Environment) => 202,
        Stage::Dataplane(Up::Registration) => 203,
        Stage::Dataplane(Up::CallerAttach) => 204,
        Stage::Dataplane(Up::PortAttach) => 205,
        Stage::Dataplane(Up::Map) => 206,
        Stage::Dataplane(Up::Verify) => 207,
        Stage::Dataplane(Up::CallerCheck) => 208,
        Stage::Dataplane(Up::View) => 209,
        Stage::Dataplane(Up::HeaderPool) => 210,
        Stage::Dataplane(Up::PayloadPool) => 211,
        Stage::Dataplane(Up::ReceivePool) => 212,
        Stage::Dataplane(Up::PortStart) => 213,
        Stage::Dataplane(Up::Stations) => 214,
        Stage::Dataplane(Up::Wire) => 215,
        Stage::Dataplane(Up::Burst) => 216,
        Stage::Memory => 217,
        Stage::Driver => 218,
    }
}

/// The count and the numbers of `stages`, the bring-up's stages a contained start or a contained stop holds, as their two records state them: each stage's number among the start errors, in the order given, in the first places, and zero behind them. The bring-up has [`STAGES`] stages and completes each once, so a list of more names none of this build's starts, and the stages past the room are left out.
pub(super) fn held(stages: impl Iterator<Item = bringup::Stage>) -> (u32, [u32; STAGES]) {
    let (mut count, mut numbers) = (0, [0; STAGES]);
    for (place, up) in numbers.iter_mut().zip(stages) {
        // A stage's number is 201 to 216, which its word holds.
        *place = stage(Stage::Dataplane(up)).unsigned_abs();
        count += 1;
    }
    (count, numbers)
}

/// The number of a release stage, 1 to 12 in the order the one release path runs them.
pub fn release_stage(stage: ReleaseStage) -> u32 {
    match stage {
        ReleaseStage::PortBack => 1,
        ReleaseStage::CallerStop => 2,
        ReleaseStage::PortStop => 3,
        ReleaseStage::ReceivePool => 4,
        ReleaseStage::HeaderPool => 5,
        ReleaseStage::PayloadPool => 6,
        ReleaseStage::Undo => 7,
        ReleaseStage::PortClose => 8,
        ReleaseStage::CallerDetach => 9,
        ReleaseStage::EnvironmentFinish => 10,
        ReleaseStage::ViewDrop => 11,
        ReleaseStage::ArenaRelease => 12,
    }
}

/// `pool_kind` returns the 1-based position of `kind` in `PoolKind::ALL`.
pub fn pool_kind(kind: PoolKind) -> u32 {
    match kind {
        PoolKind::ReadResponse => 1,
        PoolKind::ReceiveWrite => 2,
        PoolKind::Maintenance => 3,
        PoolKind::PacketReceive => 4,
        PoolKind::PacketHeader => 5,
        PoolKind::Reservation => 6,
        PoolKind::ReceiveSmall => 7,
    }
}

/// The pool kind `word` numbers, or `None` for a word that numbers none.
pub fn pool_kind_of(word: u32) -> Option<PoolKind> {
    match word {
        1 => Some(PoolKind::ReadResponse),
        2 => Some(PoolKind::ReceiveWrite),
        3 => Some(PoolKind::Maintenance),
        4 => Some(PoolKind::PacketReceive),
        5 => Some(PoolKind::PacketHeader),
        6 => Some(PoolKind::Reservation),
        7 => Some(PoolKind::ReceiveSmall),
        0 | 8..=u32::MAX => None,
    }
}

/// The number of a hugepage size: 1 two mebibytes, 2 one gibibyte.
pub fn page(size: HugepageSize) -> u32 {
    match size {
        HugepageSize::TwoMiB => 1,
        HugepageSize::OneGiB => 2,
    }
}

/// The hugepage size `word` numbers, or `None` for a word that numbers none.
pub fn page_of(word: u32) -> Option<HugepageSize> {
    match word {
        1 => Some(HugepageSize::TwoMiB),
        2 => Some(HugepageSize::OneGiB),
        0 | 3..=u32::MAX => None,
    }
}

/// The number of the host's stand on a start with no IOMMU: 1 refused, 2 allowed.
pub fn no_iommu(allowed: bool) -> u32 {
    match allowed {
        false => 1,
        true => 2,
    }
}

/// Whether `word` allows a start with no IOMMU, or `None` for a word that numbers neither stand.
pub fn no_iommu_of(word: u32) -> Option<bool> {
    match word {
        1 => Some(false),
        2 => Some(true),
        0 | 3..=u32::MAX => None,
    }
}

/// The presence member of a value that is `present`.
pub fn presence(present: bool) -> u32 {
    match present {
        false => ABSENT,
        true => PRESENT,
    }
}

/// The number of a key function of the closed set: 1 for its one member, the key number modulo the slot count.
pub fn key_function(function: KeyFunction) -> u32 {
    match function {
        KeyFunction::KeyNumber => 1,
    }
}

/// The key function `word` numbers, or `None` for a word that numbers none.
pub fn key_function_of(word: u32) -> Option<KeyFunction> {
    match word {
        1 => Some(KeyFunction::KeyNumber),
        0 | 2..=u32::MAX => None,
    }
}

/// The number of a supervisor of the closed set: 1 the parking one, 2 the controller one.
pub fn supervisor(supervision: &Supervision) -> u32 {
    match supervision {
        Supervision::Parking => 1,
        Supervision::Controller(_) => 2,
    }
}

/// Whether `word` numbers the controller supervisor, whose channel the record then gives, or `None` for a word that numbers neither supervisor.
pub fn supervisor_of(word: u32) -> Option<bool> {
    match word {
        1 => Some(false),
        2 => Some(true),
        0 | 3..=u32::MAX => None,
    }
}

/// The number of a rekey's result, 1 to 6 in the order the handle states them.
pub fn rekeyed(result: &Rekeyed) -> u32 {
    match result {
        Rekeyed::Done { .. } => 1,
        Rekeyed::Refused { .. } => 2,
        Rekeyed::SameEpoch { .. } => 3,
        Rekeyed::Draw { .. } => 4,
        Rekeyed::Expired => 5,
        Rekeyed::Unknown { .. } => 6,
    }
}

/// The number of an endpoint's admission: 1 where its last activating READY did not name its slot's declared shard, 2 where it did.
pub fn admitted(admitted: bool) -> u32 {
    match admitted {
        false => 1,
        true => 2,
    }
}

/// The number of a session's state, 1 to 4 in the order the engine's client states them.
pub fn session_state(state: SessionState) -> u32 {
    match state {
        SessionState::Idle => 1,
        SessionState::Opening => 2,
        SessionState::Active => 3,
        SessionState::Failed => 4,
    }
}

/// The number of an outcome: the one the contract gives it, which its own enumeration holds, 1 to 13. The match names every member and no catch-all arm, so a later one stops the build here until the match names it. 13 is a containment's: a take or a wait writes it for a request a containment ended, and a stop for a runtime it contained.
pub fn outcome(outcome: Outcome) -> u8 {
    match outcome {
        Outcome::Complete
        | Outcome::Missing
        | Outcome::Published
        | Outcome::Acknowledged
        | Outcome::NotStarted
        | Outcome::Failed
        | Outcome::Pressure
        | Outcome::Unknown
        | Outcome::OwnerUnavailable
        | Outcome::Expired
        | Outcome::Cancelled
        | Outcome::Stopped
        | Outcome::Contained => outcome as u8,
    }
}

/// The number of a refusal's cause: the one the contract gives it, which its own enumeration holds, 1 to 4. The match names every member and no catch-all arm, as [`outcome`]'s does. 4 is a contained runtime's, which a get, an invalidate, a lend, a put and a rekey each write.
pub fn cause(cause: Refusal) -> u8 {
    match cause {
        Refusal::Busy | Refusal::Invalid | Refusal::Stopped | Refusal::Contained => cause as u8,
    }
}

/// The state a take or a wait writes for what it found.
pub fn taken(found: &Found) -> u32 {
    match found {
        Found::Pending => TAKEN_PENDING,
        Found::Done(_) => TAKEN_DONE,
        Found::Gone => TAKEN_GONE,
    }
}

/// What a cancel writes: [`CANCEL_ENDED`] where this call gave up its ticket's answer, which says nothing of the request's effect at the owner, and [`CANCEL_NOTHING`] where the ticket named no request.
pub fn cancelled(ended: bool) -> u32 {
    match ended {
        false => CANCEL_NOTHING,
        true => CANCEL_ENDED,
    }
}
