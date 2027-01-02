//! The owner's PUT core bounds concurrent uploads by a global PUT cap and a per-peer PUT cap.
//!
//! - Coverage: with a fencing installed, a BEGIN starts an attempt only while [`Fencing::admits`] its key and version, and a ready FILL reaches the index insert only when the same check passes again just before it.
//! - Conservation: `live` and each peer's count equal the live PUT records in the request table, active and draining, because `release` lowers them only when `requests.release` frees the record.
//! - Lane packets: each occupied ring slot holds either a fragment awaiting copy or the slot's last copied fragment. The lane checks resends against the held packet's bytes. After releasing the packet, the lane compares fragment digests computed with the owner's resend key.
//! - Kept packets: `consume` moves the packet of each fragment that [`WritableFill::lend`] took into the lane's `kept` slot for the fragment's index. The lane compares a resend of that fragment with the kept packet's bytes, and `release` drops the kept packets when it frees the PUT's record.
//! - GET backlog: the request table counts active and draining GETs. The backlog check rejects a BEGIN with `RequestPressure` when the total reaches [`PutConfig::get_backlog`] and `2 * peers` times the issuing peer's count of them reaches `get_backlog` too. Rejection precedes allocation of a request slot, lane, or fill record. Existing PUTs continue, and a peer whose own count falls short passes this check whatever GETs the other peers hold.
//! - Reserves: [`OwnerConfig`](super::owner::OwnerConfig) bounds `puts` by `request_slots - get_reserve` and `peer_puts` by `peer_requests - peer_get_reserve`. These caps include draining PUTs to preserve GET headroom; each retired request slot reduces that headroom by one.
//! - Write commands: each peer's share is the volume's write share divided among the peers, rounded down. A turn lends: a PUT takes any write command the volume admits (WRITE-ROOM), so a peer's uploads use the commands other peers leave idle. A turn in which a PUT with a write to submit or an object to prime, of a peer holding fewer commands than its share, finds no command it may take, because the volume admits none, the turn's budget is spent, the device refuses its submit, the volume's READ-ORDER holds its write back, the pool gate its locator is read under is busy or its receive is refused for want of a receive-write buffer or takes part of its bytes and stops for want of one with no command submitted, is followed by a turn that lends nothing, in which a PUT takes a command only while its peer holds fewer than its share. A PUT whose every unit is submitted waits for its terminals and asks for no command. So from the turn after such a peer first finds none, and while a PUT of a peer below its share ends each turn with a write to submit and no command for it, every command goes to a peer below its share. Such a peer waits for a command for at most the terminals of the commands held beyond the other peers' shares and for the budget that earlier admissions of peers below their shares take; a wait for a buffer, the device or the pool gate lasts until the buffer frees, the device accepts or the gate quiets, or until the waiting PUT ends, and that PUT keeps from lending only the turn after each turn in which it found none. One such turn follows even a wait that ends in the turn it began: under [`PutConfig::commands`] of two or more, a turn in which the device refuses a submit can retry it with a command the turn has left, and when the device accepts the retry or the retry ends the PUT, the next turn lends nothing and that wait keeps no later turn from lending. At a nonzero `write_join`, the owner flushes the runs a turn's fills open behind that turn's progress pass, and a PUT takes a command only within [`Volume::turn_write_room`], so every write command a turn submits, by a flush or a fill, counts against that turn's [`PutConfig::commands`].
//! - Suffix log: a PUT's first PREPARE, the one that gives the PUT its shape, reads the tenure's suffix log once, ahead of any claim of the storage, under one try of the capture mutex ([`Storage::admits_prepare`](crate::storage::Storage::admits_prepare)). The read first holds the one verdict of the log on the widest record for the PUT's count of extents, a REPLACE, that no store step and no wait of the tenure clears, the tenure's bound: a record that would end at or past it ends the PUT in that turn `ObjectPressure`, before its READY and before any payload write. A required log that never opened, the capacity the log holds and a reserved or certified end below it refuse nothing there: the log's open clears the first and a store step raises the others, and the journal's room, below, reads each of them as short and waits for it. The read then gives that room. A placement of several extents asks the storage again ahead of its shard hold, which grants the upload ([`Storage::admits_fill_record`](crate::storage::Storage::admits_fill_record)): there each of those states refuses as the bound does, a required log that never opened and a reserved or certified end below the capacity `Contended` and the capacity `ObjectPressure`, and the refused placement returns what it placed. The record asked about is the widest for the count of extents, so a PUT whose narrower record would fit can be refused. Neither question reads anything else of the log: a full queue, a stalled block, a membership whose projected replay bound exceeds the log's entry cap and a record whose body the log refuses stay with the publication, which refuses such a PUT behind its payload write, also where the cause stood at the PREPARE. A log closed behind its open leaves the journal short of room at a PREPARE, as one that never opened does, and the shard hold asks nothing of it: a placement whose log closed behind its PREPARE is granted and refused at its publication. The answer reserves nothing. Where the log is required and has never opened, as one that came to be required behind the answer or one that a lost try left unread, and where the log is open and short of room that can still come, the PUT keeps its place at its publication, as the point on the journal's room states. A PUT whose wait ends under a log that never opened ends `Contended`, as a PUT that the reservation turns back under that log ends. In every other state in which the log does not take the record, the publication refuses the fill and the PUT ends `ObjectPressure` (`SuffixLog::shortage`). A PUT of one extent whose claim waits is asked for the journal's room again at each claim that asks for it. Where the log closed behind its open or stands at its bound with less than one widest record left, that claim ends the PUT `ObjectPressure`. A volume that is closed or withdrawn ends the PUT `Closed` at that read, ahead of the bound and of the journal's room. While a PUT waits ahead of its grant, for room, for a free run or for the journal's room, each turn reads that state ahead of its progress pass and ends every such PUT `Closed`, with no claim made and no room asked ([`Storage::closed_to_fills`](crate::storage::Storage::closed_to_fills)). A volume still coming up is not asked for the bound: where the journal has room, the claim or the hold behind the read refuses the PUT `Contended`, so that cause outranks the bound. A pressure cause does not: the claim alone reads it, so at the bound the PUT ends under the log's cause whatever the claim would have found. The read is one try of the capture mutex at that first PREPARE, each claim that asks for the journal's room takes one and each shard hold takes one, and a PREPARE sent again asks nothing; each try is a fixed allowance beside the reservation's work bound, which it does not debit, and a lost try refuses nothing.
//! - Order: each PUT slot retains its rank from admission until record release. Ranks increase in BEGIN admission order. Each progress pass reads only the ranks of waiting and stalled PUTs and of the journal's line and visits those PUTs in rank order, a stalled PUT only while the volume's write room is above zero, and a PUT of the line only until the journal refuses one. One pass grants at most [`GRANTS`] uploads, and the uploads it leaves come first in the next pass. Among PUTs admitted by the write-command rule, earlier admissions receive write commands, the turn's copy and command-byte budgets, and free runs first, so a later admission copies a held fragment from what the earlier admissions' held fragments leave of those budgets. PREPARE reserves and primes a one-extent PUT or starts placement of a larger PUT. A one-extent PREPARE that arrives while `report.run_waiters` is at least one and below `config.run_waiters` registers as a run waiter instead, and claims on later progress passes. At `config.run_waiters` it claims in its turn, and ends `StoragePressure` with no claim once the first run waiter has waited half of its span. A DATA resend incurs its comparison cost at receipt, before the turn's progress pass.
//! - Wire bindings: a PUT ERROR that tells the client its upload ended names the record's table handle, so the PUT's wire binding frees once that ERROR enters the sent prefix: the ERROR the end queues, and, while the ended record still holds the binding, the replay of its retained terminal or the `UnknownOutcome` that answers a frame after the row expired. An ended PUT whose writes are still outstanding then drains unbound, keeping its table slot, lane, peer share and write custody until `release`. A PUT whose client was sent no such ERROR keeps its binding until release. A PUT RESULT names no record: the call that queues it releases the record and its binding, before the reply can be sent.
//! - Journal room: At PREPARE, the read of the suffix log above, and at each claim in a progress pass, [`journal_admits`], check for one widest-body suffix record per grant-holding PUT plus one for the requesting PUT, beside the blocks that the suffix keeps for INVALIDATEs. At its first claim the pass reads how many PUTs hold a grant, and it adds one for each grant it makes. After a journal refusal, a single-extent PUT leaves the waiting set for the journal's line, and that refusal answers every later claim until the journal can have gained room: `journal_word` changes, or a grant-holding PUT ends. The next pass then asks for the line's PUTs in rank order, up to the first refusal. A multi-extent PUT ends at PREPARE; a single-extent waiter ends `run_wait_us` behind its client's last PREPARE if the journal's latest answer was a shortage, and 3 ms ahead of its own deadline at the latest, and the wait for a free run behind that room is `run_wait_us` long. Both refusals precede the grant and return `Contended` if the tenure requires a log that has never opened, or `ObjectPressure` otherwise. BEGIN grants zero bytes. A publication first calls [`Storage::suffix_short`](crate::storage::Storage::suffix_short). While that call returns a room stamp, the PUT keeps `Filling::Ready` and its fill, leaves the waiting set, and counts in [`PutReport::record_waiters`]. When [`Storage::suffix_room`](crate::storage::Storage::suffix_room) changes, and once the storage is closed or the device is lost, `record` calls `publish` for each such PUT in rank order and stops at the first that still waits. A PUT that reaches `publish` while `record_waiters` is nonzero joins them. `tick` ends a waiting PUT [`ANSWER_WAY_US`] ahead of its deadline, with `Contended` while the log has never opened and with `ObjectPressure` otherwise.
//! - Run waiters: `report.run_waiters` counts the PUTs whose claim or builder waits for a free run. `start_run_wait` admits a waiter only while the count is below `config.run_waiters`, and otherwise ends the PUT in the same turn. A waiter's retry that clears the wait and `end` on an admitted waiter each lower the count once.
//! - Repeated PREPARE: a PREPARE that arrives again for a live PUT offers its answer in its turn. In `Filling::Ready` it offers PUT READY while the receipt base is zero and an owed PUT ACK above it. A PUT whose window `prepare` or the end of its hold shut draws both above a base of zero, until a fragment past the window shows that its client read PUT READY. A PUT that `Ahead::taken` names draws PUT READY and, above a base of zero or while its lane holds a fragment of a longer body, a PUT ACK behind it, also for a BEGIN that arrives again. In `Stage::Claiming`, `Stage::Placing` and `Filling::Priming` it is PUT AUTHORITY with the PUT's serial, which changes nothing of the PUT. The client restarts its resend count on each of the three, so that count runs out only against an owner whose answers stop arriving.

use subtle::ConstantTimeEq;

use crate::index::{Key, ShardIndex};
use crate::storage::CacheVersion;
use crate::storage::page_coverage::Fencing;
use crate::storage::record_header_bytes;
use crate::storage::{
    BeginError, ClientWrites, Company, Decision, Disk, EngineBudget, EngineBudgetExceeded,
    FillAttempt, FillFailure, FillPublishError, FillReserveError, IO_UNIT, Ineligible, Kept,
    NicHold, Part, PlacingFill, Platform, PutClass, ReceiveError, SMALL_EXTENT, SuffixShort,
    Volume, WorkBudget, WorkKind, WritableFill, expired,
};

use super::data_hash::DataHash;
use super::datagram::{HEADER_LEN, HEADER_TAG_LEN, MAX_DATAGRAM, PeerId, Received};
use super::fetch::FetchConfig;
use super::frame::{
    DATA_DIGEST_LEN, Header, Kind, MAX_WINDOW, PUT_AHEAD, Status, put_body_at, put_placed,
    raw_body_crc, raw_count_and_flags, raw_index,
};
use super::geometry::{CUT_SHIFT, FLOWS, FRAGMENT_LEN, FragmentGeometry};
use super::namespace::{Cached, Operation, Refusal, Route};
use super::owner::SHORT_FRAGMENTS;
use super::packet::{PacketLease, PacketPool};
use super::permit::PutPermits;
use super::requests::{RequestId, RequestTable};
use super::serve::{Manifest, PutReply, ServeCore};
use super::served::{Outcome, Request, Requests};
use super::session::{Admitted, Opened};

const NANOS: u64 = 1_000_000_000;

/// A fill that takes device references fits in one extent. `LENT` allows one extra fragment because the first can be short.
const LENT: u32 = (crate::storage::EXTENT_PAYLOAD / FRAGMENT_LEN as u64) as u32 + 1;

const RUN: usize = 32;

const LENT_CUT: u16 = {
    let fixed = record_header_bytes(0, FRAGMENT_LEN as u64);
    let each = record_header_bytes(1, FRAGMENT_LEN as u64) - fixed;
    (each << CUT_SHIFT | fixed) as u16
};

const ANSWER_HOLD_US: u64 = FetchConfig::DEFAULT_RETRY_US / 2;

/// The most uploads that one turn's progress pass grants. The records of 32 bodies of 4,096 bytes fill a joined write command of 262,144 bytes: fewer grants a turn send a wave's fragments in part-filled commands, and more make the turn longer.
const GRANTS: u32 = 32;

/// The PUT reserves up to `ANSWER_WAY_US` of its deadline budget to send an error if the journal-room wait times out.
const ANSWER_WAY_US: u64 = FetchConfig::DEFAULT_RETRY_US;

/// The body of a PUT DATA datagram the turn authenticated: its bytes behind the header, the header tag and the pad.
fn body_of(datagram: &[u8]) -> &[u8] {
    &datagram[put_body_at(datagram)..]
}

pub const SMALL_FRAGMENTS: u32 = SMALL_EXTENT / FRAGMENT_LEN;

/// The owner returns [`OwnerError::GetReserve`](super::owner::OwnerError::GetReserve) when `puts` exceeds `request_slots - get_reserve` or `peer_puts` exceeds `peer_requests - peer_get_reserve`, so the PUT caps keep both GET reserves free of PUT records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PutConfig {
    /// Active and draining PUTs count toward `puts` until their request-table records are released. Live PUTs across all peers obey the limits documented by [`OwnerError::Puts`](super::owner::OwnerError::Puts) and [`OwnerError::FillCapacity`](super::owner::OwnerError::FillCapacity). The fill-capacity check is pooled across shards, while each BEGIN takes its fill record from its key's shard, so a BEGIN within `puts` can still refuse `FillSlotsFull`; [`IndexConfig::fills`](crate::index::IndexConfig::fills) states the per-shard sizing rule. With watermarks and `puts > 0`, start also requires `low_units` at least [`structural_floor`](crate::storage::ValidatedConfig::structural_floor)`(puts)`.
    pub puts: u32,
    /// Active and draining PUTs of one peer count toward `peer_puts` until their records are released; `fits` requires peers times this at most `puts`.
    pub peer_puts: u32,
    /// The concurrent limits are `small_puts` for [`PutClass::Small`] and `puts - small_puts` for [`PutClass::Large`]. When `small_puts` is zero, PREPARE counts every PUT as large. Beside a receive-small pool, start asks for one receive-write buffer more than the fill records less `small_puts`; with no such pool, for one more than all the fill records. The PUT caps bound no local fill, so that one buffer is spare only while the caller of [`Owner::receive_fill`](super::owner::Owner::receive_fill) keeps the bound stated there.
    pub small_puts: u32,
    /// One peer's concurrent limits are `peer_small_puts` for [`PutClass::Small`] and `peer_puts - peer_small_puts` for [`PutClass::Large`].
    pub peer_small_puts: u32,
    /// `run_waiters` caps concurrent PUTs waiting for a free run, across every peer. Startup returns [`OwnerError::RunWaiters`](super::owner::OwnerError::RunWaiters) when `puts` is positive and `run_waiters` lies outside `1..=puts`. [`PutReport::run_wait_refused`] counts PUTs refused at the cap. Each waiter retains a request slot and the fill record its BEGIN drew from its key's shard, so BEGINs routed to a shard whose records waiters hold refuse `FillSlotsFull`; the deployer sizes `run_waiters` with [`IndexConfig::fills`](crate::index::IndexConfig::fills) in view. Startup checks `run_waiters` against `puts` alone. Waiters can hold `min(run_waiters, fills)` records of one shard, leaving that shard `fills.saturating_sub(run_waiters)` records for other attempts; at `run_waiters >= fills` they can hold every record of one shard.
    pub run_waiters: u32,
    /// A PUT's free-run wait expires at the earlier of `put.deadline_us` and `run_wait_us` microseconds after the wait begins. Its journal-room wait expires at the earlier of `put.deadline_us.saturating_sub(ANSWER_WAY_US)` and `run_wait_us` microseconds after the client's last PREPARE.
    pub run_wait_us: u64,
    /// After both PUT caps pass, the owner refuses BEGIN with `RequestPressure` if both the total active or draining GET count and `2 * peers * k` are at least `get_backlog`. Here, `peers` counts all peers in the table, and `k` counts active or draining GETs for the requesting peer. [`PutReport::refused_get_backlog`] counts these refusals, which precede request-slot, lane, and fill-record allocation. Otherwise, BEGIN proceeds to request-table admission. Set `get_backlog` above the estimated mean backlog at normal load: admitted GET rate times mean time per admitted GET spent active or draining. A value above the live GETs the owner admits at once, the lesser of the request-slot count and the read-backed count, disables backlog refusals. Startup returns [`OwnerError::Puts`](super::owner::OwnerError::Puts) when `puts > 0` and `get_backlog == 0`.
    pub get_backlog: u32,
    pub commands: usize,
    pub command_bytes: usize,
    pub window: u32,
    /// The payload bytes that one turn's fills copy and its resend comparisons read. The first fragment of a lent upload counts whole. Outside the count stand, for each lent upload, its last fragment where the fill copies that one, at most `FRAGMENT_LEN` bytes ([`WritableFill::lend`]), and the fragments of a write list that the device refuses.
    pub copy_bytes: usize,
    pub publish_tries: usize,
    pub publish_work: usize,
    pub ahead: u32,
    /// The session READY carries `ahead_large` in the high byte of `put_ahead`.
    pub ahead_large: u32,
}

impl PutConfig {
    /// Whether a volume's write share of `write_cap` commands covers `peers` peers: with PUTs on, a write command
    /// for each. The owner's start asks it of the attached volume's share, and code that sizes a command table
    /// ahead of an attach asks it of the share that table leaves.
    pub(crate) fn write_share_covers(&self, write_cap: u64, peers: u16) -> bool {
        self.puts == 0 || write_cap >= u64::from(peers)
    }

    pub(crate) fn lent_buffers(puts: u32, window: u32) -> u64 {
        u64::from(puts) * u64::from(window.max(LENT))
    }

    /// The session READY's `put_ahead` word carries `ahead` in its low byte and `ahead_large` in its high byte.
    pub(super) fn stated_ahead(&self, slots: u32) -> u16 {
        let share = self.ahead.saturating_sub(1);
        let single = self.ahead.min(1) + share.min(slots);
        (single.min(0xFF) | self.ahead_large << 8) as u16
    }

    pub(crate) fn lent_packets(&self) -> u64 {
        let small = u64::from(self.small_puts) * u64::from(SMALL_FRAGMENTS.min(self.window));
        Self::lent_buffers(self.puts.saturating_sub(self.small_puts), self.window)
            .saturating_add(small)
    }

    /// Lending requires `FRAGMENT_LEN` chunks and a data-packet budget per PUT large enough to cover both `window` and `LENT`.
    pub(crate) fn lends(&self, data_cap: u32, chunk_len: u32) -> bool {
        chunk_len == FRAGMENT_LEN && self.lent_packets() <= u64::from(data_cap)
    }

    /// Returns the first class whose pool is short as `(class, buffers, needed)`, with [`PutClass::Large`] first. `records` counts fill records. `write` and `small` count buffers in the receive-write and receive-small pools, respectively. When `small` is `None`, every fill record counts toward the receive-write pool.
    pub(crate) fn short_class(
        &self,
        records: usize,
        (write, small): (u32, Option<u32>),
    ) -> Option<(PutClass, u32, u32)> {
        let small_puts = self.small_puts;
        let apart = small.map_or(0, |_| small_puts);
        let large = u32::try_from(records)
            .unwrap_or(u32::MAX)
            .saturating_sub(apart);
        let classes = [
            (PutClass::Large, write, large.saturating_add(1)),
            (PutClass::Small, small.unwrap_or(small_puts), small_puts),
        ];
        classes.into_iter().find(|(_, held, needed)| held < needed)
    }

    pub(super) fn fits(
        &self,
        (peers, slots): (u16, u32),
        (data_cap, write_cap, segment_len, joins): (u32, u64, usize, bool),
    ) -> bool {
        u64::from(peers) * u64::from(self.peer_puts) <= u64::from(self.puts)
            && self.puts <= slots
            && self.small_puts <= self.puts
            && self.peer_small_puts <= self.peer_puts
            && u64::from(peers) * u64::from(self.peer_small_puts) <= u64::from(self.small_puts)
            && u64::from(peers) * u64::from(self.peer_puts - self.peer_small_puts)
                <= u64::from(self.puts - self.small_puts)
            && u64::from(self.puts - self.small_puts) * u64::from(self.window)
                + u64::from(self.small_puts) * u64::from(SMALL_FRAGMENTS.min(self.window))
                <= u64::from(data_cap)
            && self.publish_tries > 0
            && self.publish_work > 0
            && self.ahead <= self.peer_puts.saturating_add(1)
            && self.ahead_large <= self.ahead.min(1) * self.window.min(u32::from(u8::MAX))
            && (self.commands > 0 || !joins)
            && (self.puts == 0
                || slots <= ClientWrites::TAGS_MOST
                    && self.commands > 0
                    && self.get_backlog > 0
                    && self.write_share_covers(write_cap, peers)
                    && self.command_bytes >= segment_len
                    && self.copy_bytes >= 2 * MAX_DATAGRAM
                    && (1..=MAX_WINDOW).contains(&self.window))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    metadata_len: u32,
    body_len: u32,
    ttl_ms: u32,
}

impl Shape {
    fn of(header: &Header) -> Self {
        Self {
            metadata_len: header.metadata_len,
            body_len: header.body_len,
            ttl_ms: header.remaining_ms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    key: [u8; 32],
    serial: u64,
    shape: Option<Shape>,
    /// The cache version PUT BEGIN names.
    version: CacheVersion,
}

impl Fingerprint {
    fn matches(&self, header: &Header) -> bool {
        let serial = header.allocation == self.serial;
        header.key == self.key
            && match header.kind {
                Kind::PutPrepare => {
                    let named = serial || header.flags & PUT_AHEAD != 0;
                    named && self.shape.is_none_or(|shape| shape == Shape::of(header))
                }
                Kind::PutCancel => header.allocation == 0 || serial,
                Kind::PutBegin => begin_version(header) == self.version,
                _ => true,
            }
    }

    fn manifest(&self) -> Manifest {
        let (metadata_len, body_len) = self
            .shape
            .map_or((0, 0), |shape| (shape.metadata_len, shape.body_len));
        Manifest {
            allocation: self.serial,
            metadata_len,
            body_len,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Terminal {
    Published(Manifest),
    Failed(Status),
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct PutRow {
    fingerprint: Fingerprint,
    terminal: Terminal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    Unasked,
    Missed,
    Open { until_us: u64, answer_us: u64 },
    Held { answer_us: u64 },
    Due,
    Told,
    Shut,
}

impl Ahead {
    fn taken(self) -> bool {
        matches!(self, Self::Held { .. } | Self::Due | Self::Told)
    }
}

/// How far an upload that holds its fill has come. It changes beside the fill, which stays where the claim put it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filling {
    /// The fill waits for its first receive, which takes a buffer and a write set.
    Priming,
    /// The fill takes its fragments. That of an upload of one fragment sent ahead of READY makes the first receive.
    Ready,
}

enum Stage<'s, 'a, P: Platform> {
    /// Holds the attempt until the PREPARE takes it out for its claim, by itself and at its own size.
    Authority(Option<FillAttempt<'s, P>>),
    /// The owner defers the offer when PREPARE encounters the class's global or per-peer limit. Each resent PREPARE retries admission.
    Standing(FillAttempt<'s, P>),
    /// `Claiming` retains the attempt for retry and its last refusal for status reporting. A `PayloadFull` refusal marks the waiter with `admitted.units()`.
    Claiming(
        FillAttempt<'s, P>,
        crate::storage::Admitted,
        FillReserveError,
    ),
    /// An object of several extents whose placement continues on progress turns, each funded with the reservation work.
    Placing(PlacingFill<'s, P>),
    Filling(Filling, WritableFill<'s, 'a, P>),
    /// An ended upload whose writes are still outstanding, with the failure
    /// its fill records for followers when the drain ends it.
    Draining(WritableFill<'s, 'a, P>, Option<FillFailure>),
}

impl<P: Platform> Stage<'_, '_, P> {
    /// A waiting claim or placement needs a free run of the returned size, in units.
    fn run_wait(&self) -> Option<u64> {
        match self {
            Self::Claiming(_, admitted, _) => Some(admitted.units()),
            Self::Placing(placing) if placing.waiting() => Some(placing.wait_units()),
            _ => None,
        }
    }

    fn holds_grant(&self) -> bool {
        matches!(self, Self::Placing(_) | Self::Filling(..))
    }
}

/// A record's stage lent to a write receive or to its publication. `Lent` drops the stage and its fill on unwinding; [`PutCore::receive`], and a publication that keeps its fill, forget the guard to preserve the stage.
struct Lent<'p, 's, 'a, P: Platform>(&'p mut Option<Stage<'s, 'a, P>>);

impl<P: Platform> Drop for Lent<'_, '_, '_, P> {
    fn drop(&mut self) {
        *self.0 = None;
    }
}

pub struct Put<'s, 'a, P: Platform> {
    peer: PeerId,
    epoch: u64,
    request: u64,
    fingerprint: Fingerprint,
    deadline_us: u64,
    begun_us: u64,
    ready_us: u64,
    /// The core's turn number at the PREPARE. A PUT whose PREPARE placement starts a run wait retries the placement
    /// from the next turn on.
    prepared_turn: u64,
    /// When the PUT last began to wait for a free run; zero before.
    wait_began_us: u64,
    expires_s: u32,
    lane: u16,
    base: u32,
    consumed: u32,
    counted: u32,
    held: u32,
    offset: u32,
    granted: u32,
    window: u32,
    /// PUT READY reports `first` as the first fragment's length.
    first: u16,
    lent: bool,
    ahead_most: u8,
    /// The upload's fragments by its lengths and `first`; [`cut`](Self::cut) writes both. Zero until the PREPARE.
    count: u32,
    commands: u32,
    /// The commands the fill had in flight at the latest read a progress visit made of it on entry, when that read found every fragment consumed and every unit submitted; zero otherwise. While it is nonzero and `commands` equals it, no command of the fill ended since that read, so the write set's counts are as that read found them, and the fill fails only when its token stops admitting fills.
    quiet: u32,
    /// Whether the fill holds a segment whose submit a receive that returned `Ok` found refused, for the turn's
    /// budget or by the volume, and every receive since was refused before it took a byte, so the segment still
    /// waits staged for the next receive. A receive that returns `Ok` with no refused submit submitted it and
    /// clears this.
    staged: bool,
    recording: bool,
    told: bool,
    ack_refused: bool,
    /// Stores the `SuffixShort` reported at PREPARE or at the latest claim check. `None` means the check admitted the PUT, including when the capture mutex was busy.
    journal: Option<SuffixShort>,
    class: Option<PutClass>,
    ahead: Ahead,
    grants: bool,
    stage: Option<Stage<'s, 'a, P>>,
}

impl<P: Platform> Put<'_, '_, P> {
    /// Whether an INVALIDATE revoked the attempt of a waiting claim, which is of one extent: a placement of several is refused at its shard hold.
    fn claim_revoked(&self) -> bool {
        matches!(&self.stage, Some(Stage::Claiming(attempt, ..)) if attempt.revoked())
    }
    fn record_revoked(&self) -> bool {
        self.recording
            && matches!(&self.stage, Some(Stage::Filling(Filling::Ready, fill)) if fill.revoked())
    }
    fn draining(&self) -> bool {
        matches!(self.stage, Some(Stage::Draining(..)))
    }

    fn journal_until(&self, run_wait_us: u64) -> u64 {
        let asked_until = self.wait_began_us.saturating_add(run_wait_us);
        asked_until.min(self.deadline_us.saturating_sub(ANSWER_WAY_US))
    }

    pub(super) fn peer(&self) -> PeerId {
        self.peer
    }

    /// Whether the fragment that claimed `place` settles under `header`, whose session this end admitted. With `further` set, a header that agrees with this one in every field of the upload settled in the same call, and what is the fragment's own is left to ask: its index, below the grant and, for a fragment sent ahead of READY, below the count that the owner takes so.
    #[inline(always)]
    pub(super) fn settles(&self, place: Place, header: &Header, further: bool) -> bool {
        header.index == place.index
            && match further {
                true => header.index < self.granted && self.names(header),
                false => header.request == self.request && self.takes(header.epoch, header),
            }
    }

    #[inline(always)]
    fn takes(&self, epoch: u64, header: &Header) -> bool {
        let manifest = self.fingerprint.manifest();
        self.epoch == epoch
            && header.key == self.fingerprint.key
            && self.names(header)
            && matches!(self.stage, Some(Stage::Filling(Filling::Ready, _)))
            && header.total == manifest.total()
            && header.metadata_len == manifest.metadata_len
            && header.body_len == manifest.body_len
            && header.index < self.granted
            && header.count == self.count()
            && self.cuts(header)
    }

    #[inline(always)]
    fn names(&self, header: &Header) -> bool {
        if header.flags & PUT_AHEAD == 0 {
            return header.allocation == self.fingerprint.serial;
        }
        (matches!(self.ahead, Ahead::Open { .. }) || self.ahead.taken())
            && header.index < u32::from(self.ahead_most)
    }

    fn asked_again(&mut self) -> bool {
        let taken = self.ahead.taken();
        if taken {
            self.ahead = Ahead::Due;
        }
        taken
    }

    fn tell(&mut self, serve: &mut ServeCore) -> bool {
        match self.ahead {
            Ahead::Held { .. } => return false,
            Ahead::Due => {
                self.ahead = Ahead::Told;
                self.reply(serve, None, Kind::PutReady, None, 0);
            }
            Ahead::Told => {}
            _ => return true,
        }
        self.base != 0 || (self.held != 0 && self.count() > 1)
    }

    /// Before reading PUT READY, the client sends only fragments with indices below `ahead_most`.
    #[cold]
    fn may_lack_ready(&self, lane: &Lane<'_>) -> bool {
        let most = u32::from(self.ahead_most);
        let past = |held: &PacketLease<'_>| raw_index(held.bytes()) >= most;
        self.ahead == Ahead::Shut
            && self.base.max(self.consumed) <= most
            && !lane.ring.iter().flatten().any(past)
    }

    fn withdraw_authority(&self, serve: &mut ServeCore) {
        if self.ahead != Ahead::Unasked {
            let key = &self.fingerprint.key;
            serve.clear_authority(self.peer, self.epoch, self.request, key);
        }
    }

    #[inline(always)]
    fn holds(&self, epoch: u64, header: &Header) -> bool {
        let waits = matches!(
            self.stage,
            Some(Stage::Claiming(..) | Stage::Placing(_) | Stage::Filling(Filling::Priming, _))
        );
        let manifest = self.fingerprint.manifest();
        matches!(self.ahead, Ahead::Open { .. })
            && waits
            && self.epoch == epoch
            && header.key == self.fingerprint.key
            && self.names(header)
            && header.total == manifest.total()
            && header.metadata_len == manifest.metadata_len
            && header.body_len == manifest.body_len
            && header.index < u32::from(self.ahead_most)
            && header.count == self.count()
            && self.cuts(header)
    }

    fn first(&self) -> u32 {
        u32::from(self.first)
    }

    /// Cuts the upload into fragments, the first of `first` bytes.
    fn cut(&mut self, first: u32) {
        let total = self.fingerprint.manifest().total();
        self.first = first as u16;
        self.count = FragmentGeometry::cut_fragments(first, total) as u32;
    }

    fn count(&self) -> u32 {
        self.count
    }

    #[inline(always)]
    fn cuts(&self, header: &Header) -> bool {
        put_placed(header.offset).is_some_and(|(first, _)| first == self.first())
    }

    fn lends(&self) -> bool {
        self.lent
    }

    fn writes_behind_checks(&self, ahead: bool) -> bool {
        let decided = match &self.stage {
            Some(Stage::Filling(_, fill)) => fill.decided_ahead(),
            _ => None,
        };
        !(self.lent && decided.unwrap_or(ahead))
    }

    fn checked(&self) -> bool {
        !self.lends() || self.counted == self.consumed
    }

    /// Queues the reply of `kind`; `table` names this record when the reply is the PUT ERROR that ends it, so the sent reply frees the record's wire binding.
    #[inline(always)]
    fn reply(
        &self,
        serve: &mut ServeCore,
        table: Option<RequestId>,
        kind: Kind,
        status: Option<Status>,
        mask: u64,
    ) {
        let (manifest, grant, index) = match kind {
            Kind::PutReady => {
                let grant = self.count().min(self.window);
                (self.fingerprint.manifest(), grant, 0)
            }
            Kind::PutAck => (self.fingerprint.manifest(), self.granted, self.base),
            Kind::PutResult => (self.fingerprint.manifest(), 0, 0),
            _ => (
                Manifest {
                    allocation: self.fingerprint.serial,
                    metadata_len: 0,
                    body_len: 0,
                },
                0,
                0,
            ),
        };
        let (count, offset) = match kind {
            Kind::PutReady => (self.count(), u64::from(FRAGMENT_LEN - self.first())),
            Kind::PutAck => (self.count(), mask),
            _ => (manifest.count(), mask),
        };
        let flags = match kind {
            Kind::PutReady if self.ahead.taken() => PUT_AHEAD,
            _ => 0,
        };
        let put = PutReply {
            kind,
            manifest,
            count,
            grant,
            status: status.map_or(0, |status| status as u16),
            index,
            offset,
            flags,
        };
        // The fill's own PUT RESULT is its first; a replay of the retained terminal queues through `replay`.
        if kind == Kind::PutResult {
            let key = self.fingerprint.key;
            serve.queue_put_result(self.peer, self.epoch, self.request, key, put);
            return;
        }
        serve.queue_put(
            table,
            self.peer,
            self.epoch,
            self.request,
            self.fingerprint.key,
            put,
        );
    }

    fn ending(&self, status: Status) -> Status {
        if self.stage.is_some() {
            status
        } else {
            Status::UnknownOutcome
        }
    }
}

fn refuse(serve: &mut ServeCore, session: Admitted, header: &Header, status: Status) {
    answer(serve, None, session, header, status);
}

/// Queues a PUT ERROR of `status` answering `header`; `table` names the ended record the wire identity still binds, whose binding the sent reply frees.
fn answer(
    serve: &mut ServeCore,
    table: Option<RequestId>,
    session: Admitted,
    header: &Header,
    status: Status,
) {
    let put = PutReply {
        kind: Kind::PutError,
        manifest: Manifest {
            allocation: 0,
            metadata_len: 0,
            body_len: 0,
        },
        count: 0,
        grant: 0,
        status: status as u16,
        index: 0,
        offset: 0,
        flags: 0,
    };
    serve.queue_put(
        table,
        session.peer,
        session.epoch,
        header.request,
        header.key,
        put,
    );
}

/// Queues the retained terminal `row` answering `header`; `table` names the ended record the wire identity still binds, whose binding a sent PUT ERROR frees.
fn replay(
    serve: &mut ServeCore,
    table: Option<RequestId>,
    session: Admitted,
    header: &Header,
    row: &PutRow,
) {
    let (kind, manifest, status) = match row.terminal {
        Terminal::Published(manifest) => (Kind::PutResult, manifest, 0),
        Terminal::Failed(status) => (
            Kind::PutError,
            Manifest {
                allocation: row.fingerprint.serial,
                metadata_len: 0,
                body_len: 0,
            },
            status as u16,
        ),
    };
    let put = PutReply {
        kind,
        manifest,
        count: manifest.count(),
        grant: 0,
        status,
        index: 0,
        offset: 0,
        flags: 0,
    };
    serve.queue_put(
        table.filter(|_| kind == Kind::PutError),
        session.peer,
        session.epoch,
        header.request,
        header.key,
        put,
    );
}

struct Lane<'m> {
    /// A retained packet with a fragment index below `consumed` has already been copied; one at or above `consumed` awaits copying.
    ring: Box<[Option<PacketLease<'m>>]>,
    /// After [`let_go`](Self::let_go) releases fragment `index`, `digests[index]` holds the fragment's payload digest under the supplied `ResendKey`.
    digests: Box<[[u8; DATA_DIGEST_LEN]]>,
    /// `kept[index]` holds the packet of fragment `index` once the fill took it as a device reference. The lease lasts until the PUT's record is released.
    kept: Box<[Option<PacketLease<'m>>]>,
    /// `owed` holds one bit per ring slot. [`PutCore::claim_place`] sets the bit and [`PutCore::settle_place`] clears it.
    owed: Box<[u64]>,
}

/// `Place` identifies the PUT and fragment index reserved after header-tag verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Place {
    table: RequestId,
    index: u32,
    copied: bool,
}

impl Place {
    pub(super) fn table(self) -> RequestId {
        self.table
    }

    pub(super) fn copied(self) -> bool {
        self.copied
    }
}

pub(super) enum Claim {
    /// The lane holds the frame's packet in its fragment's place, with the body's check owed.
    Claimed(Place),
    /// [`PutCore::claim_place`] leaves the packet with its caller and preserves the lane's state.
    Resent,
    /// [`PutCore::claim_place`] leaves the packet with its caller and preserves the lane's state.
    Dropped,
    Held,
}

impl<'m> Lane<'m> {
    #[inline]
    fn consumed(&self, at: usize, index: u32) -> Option<&PacketLease<'m>> {
        let kept = self.kept.get(index as usize).and_then(Option::as_ref);
        kept.or_else(|| {
            self.ring[at]
                .as_ref()
                .filter(|copied| raw_index(copied.bytes()) == index)
        })
    }

    #[inline]
    fn waiting(&self, at: usize, consumed: u32) -> Option<&PacketLease<'m>> {
        self.ring[at]
            .as_ref()
            .filter(|held| raw_index(held.bytes()) >= consumed)
    }

    #[inline]
    fn owes(&self, at: usize) -> bool {
        (self.owed[at / 64] >> (at % 64)) & 1 == 1
    }

    #[inline]
    fn checked(&self, at: usize, consumed: u32) -> Option<&PacketLease<'m>> {
        self.waiting(at, consumed).filter(|_| !self.owes(at))
    }

    #[inline(always)]
    fn keep(&mut self, at: usize, received: &mut Option<(PacketLease<'m>, Received)>) {
        self.ring[at] = received.take().map(|(lease, _)| lease);
        self.owed[at / 64] |= 1 << (at % 64);
    }

    fn let_go(&mut self, at: usize, consumed: u32, key: &ResendKey) -> bool {
        let Some(copied) = self.ring[at].take_if(|held| raw_index(held.bytes()) < consumed) else {
            return false;
        };
        let index = raw_index(copied.bytes()) as usize;
        self.digests[index] = key.digest(body_of(copied.bytes()));
        true
    }
}

enum Piece<'b, 'm, 'a> {
    Copied(&'b [u8], Option<Part>),
    Lent(NicHold<'a>, u32),
    Offered(Offer<'b, 'm, 'a>, &'b mut usize),
}

struct Offer<'b, 'm, 'a> {
    receive: &'b PacketPool<'a>,
    ring: &'b mut [Option<PacketLease<'m>>],
    at: usize,
    left: u32,
}

impl<'a> Iterator for Offer<'_, '_, 'a> {
    type Item = (NicHold<'a>, u32);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let window = self.ring.len();
        let packet = self.ring[self.at].as_mut().filter(|_| self.left > 0)?;
        let checksum = raw_body_crc(packet.bytes());
        self.at = if self.at + 1 == window {
            0
        } else {
            self.at + 1
        };
        self.left -= 1;
        let body = HEADER_LEN + HEADER_TAG_LEN..packet.len();
        // SAFETY: `body` and `checksum` are values, and no reference into the packet's bytes is live.
        let hold = unsafe { self.receive.hold_edged(packet, body, 0) }.ok()?;
        Some((hold, checksum))
    }
}

impl Piece<'_, '_, '_> {
    fn len(&self) -> usize {
        match self {
            Self::Copied(bytes, _) => bytes.len(),
            Self::Lent(hold, _) => hold.bytes().len(),
            Self::Offered(..) => 0,
        }
    }
}

/// `ResendKey` holds the owner's 16-byte resend key and the POLYVAL state initialized from that key.
pub(super) struct ResendKey {
    bytes: [u8; DATA_DIGEST_LEN],
    hash: DataHash,
}

impl ResendKey {
    fn new(bytes: [u8; DATA_DIGEST_LEN]) -> Self {
        Self {
            bytes,
            hash: DataHash::new(bytes),
        }
    }

    /// The POLYVAL of `body`, zero-padded to whole 16-byte blocks, under this key.
    fn digest(&self, body: &[u8]) -> [u8; DATA_DIGEST_LEN] {
        #[cfg(test)]
        RESEND_DIGESTS.with(|count| count.set(count.get() + 1));
        self.hash.digest([body, &[]])
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static RESEND_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static RESEND_DIGESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The pieces that each offer to a fill took, in call order, from a case's `Some` on; `None` records nothing.
    pub(super) static OFFERED_PIECES: std::cell::RefCell<Option<Vec<usize>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static OFFERS: std::cell::RefCell<Option<Offers>> = const { std::cell::RefCell::new(None) };
}

/// Each `offered` entry pairs an upload's peer with the number of places [`PutCore::claim_place`] had claimed since recording began when the upload's fragments were offered to its fill.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct Offers {
    claimed: u64,
    pub(crate) offered: Vec<(u16, u64)>,
}

fn ended<'s, 'a, P: Platform, D: Disk>(
    put: &Put<'s, 'a, P>,
    volume: &Volume<'s, 'a, P, D>,
) -> bool {
    let Some(Stage::Filling(Filling::Ready, fill)) = &put.stage else {
        return false;
    };
    put.consumed == put.count() && put.checked() && fill.is_ready(volume)
}

fn count_lent<P: Platform>(put: &mut Put<'_, '_, P>, lane: &Lane<'_>) -> bool {
    let total = put.fingerprint.manifest().total();
    let Some(Stage::Filling(Filling::Ready, fill)) = &mut put.stage else {
        return true;
    };
    while put.counted < put.consumed.min(put.base) {
        let Some(kept) = lane.kept.get(put.counted as usize).and_then(Option::as_ref) else {
            return false;
        };
        let place = FragmentGeometry::cut_fragment(u32::from(put.first), put.counted, total).start;
        if !fill.verified(place, raw_body_crc(kept.bytes())) {
            return false;
        }
        put.counted += 1;
    }
    true
}

fn debit_comparison(
    copy: &mut WorkBudget,
    spent: &mut (u64, usize),
    (turn, share): (u64, usize),
    header: &Header,
) -> bool {
    if spent.0 != turn {
        *spent = (turn, 0);
    }
    let len = header.datagram_len as usize;
    if len > share - spent.1 || copy.debit_command(WorkKind::Comparison, 0, len).is_err() {
        return false;
    }
    spent.1 += len;
    true
}

/// PutReport accumulates refusals and failures by stage over the PUT core's lifetime; `run_waiters` counts admitted PUTs waiting for a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PutReport {
    /// BEGINs that acquired fill authority.
    pub begun: u64,
    /// BEGINs refused because the live PUTs, the peer's share or the lanes were spent or the live GETs reached the backlog; each such refusal also counts once in `refused_global_cap`, `refused_peer_share`, `refused_get_backlog` or `refused_lane_guard`.
    pub refused_live: u64,
    /// BEGINs refused because live PUTs reached `puts`, a check that precedes the peer's, so a BEGIN with both caps spent counts here.
    pub refused_global_cap: u64,
    /// BEGINs refused because the peer's live PUTs reached `peer_puts`; the counter includes BEGINs with `peer_puts == 0` that pass the global cap check.
    pub refused_peer_share: u64,
    /// Counts BEGINs rejected by the GET backlog check. The check precedes the lane check. Rejection requires at least [`PutConfig::get_backlog`] live GETs in the request table and `2 * peers` times the requesting peer's live GETs reaching `get_backlog`.
    pub refused_get_backlog: u64,
    /// BEGINs refused because no lane was free while both caps had room and the GET backlog check passed.
    pub refused_lane_guard: u64,
    /// BEGINs that the request namespace refuses with a [`NamespaceRefusal`](super::NamespaceRefusal).
    pub refused_namespace: u64,
    /// BEGINs refused because the storage's fill records were spent.
    pub refused_fill_slots: u64,
    /// `refused_class` counts PREPAREs that return `RequestPressure` when the PUT's class reaches its global or per-peer limit.
    pub refused_class: u64,
    /// `class_waits` counts PREPAREs the owner defers when a PUT's class reaches its global or per-peer limit.
    pub class_waits: u64,
    /// `class_waiters` counts PUTs waiting for class capacity. Each occupies one of its peer's PUT places.
    pub class_waiters: u32,
    /// `refused_journal` counts PUTs for which the journal refused room for one widest-body record per grant-holding PUT plus one for the requesting PUT. A multi-extent PUT reports the refusal at PREPARE; a single-extent waiter reports the refusal from its latest claim check.
    pub refused_journal: u64,
    /// PREPAREs of one extent that found the journal short of that room and began to wait for it as run waiters.
    pub journal_waits: u64,
    pub room_waiters: u32,
    pub room_waits: u64,
    pub record_waits: u64,
    pub record_waiters: u32,
    /// `record_refused` counts waits for the journal behind a written body that ended at their bound with no room; each also increments `failed_publish`.
    pub record_refused: u64,
    pub run_wait_refused: u64,
    pub run_waiters: u32,
    /// BEGINs refused because another attempt holds the key.
    pub refused_in_progress: u64,
    /// BEGINs refused for any other reason.
    pub refused_other: u64,
    pub reserve_refused: u64,
    /// Reservations refused with [`FillReserveError::ObjectSlotsFull`] because no object slot was free; a BEGIN short of a fill record counts in `refused_fill_slots` instead.
    pub reserve_refused_slots: u64,
    /// Reservations refused with [`FillReserveError::PayloadFull`] count here when the layout's unit or extent requirements exceed every free run's capacity, or the sequence arena exhausts its blocks. Refusals at the run-waiter cap count in [`run_wait_refused`](Self::run_wait_refused). At the deadline, a waiter in `Stage::Claiming` whose latest journal check was refused counts in [`refused_journal`](Self::refused_journal), and every other waiter in that stage counts against the counter for its stored refusal; any other stage with a run wait counts here.
    pub reserve_refused_payload: u64,
    /// Reservations refused with [`FillReserveError::CleanReserve`] because the charge plus the clean reserve and the escrow of promised units exceeded the free units.
    pub reserve_refused_clean_reserve: u64,
    /// Reservations refused with [`FillReserveError::RetiredPressure`] because the retired charge had reached the retired allowance.
    pub reserve_refused_retired: u64,
    pub reserve_refused_writes_failed: u64,
    /// Reservations refused with [`FillReserveError::Bootstrapping`], among whose causes are a readiness below `Live` and a warm load's hold on fills, which ends when the tenure's suffix log opens or, where the load lost a checkpoint unit, at the first settled Publish.
    pub reserve_refused_bootstrapping: u64,
    /// Reservations refused with [`FillReserveError::HistoryUnready`], ahead of any payload write, at the shard hold of a placement of several extents alone: the tenure's suffix log was required and unopened, or the widest record for the fill's count of extents would have ended at or past a reserved or certified end below the capacity, which a store step raises while the tenure's open reads opened. A PREPARE counts none here: it reads each of those states as the journal's room. They end `Contended` and count in no part of ordinary contention. A volume that is closed, withdrawn or below `Live` is not asked for the log: its refusal counts under its own cause.
    pub reserve_refused_history_unready: u64,
    /// Reservations refused with [`FillReserveError::HistoryFull`], ahead of any payload write: the widest record for the fill's count of extents would have ended at or past the bound of the tenure's suffix log, at a PREPARE or at the shard hold of several extents, or, at such a shard hold alone, at or past the capacity the log holds. They end `ObjectPressure` and count apart from a full index, which has no part.
    pub reserve_refused_history_full: u64,
    pub published: u64,
    /// Receives the volume refused with a terminal error, on any stage's path; each such PUT also ends through `fail` and counts once more below.
    pub failed_receive: u64,
    pub failed_publish: u64,
    /// `publish_retried` counts publications that returned their fill in [`Kept::Fill`].
    pub publish_retried: u64,
    /// `publish_followed` counts publications that left [`Kept::Followed`]; each also increments `failed_publish`.
    pub publish_followed: u64,
    /// PUTs that ended with a failure status, by status: `TimedOut` or `UnknownOutcome`, `Cancelled`, and every other status.
    pub failed_timed_out: u64,
    pub cancelled: u64,
    pub failed_other: u64,
    /// Write commands the fills submitted through the core's turn budgets.
    pub write_commands: u64,
    /// Consume passes that stopped with received data held because no write command was available.
    pub command_waits: u64,
    /// Receives the volume refused for a full table, an empty pool or a spent budget, which the next progress turn retries.
    pub receive_waits: u64,
    /// Counts READ-ORDER holds that the volume records in `writes_kept_back` during a fill receive.
    pub order_waits: u64,
    /// Placement calls, at PREPARE or on a progress turn, that left the PUT placing for the next turn: extents still unplaced, a placement completed with the shard hold still to take, a budget short of one placement at the PREPARE, or a busy pool gate. A call that found no free run counts in `run_waits`, or in `run_wait_refused` when refused at the run-waiter cap.
    pub place_waits: u64,
    pub run_waits: u64,
    /// The most PUTs live at once.
    pub live_peak: u32,
    pub begin_to_prepare_us: u64,
    pub begin_to_ready_us: u64,
    pub ready_to_published_us: u64,
    pub lends: bool,
    pub ahead_unbegun: u64,
    pub ahead_held: u64,
    pub ahead_dropped: u64,
    pub ahead_returned: u64,
}

pub(super) struct PutCore<'m> {
    /// `PutCore` uses the same key for lane fragment digests and resend digests.
    key: ResendKey,
    config: PutConfig,
    references: bool,
    report: PutReport,
    linger_us: u64,
    max_wait_us: u64,
    tries: usize,
    work: usize,
    write_cap: u64,
    pair_peer: Option<PeerId>,
    live: u32,
    granting: u32,
    peers: Box<[u32]>,
    clients: ClientWrites,
    classed: [u32; 2],
    peer_classed: Box<[[u32; 2]]>,
    share: usize,
    /// Each entry tracks a peer's resend-comparison turn and byte total. The first debit attempt in a new turn resets the total, even if the attempt fails.
    resent: Box<[(u64, usize)]>,
    /// Whether this turn lends: a PUT takes write commands beyond its peer's share.
    lending: bool,
    /// Whether a PUT of a peer below its share found no write command it may take this turn; the next turn then lends nothing.
    short: bool,
    /// An under-share peer's PUT sets both `awaits_command` and `short` when it records a wait for a write command or room in the turn ([`Wait::Command`]).
    awaits_command: bool,
    /// An upload that ends in `Stage::Filling` sets `ended_unwritten`; [`take_company`](Self::take_company) clears it.
    ended_unwritten: bool,
    /// See [`owes_progress`](Self::owes_progress).
    progress_owed: bool,
    lanes: Box<[Lane<'m>]>,
    free: Vec<u16>,
    /// `occupied` holds one bit per table slot, set exactly while that slot holds a PUT record.
    occupied: Box<[u64]>,
    waiting: Box<[u64]>,
    marked_waiters: Box<[u64]>,
    parked: Box<[u64]>,
    parked_count: u32,
    room_least: u64,
    /// When the PUT that has waited longest for room began to wait, and its slot.
    room_began: (u64, u32),
    room_refusal: FillReserveError,
    room_again: bool,
    /// The slot of the run waiter whose hold left PUTs that wait for room unasked in the latest pass that looked for them, [`NONE`] where it left none. Once that waiter's mark is gone, a pass asks them.
    held_by: u32,
    fills: bool,
    recorded_at: u64,
    window_resting: bool,
    /// `wait_floor` is a lower bound on the marked PUTs' wait units and equals their minimum while `floor_stale` is false. A lower floor makes `proves_no_run` harder to satisfy.
    wait_floor: u64,
    /// `floor_stale` records removal of a mark at `wait_floor`. The next progress pass with work recomputes `wait_floor` by scanning remaining marks once, batching recomputation across waiter removals.
    floor_stale: bool,
    pending: u32,
    /// The admission rank of each slot's PUT, [`NONE`] for a slot without one.
    rank: Box<[u32]>,
    /// The slot whose PUT holds each rank, [`NONE`] for a vacant rank.
    ranked: Box<[u32]>,
    /// One bit per rank, set while a PUT holds the rank.
    ranked_live: Box<[u64]>,
    /// One bit per rank, set while the rank's slot is set in `waiting`.
    ranked_waiting: Box<[u64]>,
    /// Each set bit identifies the rank of a stalled PUT.
    ranked_stalled: Box<[u64]>,
    /// One bit per rank, set while the rank's PUT waits for the journal's room outside the waiting set.
    ranked_journal: Box<[u64]>,
    ranked_ended: Box<[u64]>,
    /// `journal_waiters` counts the set bits of `ranked_journal`.
    journal_waiters: u32,
    /// `journal_at` records `journal_word()` before the last refused claim.
    journal_at: (u64, u64),
    journal_short: SuffixShort,
    journal_asks: bool,
    /// `journal_again` forces the next `journal_moved()` check to return true, then clears.
    journal_again: bool,
    revoked: bool,
    /// `stalled` counts the set bits of `ranked_stalled`.
    stalled: u32,
    /// `stalled_of` counts each peer's stalled PUTs.
    stalled_of: Box<[u32]>,
    next_rank: u32,
    turn: WorkBudget,
    /// The number of turns begun, so a PUT tells the turn of its PREPARE apart from later turns at the same `now_us`.
    turn_number: u64,
    /// The grants that this turn's progress pass has left of [`GRANTS`].
    grants: u32,
    /// [`sample_of_turn`] keeps the turn's first successful clock read here.
    turn_ticks: Option<u64>,
    copy: WorkBudget,
    deadlines: Deadlines,
    released: bool,
    /// Set when an upload ends unpublished, until the owner takes it.
    unpublished: bool,
    /// Set when a fill takes its upload's last fragment, until the owner takes it.
    whole: bool,
    run_waiter: bool,
    refused_run: u64,
    /// The fills that departed since the last take: published, failed or abandoned.
    departed: Departed,
    lost: bool,
    acks: Box<[u64]>,
    acks_pending: u32,
    ends_seen: u64,
    counted_whole: bool,
    /// `taken_units` counts units when a PUT reserves or claims them.
    taken_units: u64,
    /// The newest upload of more than [`SHORT_FRAGMENTS`] fragments whose PUT READY granted its whole body, until a turn finds no write command of it left to send.
    body: Option<RequestId>,
    checked_ahead: bool,
    ahead_deadlines: Deadlines,
    ahead_ready: Vec<Place>,
    /// Validated fragments in validation order.
    #[cfg(test)]
    validated: Vec<Validation>,
    #[cfg(test)]
    validated_overflow: bool,
}

/// The slot of a vacant rank.
const NONE: u32 = u32::MAX;

/// Ranks in the admission order: one for each table slot and each PUT.
fn ranks(config: &PutConfig, slots: u32) -> usize {
    slots as usize + config.puts as usize
}

#[cfg(test)]
const VALIDATED_ROOM: usize = 1 << 12;

/// One fragment the PUT core validated and retained.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Validation {
    pub(crate) key: [u8; 32],
    /// The fill's serial.
    pub(crate) serial: u64,
    pub(crate) index: u32,
    /// The fill's receipt base once this fragment was retained.
    pub(crate) base: u32,
}

/// Tests use this snapshot for conservation checks.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Occupancy {
    pub(super) live: u32,
    pub(super) peers: Vec<u32>,
    pub(super) free_lanes: usize,
    pub(super) records: Vec<u32>,
}

#[cfg(test)]
pub(super) fn waiting_placements<C, P: Platform>(requests: &Requests<C, Put<'_, '_, P>>) -> u32 {
    let table = requests.table();
    let mut waiting = 0;
    for slot in 0..table.high_water() {
        if let Some(id) = table.live_id(slot)
            && let Some(Request::Put(put)) = table.get(id)
            && put
                .stage
                .as_ref()
                .is_some_and(|stage| stage.run_wait().is_some())
        {
            waiting += 1;
        }
    }
    waiting
}

pub(super) struct PutLimits {
    pub(super) linger_us: u64,
    pub(super) max_wait_us: u64,
    pub(super) tries: usize,
    pub(super) work: usize,
    pub(super) fragments: u32,
    pub(super) write_cap: u64,
    /// Whether [`PutConfig::lends`] holds for the receive pool's data cap and the record's chunk length, and the volume's write commands list packets.
    pub(super) lends: bool,
}

impl<'m> PutCore<'m> {
    pub(super) fn charge(
        config: &PutConfig,
        (peers, slots): (u16, u32),
        fragments: u32,
    ) -> Option<usize> {
        let lane = (config.window as usize)
            .checked_add(LENT as usize)?
            .checked_mul(size_of::<Option<PacketLease<'m>>>())?
            .checked_add(digests(config, fragments).checked_mul(DATA_DIGEST_LEN)?)?
            .checked_add((config.window as usize).div_ceil(u64::BITS as usize) * size_of::<u64>())?
            .checked_add(size_of::<Lane<'m>>() + size_of::<u16>())?;
        let words = (slots as usize).div_ceil(u64::BITS as usize);
        let ranks = ranks(config, slots);
        (config.puts as usize)
            .checked_mul(lane)?
            .checked_add(usize::from(peers).checked_mul(
                2 * size_of::<u32>() + size_of::<(u64, usize)>() + size_of::<[u32; 2]>(),
            )?)?
            .checked_add(4 * words * size_of::<u64>())?
            .checked_add(words * size_of::<u64>())?
            .checked_add((slots as usize).checked_mul(size_of::<u32>())?)?
            .checked_add(ranks.checked_mul(size_of::<u32>())?)?
            .checked_add(5 * ranks.div_ceil(u64::BITS as usize) * size_of::<u64>())?
            .checked_add(2 * Deadlines::bytes(slots))?
            .checked_add(ClientWrites::bytes(peers, slots))?
            .checked_add(
                (config.puts as usize)
                    .checked_mul(usize::from(config.ahead != 0))?
                    .checked_mul(size_of::<Place>())?,
            )
    }

    pub(super) fn new<C, F>(
        config: PutConfig,
        limits: &PutLimits,
        key: [u8; DATA_DIGEST_LEN],
        requests: &Requests<C, F>,
        budget: &mut EngineBudget,
    ) -> Result<Self, EngineBudgetExceeded> {
        let (peers, slots) = (requests.table().peers(), requests.table().slots());
        let words = (slots as usize).div_ceil(u64::BITS as usize);
        let ranks = ranks(&config, slots);
        let rank_words = ranks.div_ceil(u64::BITS as usize);
        budget.charge(
            Self::charge(&config, (peers, slots), limits.fragments).unwrap_or(usize::MAX),
        )?;
        let lanes = (0..config.puts)
            .map(|_| Lane {
                ring: (0..config.window).map(|_| None).collect(),
                digests: vec![[0; DATA_DIGEST_LEN]; digests(&config, limits.fragments)]
                    .into_boxed_slice(),
                kept: (0..LENT).map(|_| None).collect(),
                owed: vec![0; (config.window as usize).div_ceil(u64::BITS as usize)]
                    .into_boxed_slice(),
            })
            .collect();
        Ok(Self {
            key: ResendKey::new(key),
            config,
            references: limits.lends,
            linger_us: limits.linger_us,
            max_wait_us: limits.max_wait_us,
            tries: limits.tries,
            work: limits.work,
            write_cap: limits.write_cap,
            pair_peer: None,
            live: 0,
            granting: 0,
            peers: vec![0; usize::from(peers)].into_boxed_slice(),
            clients: ClientWrites::new(peers, slots),
            classed: [0; 2],
            peer_classed: vec![[0; 2]; usize::from(peers)].into_boxed_slice(),
            share: (config.copy_bytes / usize::from(peers.max(1))).max(FRAGMENT_LEN as usize),
            resent: vec![(0, 0); usize::from(peers)].into_boxed_slice(),
            lanes,
            free: (0..config.puts).rev().map(|lane| lane as u16).collect(),
            occupied: vec![0; words].into_boxed_slice(),
            waiting: vec![0; words].into_boxed_slice(),
            marked_waiters: vec![0; words].into_boxed_slice(),
            parked: vec![0; words].into_boxed_slice(),
            parked_count: 0,
            room_least: u64::MAX,
            room_began: (u64::MAX, NONE),
            room_refusal: FillReserveError::PayloadFull,
            room_again: false,
            held_by: NONE,
            fills: true,
            recorded_at: 0,
            window_resting: false,
            wait_floor: u64::MAX,
            floor_stale: false,
            pending: 0,
            rank: vec![NONE; slots as usize].into_boxed_slice(),
            ranked: vec![NONE; ranks].into_boxed_slice(),
            ranked_live: vec![0; rank_words].into_boxed_slice(),
            ranked_waiting: vec![0; rank_words].into_boxed_slice(),
            ranked_stalled: vec![0; rank_words].into_boxed_slice(),
            ranked_journal: vec![0; rank_words].into_boxed_slice(),
            ranked_ended: vec![0; rank_words].into_boxed_slice(),
            journal_waiters: 0,
            journal_at: (0, 0),
            journal_short: SuffixShort::Room,
            journal_asks: false,
            journal_again: false,
            revoked: false,
            stalled: 0,
            stalled_of: vec![0; usize::from(peers)].into_boxed_slice(),
            next_rank: 0,
            turn: WorkBudget::new(0),
            turn_number: 0,
            grants: 0,
            turn_ticks: None,
            copy: WorkBudget::new(0),
            lending: true,
            short: false,
            awaits_command: false,
            ended_unwritten: false,
            progress_owed: true,
            deadlines: Deadlines::new(slots),
            released: false,
            unpublished: false,
            whole: false,
            run_waiter: false,
            refused_run: 0,
            departed: Departed::default(),
            lost: false,
            acks: vec![0; words].into_boxed_slice(),
            acks_pending: 0,
            ends_seen: 0,
            counted_whole: false,
            taken_units: 0,
            body: None,
            checked_ahead: false,
            ahead_deadlines: Deadlines::new(slots),
            ahead_ready: Vec::with_capacity(config.puts as usize * usize::from(config.ahead != 0)),
            #[cfg(test)]
            validated: Vec::new(),
            #[cfg(test)]
            validated_overflow: false,
            report: PutReport {
                lends: limits.lends,
                ..PutReport::default()
            },
        })
    }

    /// Notes that the PUT in `slot` owes an ACK at the turn's end.
    fn owe_ack(&mut self, slot: u16) {
        let (word, bit) = (usize::from(slot) / 64, u64::from(slot) % 64);
        if self.acks[word] & (1 << bit) == 0 {
            self.acks[word] |= 1 << bit;
            self.acks_pending += 1;
        }
    }

    pub(super) fn owes_acks(&self) -> bool {
        self.acks_pending != 0
    }

    fn clear_ack(&mut self, slot: u16) {
        let (word, bit) = (usize::from(slot) / 64, u64::from(slot) % 64);
        self.acks_pending -= u32::from(self.acks[word] >> bit & 1 != 0);
        self.acks[word] &= !(1 << bit);
    }

    pub(super) fn flush_acks<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
    ) {
        let mut from = 0;
        while let Some(slot) = next_set(&self.acks, from) {
            from = slot + 1;
            self.clear_ack(slot as u16);
            if let Some((table, put)) = requests.live_put(slot)
                && matches!(put.stage, Some(Stage::Filling(Filling::Ready, _)))
                && put.tell(serve)
            {
                self.acknowledge(requests, serve, table);
            }
        }
    }

    pub(super) fn take_refused_run(&mut self) -> u64 {
        std::mem::take(&mut self.refused_run)
    }

    /// Marked PUTs can also be waiting for units; `takes` distinguishes sizes that require a free run.
    pub(super) fn waits_for_runs<C, P: Platform>(
        &self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        takes: impl Fn(u64) -> bool,
    ) -> u32 {
        let (mut from, mut waiting) = (0, 0);
        while let Some(marked) = next_set(&self.marked_waiters, from) {
            from = marked + 1;
            let units = requests
                .live_put(marked)
                .and_then(|(_, put)| put.stage.as_ref().and_then(Stage::run_wait));
            waiting += u32::from(units.is_some_and(&takes));
        }
        waiting
    }

    pub(super) fn report(&self) -> PutReport {
        self.report
    }

    pub(super) fn room_waiting(&self) -> Option<(u32, u64)> {
        let waiters = self.report.room_waiters;
        (waiters != 0).then_some((waiters, self.room_began.0))
    }

    pub(super) fn ahead(&self) -> u32 {
        self.config.ahead
    }

    pub(super) fn stated_cut(&self) -> u16 {
        match self.config.ahead_large {
            0 | 1 => 0,
            _ if self.references => LENT_CUT,
            _ => 0,
        }
    }

    pub(super) fn granted_ahead(&self) -> bool {
        !self.ahead_ready.is_empty()
    }

    pub(super) fn take_ahead<C, P: Platform>(
        &mut self,
        requests: &Requests<C, Put<'_, '_, P>>,
    ) -> Option<Place> {
        while let Some(&Place {
            table,
            index,
            copied,
        }) = self.ahead_ready.last()
        {
            let most = match requests.table().get(table) {
                Some(Request::Put(put)) => u32::from(put.ahead_most),
                _ => 0,
            };
            let held = |index: &u32| {
                let place = Place {
                    table,
                    index: *index,
                    copied,
                };
                self.placed(requests, place).is_some()
            };
            if let Some(index) = (index..most).find(held)
                && let Some(next) = self.ahead_ready.last_mut()
            {
                next.index = index + 1;
                return Some(Place {
                    table,
                    index,
                    copied,
                });
            }
            self.ahead_ready.pop();
        }
        None
    }

    pub(super) fn held_ahead<C, P: Platform>(
        &mut self,
        requests: &Requests<C, Put<'_, '_, P>>,
        place: Place,
    ) -> Option<(&mut PacketLease<'m>, PeerId)> {
        let Some(Request::Put(put)) = requests.table().get(place.table) else {
            return None;
        };
        let at = (place.index % self.config.window) as usize;
        let held = self.lanes[usize::from(put.lane)].ring[at].as_mut();
        held.filter(|held| put.count() > 1 && raw_index(held.bytes()) == place.index)
            .map(|held| (held, put.peer))
    }

    /// Whether this turn lends: a PUT takes any write command the volume admits, where a turn that lends nothing gives a PUT a command only while its peer holds fewer than its share.
    #[cfg(test)]
    pub(super) fn lends(&self) -> bool {
        self.lending
    }

    /// The table slots that hold PUT records, oldest admission first.
    #[cfg(test)]
    pub(super) fn admission_order(&self) -> Vec<u32> {
        let mut order = Vec::new();
        let mut from = 0;
        while let Some(rank) = next_set(&self.ranked_live, from) {
            from = rank + 1;
            order.push(self.ranked[rank as usize]);
        }
        order
    }

    /// Checks that the held ranks name exactly the slots whose `occupied` bit is set, each once and below `next_rank`, that each held rank's slot holds that rank, and that a rank's waiting bit is set exactly when its slot's `waiting` bit is.
    #[cfg(test)]
    pub(super) fn check_admission_order(&self) -> Result<(), String> {
        let bit = |words: &[u64], at: usize| words[at / 64] & (1 << (at % 64)) != 0;
        let count =
            |words: &[u64]| -> usize { words.iter().map(|word| word.count_ones() as usize).sum() };
        let mut held = 0;
        for (at, &slot) in self.ranked.iter().enumerate() {
            let live = bit(&self.ranked_live, at);
            if live != (slot != NONE) {
                return Err(format!("rank {at} names slot {slot} with live bit {live}"));
            }
            if slot == NONE {
                if bit(&self.ranked_waiting, at) || bit(&self.ranked_ended, at) {
                    return Err(format!(
                        "vacant rank {at} has its waiting or its ended bit set"
                    ));
                }
                continue;
            }
            held += 1;
            if at >= self.next_rank as usize {
                return Err(format!(
                    "rank {at} is at or past the next rank {}",
                    self.next_rank
                ));
            }
            if !bit(&self.occupied, slot as usize) {
                return Err(format!("rank {at} names slot {slot}, which holds no PUT"));
            }
            if self.rank[slot as usize] as usize != at {
                return Err(format!(
                    "rank {at} names slot {slot}, whose rank is {}",
                    self.rank[slot as usize]
                ));
            }
            if bit(&self.ranked_waiting, at) != self.waiting(slot as u16) {
                return Err(format!("rank {at} and slot {slot} disagree on waiting"));
            }
        }
        let occupied = count(&self.occupied);
        if held != occupied {
            return Err(format!("{held} held ranks over {occupied} occupied slots"));
        }
        let (waiting, ranked) = (count(&self.waiting), count(&self.ranked_waiting));
        if waiting != ranked {
            return Err(format!(
                "{waiting} waiting slots over {ranked} waiting ranks"
            ));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn occupancy<C, F>(&self, requests: &Requests<C, F>) -> Occupancy {
        let table = requests.table();
        let mut records = vec![0; usize::from(table.peers())];
        for slot in 0..table.high_water() {
            if let Some(id) = table.live_id(slot)
                && let Some(Request::Put(_)) = table.get(id)
                && let Some(peer) = table.peer(id)
            {
                records[usize::from(peer.0)] += 1;
            }
        }
        Occupancy {
            live: self.live,
            peers: self.peers.to_vec(),
            free_lanes: self.free.len(),
            records,
        }
    }

    /// `(held, ring entries)` of each live PUT in its ready stage, for a test to compare: the two are equal while `held` counts exactly the fragments the lane ring holds.
    #[cfg(test)]
    pub(super) fn ready_lanes<C, P: Platform>(
        &self,
        requests: &Requests<C, Put<'_, '_, P>>,
    ) -> Vec<(u32, usize)> {
        let table = requests.table();
        (0..table.high_water())
            .filter_map(|slot| {
                let Some(Request::Put(put)) = table.get(table.live_id(slot)?) else {
                    return None;
                };
                let lane = &self.lanes[usize::from(put.lane)];
                matches!(put.stage, Some(Stage::Filling(Filling::Ready, _))).then(|| {
                    (
                        put.held,
                        (0..lane.ring.len())
                            .filter(|at| lane.waiting(*at, put.consumed).is_some())
                            .count(),
                    )
                })
            })
            .collect()
    }

    /// Starts recording validated fragments and clears the incomplete mark earlier validations set; a repeated call keeps the recorded history.
    #[cfg(test)]
    pub(super) fn track_validated(&mut self) {
        if self.validated.capacity() == 0 {
            self.validated.reserve_exact(VALIDATED_ROOM);
            self.validated_overflow = false;
        }
    }

    /// A validation beyond recording capacity marks the history incomplete.
    #[cfg(test)]
    fn record_validated(&mut self, validation: Validation) {
        if self.validated.len() < self.validated.capacity() {
            self.validated.push(validation);
        } else {
            self.validated_overflow = true;
        }
    }

    /// Returns validations in validation order and whether any validation exceeded recording capacity.
    #[cfg(test)]
    pub(super) fn validated(&self) -> (&[Validation], bool) {
        (&self.validated, self.validated_overflow)
    }

    /// Bytes the turn's copies and resend comparisons charged against the per-turn copy budget so far.
    #[cfg(test)]
    pub(super) fn turn_copy_bytes(&self) -> usize {
        self.copy.bytes_used()
    }

    pub(super) fn take_clients(&mut self) -> ClientWrites {
        std::mem::take(&mut self.clients)
    }

    /// Starts a turn with the write-command, command-byte and copy-byte budgets of [`PutConfig`]. Setting `short` disables lending for the next turn only.
    pub(super) fn begin_turn(&mut self) {
        self.turn_number += 1;
        self.grants = GRANTS;
        #[cfg(test)]
        if let Some(grants) = GRANTS_AT.get() {
            self.grants = grants;
        }
        self.turn_ticks = None;
        self.checked_ahead = false;
        self.awaits_command = false;
        self.lending = !std::mem::take(&mut self.short);
        self.turn = WorkBudget::with_io(0, self.config.commands, self.config.command_bytes);
        self.copy = WorkBudget::with_io(0, usize::MAX, self.config.copy_bytes);
    }

    pub(super) fn rest_pair<P: Platform, D: Disk>(&self, volume: &mut Volume<'_, '_, P, D>) {
        let over = (self.pair_peer).is_some_and(|peer| self.below_share(peer, volume) == 0);
        volume.rest_places(!self.lending && over);
    }

    /// Returns `true` after a turn in which an under-share peer's PUT recorded a wait for a write command or room in the turn ([`Wait::Command`]).
    pub(super) fn waits_for_command(&self) -> bool {
        self.awaits_command
    }

    /// `take_company` classifies uploads for the newest run's hold using the stalled uploads, the live uploads, the `writing` uploads that have a write out ([`Volume::uploads_writing`]) and whether an upload ended in `Stage::Filling` since its last call.
    pub(super) fn take_company(&mut self, writing: u32) -> Company {
        match std::mem::take(&mut self.ended_unwritten) {
            true => Company::Absent,
            false if self.stalled != 0 => Company::Waits,
            false if self.live > writing => Company::Comes,
            false => Company::Absent,
        }
    }

    /// Returns `true` while a PUT's placement is marked as waiting for a free run, or a PUT waits for room.
    pub(super) fn waits_for_run(&self) -> bool {
        self.report.room_waiters != 0 || self.marked_waiters.iter().any(|word| *word != 0)
    }

    pub(super) fn live(&self) -> u32 {
        self.live
    }

    /// Whether [`tick`](Self::tick), [`progress`](Self::progress) and [`take_company`](Self::take_company) can have something to do: the last `progress` began with an upload live, or one began since.
    /// So the turn behind the one that ended the last upload runs them once more, and what that upload left for a later turn, as the word to the storage that no fill waits for room, is put away there.
    pub(super) fn owes_progress(&self) -> bool {
        self.progress_owed
    }

    pub(super) fn taken_units(&self) -> u64 {
        self.taken_units
    }

    pub(super) fn maintained(&mut self) {
        self.taken_units = 0;
    }

    /// The turn time of the PUT READY of the newest longer upload, while that upload has a write command left to send.
    pub(super) fn body_unsent<C, P: Platform, D: Disk>(
        &mut self,
        requests: &Requests<C, Put<'_, '_, P>>,
        volume: &Volume<'_, '_, P, D>,
    ) -> Option<u64> {
        let ready_us = self.body.and_then(|table| {
            let Request::Put(put) = requests.table().get(table)? else {
                return None;
            };
            let Some(Stage::Filling(Filling::Ready, fill)) = &put.stage else {
                return None;
            };
            let sent = fill.progress(volume);
            (!sent.failed && sent.submitted_units < sent.len_units).then_some(put.ready_us)
        });
        if ready_us.is_none() {
            self.body = None;
        }
        ready_us
    }

    pub(super) fn follows_body(&self) -> bool {
        self.body.is_some()
    }

    pub(super) fn take_released(&mut self) -> bool {
        std::mem::take(&mut self.released)
    }

    pub(super) fn take_run_waiter(&mut self) -> bool {
        std::mem::take(&mut self.run_waiter)
    }

    /// Whether a live PUT holds `fill`, a shard and a serial: its departure, by publication, failure or abandonment, reaches [`take_departed`](Self::take_departed).
    pub(super) fn produces<C, P: Platform>(
        &self,
        requests: &Requests<C, Put<'_, '_, P>>,
        fill: (ShardIndex, u64),
    ) -> bool {
        let mut from = 0;
        while let Some(slot) = next_set(&self.occupied, from) {
            from = slot + 1;
            if let Some(id) = requests.table().live_id(slot)
                && let Some(Request::Put(put)) = requests.table().get(id)
                && let Some(Stage::Filling(_, held) | Stage::Draining(held, _)) = &put.stage
                && (held.shard(), held.serial()) == fill
            {
                return true;
            }
        }
        false
    }

    /// The fills that departed since the last call, if any did, so their followers can observe their terminals.
    pub(super) fn take_departed(&mut self) -> Option<Departed> {
        self.departed.fills[0]?;
        Some(std::mem::take(&mut self.departed))
    }

    pub(super) fn take_lost(&mut self) -> bool {
        std::mem::take(&mut self.lost)
    }

    fn flip(&mut self, slot: u16) {
        let slot = usize::from(slot);
        self.occupied[slot / 64] ^= 1 << (slot % 64);
    }

    fn rank_admission(&mut self, slot: u16) {
        if self.next_rank as usize == self.ranked.len() {
            self.renumber();
        }
        let rank = self.next_rank;
        self.next_rank += 1;
        self.rank[usize::from(slot)] = rank;
        self.ranked[rank as usize] = u32::from(slot);
        let rank = rank as usize;
        self.ranked_live[rank / 64] |= 1 << (rank % 64);
    }

    /// Moves the held ranks down to `0..held` in their order, with their slots and waiting bits. Each held rank moves to a rank at or below its own, so the scan from `old + 1` reads every later held rank once.
    fn renumber(&mut self) {
        #[cfg(test)]
        RENUMBERINGS.with(|total| total.set(total.get() + 1));
        let (mut next, mut from) = (0, 0);
        while let Some(old) = next_set(&self.ranked_live, from) {
            from = old + 1;
            if old != next {
                let (old, new) = (old as usize, next as usize);
                let slot = std::mem::replace(&mut self.ranked[old], NONE);
                self.ranked[new] = slot;
                self.rank[slot as usize] = next;
                self.ranked_live[old / 64] &= !(1 << (old % 64));
                self.ranked_live[new / 64] |= 1 << (new % 64);
                for ranks in [
                    &mut self.ranked_waiting,
                    &mut self.ranked_stalled,
                    &mut self.ranked_journal,
                    &mut self.ranked_ended,
                ] {
                    if ranks[old / 64] & (1 << (old % 64)) != 0 {
                        ranks[old / 64] &= !(1 << (old % 64));
                        ranks[new / 64] |= 1 << (new % 64);
                    }
                }
            }
            next += 1;
        }
        self.next_rank = next;
    }

    fn release_rank(&mut self, slot: u16) {
        let rank = std::mem::replace(&mut self.rank[usize::from(slot)], NONE) as usize;
        self.ranked[rank] = NONE;
        self.ranked_live[rank / 64] &= !(1 << (rank % 64));
        self.ranked_waiting[rank / 64] &= !(1 << (rank % 64));
        self.ranked_ended[rank / 64] &= !(1 << (rank % 64));
    }

    fn note_ended(&mut self, slot: u16) {
        if let Some(&rank) = self.rank.get(usize::from(slot))
            && rank != NONE
        {
            self.ranked_ended[rank as usize / 64] |= 1 << (rank % 64);
        }
    }

    fn waiting(&self, slot: u16) -> bool {
        let slot = usize::from(slot);
        self.waiting[slot / 64] & (1 << (slot % 64)) != 0
    }

    fn wait(&mut self, slot: u16) {
        self.unpark(slot);
        if !self.waiting(slot) {
            let rank = self.rank[usize::from(slot)] as usize;
            self.ranked_waiting[rank / 64] |= 1 << (rank % 64);
            let slot = usize::from(slot);
            self.waiting[slot / 64] |= 1 << (slot % 64);
            self.pending += 1;
        }
    }

    fn is_parked(&self, slot: u16) -> bool {
        let slot = usize::from(slot);
        self.parked[slot / 64] & (1 << (slot % 64)) != 0
    }

    fn park(&mut self, slot: u16) {
        if !self.is_parked(slot) {
            self.parked[usize::from(slot) / 64] |= 1 << (slot % 64);
            self.parked_count += 1;
        }
        self.settle(slot);
    }

    fn unpark(&mut self, slot: u16) {
        if self.is_parked(slot) {
            self.parked[usize::from(slot) / 64] &= !(1 << (slot % 64));
            self.parked_count -= 1;
        }
    }

    fn wake<P: Platform, D: Disk>(&mut self, volume: &mut Volume<'_, '_, P, D>) {
        let slots = self.rank.len();
        let over = volume.take_ended(|tag| {
            self.note_ended(tag);
            if usize::from(tag) < slots && (self.is_parked(tag) || self.is_stalled(tag)) {
                self.wait(tag);
            }
        });
        if over {
            self.ranked_ended.copy_from_slice(&self.ranked_live);
        }
        if self.parked_count == 0 && self.stalled == 0 {
            return;
        }
        let fill = crate::failover::serving::Operation::Fill;
        let admitted = || {
            volume
                .admit_authority_at_sample(fill, volume.serving_token())
                .is_ok()
        };
        if over || !admitted() {
            let mut from = 0;
            while let Some(slot) = next_set(&self.parked, from) {
                from = slot + 1;
                self.wait(slot as u16);
            }
            let held = (self.next_rank as usize).div_ceil(u64::BITS as usize);
            let mut from = 0;
            while let Some(rank) = next_set(&self.ranked_stalled[..held], from) {
                from = rank + 1;
                self.wait(self.ranked[rank as usize] as u16);
            }
        }
    }

    fn is_stalled(&self, slot: u16) -> bool {
        let rank = self.rank[usize::from(slot)] as usize;
        (self.ranked_stalled.get(rank / 64)).is_some_and(|word| word & (1 << (rank % 64)) != 0)
    }

    fn stall(&mut self, slot: u16, peer: PeerId) {
        if !self.is_stalled(slot) {
            let rank = self.rank[usize::from(slot)] as usize;
            self.ranked_stalled[rank / 64] |= 1 << (rank % 64);
            self.stalled += 1;
            self.stalled_of[usize::from(peer.0)] += 1;
        }
        self.settle(slot);
    }

    fn unstall(&mut self, slot: u16, peer: PeerId) {
        if self.stalled != 0 && self.is_stalled(slot) {
            let rank = self.rank[usize::from(slot)] as usize;
            self.ranked_stalled[rank / 64] &= !(1 << (rank % 64));
            self.stalled -= 1;
            self.stalled_of[usize::from(peer.0)] -= 1;
        }
    }

    fn awaits_journal(&self, rank: u32) -> bool {
        let rank = rank as usize;
        (self.ranked_journal.get(rank / 64)).is_some_and(|word| word & (1 << (rank % 64)) != 0)
    }

    fn await_journal(&mut self, slot: u16, units: u64) {
        self.unmark_waiter(slot, units);
        self.settle(slot);
        let rank = self.rank[usize::from(slot)] as usize;
        self.ranked_journal[rank / 64] |= 1 << (rank % 64);
        self.journal_waiters += 1;
    }

    fn leave_journal(&mut self, rank: u32) {
        let rank = rank as usize;
        self.ranked_journal[rank / 64] &= !(1 << (rank % 64));
        self.journal_waiters -= 1;
    }

    fn journal_moved<P: Platform>(&mut self, storage: &crate::storage::Storage<P>) -> bool {
        std::mem::take(&mut self.journal_again) || journal_word(storage) != self.journal_at
    }

    pub(super) fn revoked(&mut self) {
        self.revoked = true;
    }

    #[cold]
    #[inline(never)]
    fn end_revoked_waiters<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        now_us: u64,
    ) {
        let mut from = 0;
        while let Some(rank) = next_set(&self.ranked_live, from) {
            from = rank + 1;
            if let Some((table, put)) = requests.live_put(self.ranked[rank as usize])
                && put.claim_revoked()
            {
                self.end_revoked(requests, serve, table, now_us);
            }
        }
        let mut from = 0;
        while let Some(slot) = next_set(&self.parked, from) {
            from = slot + 1;
            if let Some((table, put)) = requests.live_put(slot)
                && put.record_revoked()
            {
                self.report.failed_publish += 1;
                let status = publish_status(FillPublishError::Superseded);
                self.fail(requests, serve, table, status, now_us);
            }
        }
    }

    /// Ends each PUT that waits ahead of its grant with `closed`, for which the storage takes no fill. No room comes back with that end, and a pass makes no claim for a wait that the run bound proves, so neither tells them.
    #[cold]
    #[inline(never)]
    fn end_closed_waiters<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        closed: FillReserveError,
        now_us: u64,
    ) {
        let mut from = 0;
        while let Some(rank) = next_set(&self.ranked_live, from) {
            from = rank + 1;
            if let Some((table, put)) = requests.live_put(self.ranked[rank as usize])
                && (put.stage.as_ref()).is_some_and(|stage| stage.run_wait().is_some())
            {
                let status = self.reserve_status(ReserveRefusal::Fill(closed));
                self.fail(requests, serve, table, status, now_us);
            }
        }
    }

    #[inline(never)]
    fn serve_stalled<P: Platform, D: Disk>(&mut self, volume: &Volume<'_, '_, P, D>) {
        for peer in 0..self.stalled_of.len() as u16 {
            if self.stalled_of[usize::from(peer)] != 0 {
                self.wait_for(volume, PeerId(peer), Wait::Command);
            }
        }
    }

    #[inline]
    fn next_visit<P: Platform, D: Disk>(
        &mut self,
        volume: &Volume<'_, '_, P, D>,
        held: usize,
        (from, woken): (u32, bool),
    ) -> Option<u32> {
        let ranks = if woken {
            &self.ranked_live
        } else {
            &self.ranked_waiting
        };
        let mut waiting = next_set(&ranks[..held], from);
        if self.journal_asks && self.journal_waiters != 0 {
            let journal = next_set(&self.ranked_journal[..held], from);
            waiting = waiting.into_iter().chain(journal).min();
        }
        if self.stalled == 0 || volume.write_room() == 0 {
            return waiting;
        }
        let Some(stalled) = next_set(&self.ranked_stalled[..held], from) else {
            return waiting;
        };
        if waiting.is_some_and(|waiting| waiting < stalled) {
            return waiting;
        }
        self.wait(self.ranked[stalled as usize] as u16);
        Some(stalled)
    }

    fn settle(&mut self, slot: u16) {
        if self.waiting(slot) {
            let rank = self.rank[usize::from(slot)] as usize;
            self.ranked_waiting[rank / 64] &= !(1 << (rank % 64));
            let slot = usize::from(slot);
            self.waiting[slot / 64] &= !(1 << (slot % 64));
            self.pending -= 1;
        }
    }

    fn is_marked(&self, slot: u32) -> bool {
        let slot = slot as usize;
        self.marked_waiters[slot / 64] & (1 << (slot % 64)) != 0
    }

    /// Whether the first waiter, which began to wait at `began_us`, holds the later ones: it has waited half of its span and the allocator's window, which can make it a run, does not rest.
    fn holds(&self, began_us: u64, now_us: u64) -> bool {
        !self.window_resting && now_us.saturating_sub(began_us) >= self.config.run_wait_us / 2
    }

    /// Whether the first run waiter of the waiting set [`holds`](Self::holds).
    #[cold]
    fn first_waiter_holds<C, P: Platform>(
        &self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        now_us: u64,
    ) -> bool {
        let mut from = 0;
        while let Some(rank) = next_set(&self.ranked_waiting, from) {
            from = rank + 1;
            if let Some((_, put)) = requests.live_put(self.ranked[rank as usize])
                && (put.stage.as_ref()).is_some_and(|stage| stage.run_wait().is_some())
            {
                return self.holds(put.wait_began_us, now_us);
            }
        }
        false
    }

    fn mark_waiter(&mut self, slot: u16, units: u64) {
        let slot = usize::from(slot);
        self.marked_waiters[slot / 64] |= 1 << (slot % 64);
        self.wait_floor = self.wait_floor.min(units);
    }

    fn room(&mut self, slot: u16, bound: u64, began_us: u64) {
        self.settle(slot);
        self.report.room_waiters += 1;
        self.report.room_waits += 1;
        self.room_least = self.room_least.min(bound);
        self.room_began = self.room_began.min((began_us, u32::from(slot)));
    }

    /// Takes a PUT that waits for room out of the count. That PUT's wait can be the bound, so the next pass takes the bound anew from those that stay.
    fn leave_room(&mut self) {
        self.report.room_waiters -= 1;
        self.room_again = self.report.room_waiters != 0;
        if !self.room_again {
            self.room_least = u64::MAX;
            self.room_began = (u64::MAX, NONE);
        }
    }

    /// Clears the mark of `slot`, whose placement waited for `units`. Removing a marked waiter whose `units` is at or below `wait_floor` sets `floor_stale`. An unmarked slot is left unchanged.
    fn unmark_waiter(&mut self, slot: u16, units: u64) {
        if !self.is_marked(u32::from(slot)) {
            return;
        }
        let slot = usize::from(slot);
        self.marked_waiters[slot / 64] &= !(1 << (slot % 64));
        self.floor_stale |= units <= self.wait_floor;
    }

    /// Recomputes a stale `wait_floor` as the least wait units of the marked PUTs, reading each marked record once.
    fn refresh_wait_floor<C, P: Platform>(&mut self, requests: &mut Requests<C, Put<'_, '_, P>>) {
        if !std::mem::take(&mut self.floor_stale) {
            return;
        }
        self.wait_floor = u64::MAX;
        let mut from = 0;
        while let Some(marked) = next_set(&self.marked_waiters, from) {
            from = marked + 1;
            #[cfg(test)]
            FLOOR_READS.with(|total| total.set(total.get() + 1));
            let marked_units = requests
                .live_put(marked)
                .and_then(|(_, put)| put.stage.as_ref().and_then(Stage::run_wait));
            debug_assert!(
                marked_units.is_some(),
                "marked slot {marked} holds no placement"
            );
            self.wait_floor = self.wait_floor.min(marked_units.unwrap_or(u64::MAX));
        }
    }

    #[cfg(test)]
    pub(super) fn check_holding<C, P: Platform>(
        &self,
        requests: &Requests<C, Put<'_, '_, P>>,
    ) -> Result<(), String> {
        let table = requests.table();
        let put_in = |slot: u32| match table.live_id(slot).and_then(|id| table.get(id)) {
            Some(Request::Put(put)) => Some(put),
            _ => None,
        };
        let mut granting = 0;
        let mut from = 0;
        while let Some(slot) = next_set(&self.occupied, from) {
            from = slot + 1;
            let put = put_in(slot).ok_or_else(|| format!("occupied slot {slot} holds no PUT"))?;
            let holds = matches!(put.stage, Some(Stage::Placing(_) | Stage::Filling(_, _)));
            if holds != put.grants && put.stage.is_some() {
                return Err(format!(
                    "slot {slot} holds a grant {holds}, marked {}",
                    put.grants
                ));
            }
            granting += u32::from(put.grants);
        }
        if granting != self.granting {
            return Err(format!(
                "{granting} PUTs hold a grant, counted {}",
                self.granting
            ));
        }
        Ok(())
    }

    /// Returns an error unless a later turn finds each ready PUT that has something left to do. The waiting and the
    /// stalled set are read each turn. A PUT outside them needs an event that puts it back: a write of its own that is
    /// out, room in the journal, or the verdict on one of its fragments. A PUT with nothing in hand waits for its peer.
    #[cfg(test)]
    pub(super) fn check_waits<P: Platform, D: Disk, C>(
        &self,
        requests: &Requests<C, Put<'_, '_, P>>,
        volume: &Volume<'_, '_, P, D>,
    ) -> Result<(), String> {
        let table = requests.table();
        let mut from = 0;
        while let Some(slot) = next_set(&self.occupied, from) {
            from = slot + 1;
            let Some(Request::Put(put)) = table.live_id(slot).and_then(|id| table.get(id)) else {
                continue;
            };
            let Some(Stage::Filling(Filling::Ready, fill)) = &put.stage else {
                continue;
            };
            let at = slot as u16;
            if self.waiting(at) || self.is_stalled(at) {
                continue;
            }
            let lane = &self.lanes[usize::from(put.lane)];
            let checks = lane.owed.iter().any(|word| *word != 0);
            let writes = fill.outstanding_commands(volume) > 0 || volume.tells_end(at);
            let found = match self.is_parked(at) {
                true => put.recording || writes,
                false => {
                    let empty = put.held == 0 && !put.staged && !writes;
                    checks || (empty && put.consumed < put.count())
                }
            };
            if !found {
                return Err(format!(
                    "slot {slot}: parked {}, {} of {} fragments consumed, {} held, base {}, {} commands counted, staged {}, recording {}",
                    self.is_parked(at),
                    put.consumed,
                    put.count(),
                    put.held,
                    put.base,
                    put.commands,
                    put.staged,
                    put.recording,
                ));
            }
        }
        Ok(())
    }

    /// Returns an error where [`tick`](Self::tick), [`progress`](Self::progress) or [`take_company`](Self::take_company) would find something to do though [`owes_progress`](Self::owes_progress) says that they have nothing.
    #[cfg(test)]
    pub(super) fn check_rest<P: Platform, D: Disk>(
        &self,
        volume: &Volume<'_, '_, P, D>,
    ) -> Result<(), String> {
        if self.owes_progress() {
            return Ok(());
        }
        let waits = (self.pending, self.stalled, self.parked_count);
        let lines = (self.journal_waiters, self.report.record_waiters);
        let due = (self.deadlines.len(), self.ahead_deadlines.len());
        let left = (self.ended_unwritten, volume.rests_of_uploads());
        let found = (
            waits,
            lines,
            due,
            self.report.room_waiters,
            left,
            self.fills,
        );
        match found {
            ((0, 0, 0), (0, 0), (0, 0), 0, (false, true), false) => Ok(()),
            _ => Err(format!("a turn with no upload left {found:?}")),
        }
    }

    #[cfg(test)]
    pub(super) fn check_marked_waiters<C, P: Platform>(
        &self,
        requests: &Requests<C, Put<'_, '_, P>>,
    ) -> Result<(), String> {
        let (mut floor, mut marks, mut from) = (u64::MAX, 0, 0);
        while let Some(slot) = next_set(&self.marked_waiters, from) {
            from = slot + 1;
            marks += 1;
            if !self.waiting(slot as u16) {
                return Err(format!("marked slot {slot} has no progress-turn work"));
            }
            let units = requests
                .table()
                .live_id(slot)
                .and_then(|id| requests.table().get(id))
                .and_then(|request| match request {
                    Request::Put(put) => put.stage.as_ref().and_then(Stage::run_wait),
                    Request::Get(_) => None,
                })
                .ok_or(format!("marked slot {slot} holds no waiting placement"))?;
            floor = floor.min(units);
        }
        if self.wait_floor > floor || (!self.floor_stale && self.wait_floor != floor) {
            return Err(format!(
                "wait floor {} (stale: {}) over marks of least {floor}",
                self.wait_floor, self.floor_stale
            ));
        }
        if marks > self.report.run_waiters {
            return Err(format!(
                "{marks} marks over {} waiters",
                self.report.run_waiters
            ));
        }
        let table = requests.table();
        let roomed = (0..table.high_water())
            .filter(|&slot| {
                let put = table.live_id(slot).and_then(|id| table.get(id));
                matches!(put, Some(Request::Put(put)) if matches!(put.stage, Some(Stage::Claiming(..))))
                    && !self.waiting(slot as u16)
                    && !self.awaits_journal(self.rank[slot as usize])
            })
            .count();
        if roomed != self.report.room_waiters as usize {
            return Err(format!(
                "{roomed} claims outside the waiting set, {} counted",
                self.report.room_waiters
            ));
        }
        if roomed == 0 && (self.room_least, self.room_began) != (u64::MAX, (u64::MAX, NONE)) {
            return Err(format!(
                "no PUT waits for room under a bound of {} units",
                self.room_least
            ));
        }
        let (mut line, mut from) = (0, 0);
        while let Some(rank) = next_set(&self.ranked_journal, from) {
            from = rank + 1;
            line += 1;
            let slot = self.ranked[rank as usize];
            let put = table.live_id(slot).and_then(|id| table.get(id));
            let short = matches!(put, Some(Request::Put(put)) if put.journal.is_some()
                && matches!(put.stage, Some(Stage::Claiming(..))));
            if !short || self.waiting(slot as u16) || self.is_marked(slot) {
                return Err(format!(
                    "rank {rank} waits for the journal and slot {slot} does not"
                ));
            }
        }
        if line != self.journal_waiters {
            return Err(format!(
                "{line} journal waiters, {} counted",
                self.journal_waiters
            ));
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments)]
    pub(super) fn take<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        permits: &PutPermits,
        open: Result<(), Status>,
        coverage: Option<&Fencing>,
        session: Admitted,
        header: &Header,
        now_us: u64,
    ) -> bool {
        let id = RequestId::from_wire(header.request);
        if u32::from(id.slot()) >= session.caps.slots {
            refuse(serve, session, header, Status::InvalidRequest);
            return true;
        }
        match requests.route(session.peer, id, Operation::Put) {
            Route::Outside => refuse(serve, session, header, Status::InvalidRequest),
            Route::WrongOperation => {}
            Route::Same {
                active: Some(table),
                ..
            } if requests.put_mut(table).is_some_and(|put| !put.draining()) => {
                self.live_frame(requests, serve, volume, table, session, header, now_us);
            }
            // `active`, when set, is an ended PUT still draining under its
            // binding, whose terminal was dropped or is not yet sent. The
            // replayed PUT ERROR or the `UnknownOutcome` this frame draws
            // names that record and frees the binding once sent; a
            // `ConflictingRequest` answer keeps the binding.
            Route::Same { active, cached } => {
                match cached.and_then(|row| row.current(session.epoch, now_us)) {
                    Some(Outcome::Put(row)) if row.fingerprint.matches(header) => {
                        replay(serve, active, session, header, &row);
                    }
                    Some(_) => refuse(serve, session, header, Status::ConflictingRequest),
                    None => answer(serve, active, session, header, Status::UnknownOutcome),
                }
            }
            Route::Fresh if header.kind == Kind::PutBegin => {
                match self.begin(
                    requests, volume, permits, open, coverage, session, header, now_us,
                ) {
                    Ok(table) => {
                        volume.tag_client(table.slot(), session.peer.0);
                        self.report.begun += 1;
                        self.report.live_peak = self.report.live_peak.max(self.live);
                        if let Some(put) = requests.put_mut(table) {
                            put.reply(serve, None, Kind::PutAuthority, None, 0);
                        }
                    }
                    Err(refusal) => {
                        self.settle_begin(requests, session, header, now_us, refusal.status());
                        let counter = match refusal {
                            BeginRefusal::Live(cause) => {
                                self.report.refused_live += 1;
                                match cause {
                                    LiveCause::GlobalCap => &mut self.report.refused_global_cap,
                                    LiveCause::PeerShare => &mut self.report.refused_peer_share,
                                    LiveCause::GetBacklog => &mut self.report.refused_get_backlog,
                                    LiveCause::LaneGuard => &mut self.report.refused_lane_guard,
                                }
                            }
                            BeginRefusal::Namespace(_) => &mut self.report.refused_namespace,
                            BeginRefusal::Fill(BeginError::FillSlotsFull) => {
                                &mut self.report.refused_fill_slots
                            }
                            BeginRefusal::Fill(BeginError::InProgress) => {
                                &mut self.report.refused_in_progress
                            }
                            BeginRefusal::Fill(_) | BeginRefusal::Admission(_) => {
                                &mut self.report.refused_other
                            }
                        };
                        *counter += 1;
                        refuse(serve, session, header, refusal.status());
                    }
                }
            }
            Route::Fresh if header.flags & PUT_AHEAD != 0 => {
                // Returning before `requests.settle` keeps the request ID fresh for the matching BEGIN.
                self.report.ahead_unbegun += 1;
                return false;
            }
            Route::Fresh => {
                // The rowless slot answers the identity's late BEGIN
                // `UnknownOutcome` whatever cache version that BEGIN names.
                // On a slot a request still binds, that BEGIN is refused
                // while the binding lasts and answered `UnknownOutcome`
                // once it frees.
                requests.settle(session.peer, id, None);
                refuse(serve, session, header, Status::UnknownOutcome);
            }
            Route::Older => refuse(serve, session, header, Status::UnknownOutcome),
        }
        true
    }

    /// Caches `status` for the refused BEGIN's fresh request identity so
    /// retransmissions replay the refusal. On a wire slot a request still
    /// binds, the namespace keeps the refused generation alone: a
    /// retransmission is refused again while the binding lasts and answered
    /// `UnknownOutcome` once it frees.
    fn settle_begin<C, P: Platform>(
        &self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        session: Admitted,
        header: &Header,
        now_us: u64,
        status: Status,
    ) {
        let cached = Cached {
            epoch: session.epoch,
            expires_us: now_us
                .saturating_add(self.wait_us(header))
                .saturating_add(self.linger_us),
            outcome: Outcome::Put(PutRow {
                fingerprint: Fingerprint {
                    key: header.key,
                    serial: 0,
                    shape: None,
                    version: begin_version(header),
                },
                terminal: Terminal::Failed(status),
            }),
        };
        requests.settle(
            session.peer,
            RequestId::from_wire(header.request),
            Some(cached),
        );
    }

    #[expect(clippy::too_many_arguments)]
    fn begin<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        volume: &Volume<'s, 'a, P, D>,
        permits: &PutPermits,
        open: Result<(), Status>,
        coverage: Option<&Fencing>,
        session: Admitted,
        header: &Header,
        now_us: u64,
    ) -> Result<RequestId, BeginRefusal> {
        open.map_err(BeginRefusal::Admission)?;
        permits
            .check(session.peer)
            .map_err(BeginRefusal::Admission)?;
        let peer = usize::from(session.peer.0);
        let full = match self.peers.get(peer) {
            _ if self.live >= self.config.puts => Some(LiveCause::GlobalCap),
            Some(&held) if held < self.config.peer_puts => None,
            _ => Some(LiveCause::PeerShare),
        };
        // The upload that waits keeps its place until the backlog, the coverage and the request table let the BEGIN pass.
        let oldest = |cause| {
            let waiting = self.oldest_waiting(requests, session.peer);
            waiting.ok_or(BeginRefusal::Live(cause))
        };
        let yields = full.map(oldest).transpose()?;
        if self.get_backlogged(requests.table(), session.peer) {
            return Err(BeginRefusal::Live(LiveCause::GetBacklog));
        }
        let version = begin_version(header);
        if let Some(fencing) = coverage.filter(|fencing| !fencing.admits(&header.key, version)) {
            let status = match fencing.known_saturated(&header.key) {
                true => Status::AttemptExhausted,
                false => fenced(fencing, &header.key, version),
            };
            return Err(BeginRefusal::Admission(status));
        }
        let id = RequestId::from_wire(header.request);
        let (storage, tries, work) = (volume.storage(), self.tries, self.work);
        let begin = || {
            let mut work = WorkBudget::new(work);
            storage.begin_fill(&header.key, version, tries, &mut work)
        };
        let mut granted = None;
        if let Some(table) = yields {
            // The end of `table` lifts two refusals: the pressure that it is part of, and the binding of its own wire slot, where a fresh generation shows that the client left it.
            let slot = requests.slot(session.peer, id.slot());
            let own = slot.is_some_and(|slot| slot.active == Some(table));
            let vacancy = match own {
                true => requests.vacancy_behind_binding(session.peer, id),
                false => requests.vacancy(session.peer, id).map(drop),
            };
            if let Err(refusal) = vacancy
                && !matches!(refusal, Refusal::Pressure(_))
            {
                return Err(BeginRefusal::Namespace(refusal));
            }
            // The storage is asked ahead of the end, so a BEGIN of a key whose fill is in progress ends nothing. Where the shard's fill table is full, it is asked again behind the end, which can leave a record there.
            match begin() {
                Err(BeginError::FillSlotsFull) => {}
                asked => granted = Some(asked.map_err(BeginRefusal::Fill)?),
            }
            self.yield_place(requests, table, now_us);
        }
        let vacancy = requests
            .vacancy(session.peer, id)
            .map_err(BeginRefusal::Namespace)?;
        let lane = *self
            .free
            .last()
            .ok_or(BeginRefusal::Live(LiveCause::LaneGuard))?;
        let mut begun = granted.map_or_else(begin, Ok);
        if matches!(begun, Err(BeginError::FillSlotsFull)) {
            let mut work = WorkBudget::new(self.work.saturating_mul(2));
            let served = storage.service_fills_of(&header.key, self.tries, &mut work);
            if served.is_ok_and(|served| served.released > 0) {
                begun = begin();
            }
        }
        let attempt = begun.map_err(BeginRefusal::Fill)?;
        let deadline_us = now_us.saturating_add(self.wait_us(header));
        let put = || Put {
            peer: session.peer,
            epoch: session.epoch,
            request: header.request,
            fingerprint: Fingerprint {
                key: header.key,
                serial: attempt.serial(),
                shape: None,
                version,
            },
            deadline_us,
            begun_us: now_us,
            ready_us: 0,
            prepared_turn: 0,
            wait_began_us: 0,
            expires_s: 0,
            lane,
            base: 0,
            consumed: 0,
            counted: 0,
            held: 0,
            offset: 0,
            granted: 0,
            window: 0,
            first: FRAGMENT_LEN as u16,
            lent: false,
            ahead_most: 0,
            count: 0,
            commands: 0,
            quiet: 0,
            staged: false,
            recording: false,
            told: true,
            ack_refused: false,
            journal: None,
            class: None,
            ahead: Ahead::Unasked,
            grants: false,
            stage: Some(Stage::Authority(Some(attempt))),
        };
        let table = vacancy.bind(|| Request::Put(put()));
        self.free.pop();
        self.flip(table.slot());
        self.rank_admission(table.slot());
        self.deadlines.set(table.slot(), deadline_us);
        self.live += 1;
        self.progress_owed = true;
        self.peers[peer] += 1;
        Ok(table)
    }

    /// A BEGIN from `peer` hits the backlog limit when live GETs total at least [`PutConfig::get_backlog`] and `2 * peers` times `peer`'s live GETs reaches it too, so `peer` holds at least half its equal share of that limit. Live GETs include active and draining requests and exclude the PUTs counted by `self.live` globally and `self.peers` per peer.
    fn get_backlogged<T>(&self, table: &RequestTable<T>, peer: PeerId) -> bool {
        let backlog = self.config.get_backlog;
        if table.census().live() - self.live < backlog {
            return false;
        }
        let share = table.peer_census(peer);
        let own = share.active + share.draining - self.peers[usize::from(peer.0)];
        u64::from(own) * 2 * self.peers.len() as u64 >= u64::from(backlog)
    }

    fn wait_us(&self, header: &Header) -> u64 {
        (u64::from(header.remaining_ms) * 1000).min(self.max_wait_us)
    }

    #[expect(clippy::too_many_arguments)]
    #[inline(always)]
    fn live_frame<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        table: RequestId,
        session: Admitted,
        header: &Header,
        now_us: u64,
    ) {
        let wait_us = self.wait_us(header);
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        if put.epoch != session.epoch {
            return refuse(serve, session, header, Status::SessionMismatch);
        }
        if !put.fingerprint.matches(header) {
            return refuse(serve, session, header, Status::ConflictingRequest);
        }
        // A reservation, write receive or publication that unwound left `stage` at `None`; the next matching BEGIN, PREPARE or CANCEL ends the PUT with `UnknownOutcome`.
        if put.stage.is_none() {
            return self.fail(requests, serve, table, Status::UnknownOutcome, now_us);
        }
        let again = put.asked_again();
        match header.kind {
            Kind::PutBegin => {
                put.deadline_us = put.deadline_us.min(now_us.saturating_add(wait_us));
                self.deadlines.lower(table.slot(), put.deadline_us);
                if again {
                    self.owe_ack(table.slot());
                } else {
                    put.reply(serve, None, Kind::PutAuthority, None, 0);
                }
            }
            Kind::PutPrepare if put.fingerprint.shape.is_none() => {
                self.prepare(requests, serve, volume, table, session, header, now_us);
            }
            Kind::PutPrepare => match put.stage {
                Some(Stage::Filling(Filling::Ready, _)) => {
                    let lane = &self.lanes[usize::from(put.lane)];
                    let lacks_ready = put.base == 0 || put.may_lack_ready(lane);
                    if !again && !put.ack_refused && lacks_ready {
                        put.reply(serve, None, Kind::PutReady, None, 0);
                    }
                    if again || put.base != 0 {
                        put.told = false;
                        self.owe_ack(table.slot());
                    }
                }
                // Before PUT READY, PUT AUTHORITY confirms to the client that the owner still holds the PUT.
                Some(
                    Stage::Claiming(..) | Stage::Placing(_) | Stage::Filling(Filling::Priming, _),
                ) => {
                    if put.journal.is_some() {
                        put.wait_began_us = now_us;
                    }
                    put.withdraw_authority(serve);
                    put.reply(serve, None, Kind::PutAuthority, None, 0);
                }
                Some(Stage::Standing(_)) => {
                    self.prepare_again(requests, serve, volume, table, session, header, now_us);
                }
                _ => {}
            },
            Kind::PutCancel => {
                let cancel = Status::from_wire(header.status).unwrap_or(Status::Cancelled);
                let status = put.ending(cancel);
                self.refuse_with(requests, serve, table, status, None, now_us);
            }
            _ => {}
        }
    }

    #[expect(clippy::too_many_arguments)]
    #[inline(always)]
    fn prepare<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        table: RequestId,
        session: Admitted,
        header: &Header,
        now_us: u64,
    ) {
        let (tries, work, window) = (self.tries, self.work, self.config.window);
        let asking = self.granting + 1;
        let room = self.class_room(session.peer);
        let behind = self.report.room_waiters != 0;
        let waiters = self.report.run_waiters;
        let behind_run = waiters != 0
            && (waiters < self.config.run_waiters || self.first_waiter_holds(requests, now_us));
        let larger = self.config.ahead_large > 1 && header.count > 1 && header.grant != 0;
        let ahead_first = FragmentGeometry::ahead_first(self.stated_cut(), header.total);
        if !behind {
            let _ = volume.storage().take_room();
        }
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        let shape = Shape::of(header);
        put.fingerprint.shape = Some(shape);
        put.cut(FRAGMENT_LEN);
        let single =
            self.config.ahead != 0 && (header.count, header.grant, header.offset) == (1, 1, 0);
        if larger && ahead_first != Some(FRAGMENT_LEN - header.offset as u32) {
            return self.fail(requests, serve, table, Status::InvalidRequest, now_us);
        }
        if single || larger {
            put.cut(FRAGMENT_LEN - header.offset as u32);
            put.ahead_most = match single {
                true => 1,
                false => (header.grant)
                    .min(self.config.ahead_large)
                    .min(session.caps.window) as u8,
            };
            let until_us = now_us.saturating_add(self.config.run_wait_us);
            let hold_us = match single && header.flags & PUT_AHEAD != 0 {
                true => ANSWER_HOLD_US,
                false => 0,
            };
            put.ahead = match put.ahead {
                Ahead::Missed => Ahead::Shut,
                _ => Ahead::Open {
                    until_us,
                    answer_us: now_us.saturating_add(hold_us),
                },
            };
            self.ahead_deadlines.set(table.slot(), until_us);
        } else {
            put.ahead = Ahead::Unasked;
        }
        self.report.begin_to_prepare_us += now_us.saturating_sub(put.begun_us);
        put.prepared_turn = self.turn_number;
        let queued = behind || self.journal_waiters != 0 || behind_run;
        let clocked = (room, &mut self.turn_ticks);
        match reserve(put, volume, shape, (tries, work), (queued, asking), clocked) {
            Ok(taken) => {
                self.taken_units += taken;
                if let Some(class) = put.class {
                    self.classed[class as usize] += 1;
                    self.peer_classed[usize::from(session.peer.0)][class as usize] += 1;
                }
                put.grants = !matches!(put.stage, Some(Stage::Claiming(..)));
                self.granting += u32::from(put.grants);
                put.window = window.min(session.caps.window);
                put.granted = put.count().min(put.window);
                self.wait(table.slot());
                self.report.journal_waits += u64::from(put.journal.is_some());
                let refused = match &put.stage {
                    Some(Stage::Claiming(_, admitted, refusal)) => {
                        room_bound(*refusal, admitted.units()).map(|bound| (bound, *refusal))
                    }
                    _ => None,
                };
                match &put.stage {
                    Some(stage) if stage.run_wait().is_some() => {
                        // An INVALIDATE between the BEGIN and this PREPARE came ahead of the wait.
                        self.revoked |= put.claim_revoked();
                        self.start_run_wait(requests, serve, table, now_us);
                        let waits = requests
                            .put_mut(table)
                            .is_some_and(|put| matches!(put.stage, Some(Stage::Claiming(..))));
                        if let Some((bound, refusal)) = refused.filter(|_| waits) {
                            self.room_refusal = refusal;
                            self.room(table.slot(), bound, now_us);
                        }
                    }
                    Some(Stage::Placing(_)) => self.report.place_waits += 1,
                    _ => self.prime(requests, serve, volume, table, now_us),
                }
            }
            Err(ReserveRefusal::Class(units)) if self.stands(put, now_us) => {
                if let Some(Stage::Authority(Some(attempt))) = put.stage.take() {
                    put.stage = Some(Stage::Standing(attempt));
                }
                put.ahead = Ahead::Unasked;
                self.report.begin_to_prepare_us -= now_us.saturating_sub(put.begun_us);
                self.report.class_waits += 1;
                self.report.class_waiters += 1;
                self.refused_run = self.refused_run.max(units);
            }
            Err(refusal) => {
                let status = self.reserve_status(refusal);
                self.fail(requests, serve, table, status, now_us);
            }
        }
    }

    fn stands<P: Platform>(&self, put: &Put<'_, '_, P>, now_us: u64) -> bool {
        let half_us = self.config.run_wait_us / 2;
        now_us.saturating_sub(put.begun_us) < half_us
            && now_us.saturating_add(half_us) < put.deadline_us
    }

    /// Takes a resent PREPARE of a [`Stage::Standing`] PUT as its first.
    #[expect(clippy::too_many_arguments)]
    #[cold]
    #[inline(never)]
    fn prepare_again<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        table: RequestId,
        session: Admitted,
        header: &Header,
        now_us: u64,
    ) {
        if let Some(put) = requests.put_mut(table)
            && let Some(Stage::Standing(attempt)) = put.stage.take()
        {
            put.stage = Some(Stage::Authority(Some(attempt)));
            self.report.class_waiters -= 1;
        }
        self.prepare(requests, serve, volume, table, session, header, now_us);
        if let Some(put) = requests.put_mut(table)
            && matches!(put.stage, Some(Stage::Standing(_)))
        {
            put.reply(serve, None, Kind::PutAuthority, None, 0);
        }
    }

    #[cold]
    #[inline(never)]
    fn oldest_waiting<C, P: Platform>(
        &self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        peer: PeerId,
    ) -> Option<RequestId> {
        if self.report.class_waiters == 0 {
            return None;
        }
        let mut from = 0;
        while let Some(rank) = next_set(&self.ranked_live, from) {
            from = rank + 1;
            let Some((table, put)) = requests.live_put(self.ranked[rank as usize]) else {
                continue;
            };
            if put.peer != peer || !matches!(put.stage, Some(Stage::Standing(_))) {
                continue;
            }
            return Some(table);
        }
        None
    }

    /// Ends the waiting upload `table` for a BEGIN of its client that needs its place. A BEGIN that found its shard's fill table full ahead of this call, and finds no record free behind it, is refused with the place given up.
    #[cold]
    #[inline(never)]
    fn yield_place<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        table: RequestId,
        now_us: u64,
    ) {
        let status = self.reserve_status(ReserveRefusal::Class(0));
        self.report.failed_other += 1;
        let ended = Some(Terminal::Failed(status));
        self.end(requests, table, ended, fill_failure(status), now_us);
    }

    /// One turn of a PUT of several extents, funded with the reservation work: a placement complete at the turn's start takes the shard hold and primes the fill; otherwise the turn places what the work funds, and a partial placement, a placement completed this turn or a busy gate waits for the next turn. A placement that finds no free run for the next extent waits until a run forms or the deadline when it already waited or the waiter count is below the cap; otherwise it ends its PUT in this turn. Another refusal ends the PUT.
    fn place<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        table: RequestId,
        now_us: u64,
    ) {
        let (tries, work, turn) = (self.tries, self.work, self.turn_number);
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        let Some(Stage::Placing(placing)) = &mut put.stage else {
            return;
        };
        if placing.waiting() && put.prepared_turn == turn {
            return;
        }
        let mut budget = WorkBudget::new(work);
        let refusal = if placing.is_complete() {
            let Some(Stage::Placing(placing)) = put.stage.take() else {
                return;
            };
            // The suffix log can move while a placement takes its turns, so the reservation asks it again ahead of
            // the shard hold, which grants the upload; a refused placement returns what it placed. The question
            // debits nothing of this turn's work: its one try of the capture mutex is a fixed allowance beside it.
            let held = match volume.storage().admits_fill_record(placing.extents()) {
                Ok(()) => placing.reserve_storage(tries, &mut budget),
                Err(error) => {
                    placing.abort();
                    Err(error)
                }
            };
            match held {
                Ok(fill) => {
                    put.stage = Some(Stage::Filling(Filling::Priming, fill));
                    self.prime(requests, serve, volume, table, now_us);
                    return;
                }
                Err(error) => error,
            }
        } else {
            let (waited, units) = (placing.waiting(), placing.wait_units());
            let placed = placing.retry(&mut budget);
            let stopped = waited && !placing.waiting();
            if stopped {
                self.report.run_waiters -= 1;
                self.unmark_waiter(table.slot(), units);
                self.deadlines.set(table.slot(), put.deadline_us);
            }
            match placed {
                Ok(_) | Err(FillReserveError::Contended) => {
                    self.report.place_waits += 1;
                    return;
                }
                Err(FillReserveError::PayloadFull) if waited => {
                    self.report.run_waits += 1;
                    self.mark_waiter(table.slot(), units);
                    return;
                }
                Err(FillReserveError::PayloadFull) => {
                    return self.start_run_wait(requests, serve, table, now_us);
                }
                Err(error) => error,
            }
        };
        let status = self.reserve_status(ReserveRefusal::Fill(refusal));
        self.fail(requests, serve, table, status, now_us);
    }

    /// After its PREPARE turn, a single-extent PUT asks the journal for room for `granted` PUTs' records and its own, where `granted` holds the grant-holding PUTs counted at the pass's first claim plus the claims the pass granted, and then uses the reservation work budget to retry a free-run claim. A refusal by the journal moves the PUT to the journal's line, and a retryable refusal of the claim keeps it in the waiting set; the PUT counts as a waiter in both until its deadline.
    fn claim<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        table: RequestId,
        granted: &mut Option<u32>,
        now_us: u64,
    ) {
        let (tries, work, turn) = (self.tries, self.work, self.turn_number);
        let due = requests.put_mut(table).is_some_and(|put| {
            put.prepared_turn != turn && matches!(put.stage, Some(Stage::Claiming(..)))
        });
        if !due {
            return;
        }
        let mut holding = 0;
        let mut short = Some(self.journal_short);
        if self.journal_asks {
            holding = *granted.get_or_insert(self.granting);
            let at = journal_word(volume.storage());
            short = journal_admits(volume.storage(), holding + 1).err();
            if let Some(cause) = short {
                if cause == SuffixShort::Room && volume.storage().room_spent() {
                    let status = self.reserve_status(ReserveRefusal::Journal(cause));
                    return self.fail(requests, serve, table, status, now_us);
                }
                self.journal_asks = false;
                (self.journal_at, self.journal_short) = (at, cause);
            }
        }
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        let Some(shape) = put.fingerprint.shape else {
            return;
        };
        let waited = std::mem::replace(&mut put.journal, short).is_some();
        if short.is_some() {
            let units = put.stage.as_ref().and_then(Stage::run_wait);
            let until_us = put.journal_until(self.config.run_wait_us);
            self.report.run_waits += 1;
            self.await_journal(table.slot(), units.unwrap_or(u64::MAX));
            self.deadlines.set(table.slot(), until_us);
            return;
        }
        if waited {
            put.wait_began_us = now_us;
            let until_us = now_us.saturating_add(self.config.run_wait_us);
            (self.deadlines).set(table.slot(), until_us.min(put.deadline_us));
        }
        let began = put.wait_began_us;
        // The PUT that has waited longest for room holds those that began behind it. One that began ahead of it is asked here.
        let rank = |slot: u32| self.rank.get(slot as usize);
        let ahead = rank(table.slot().into()) < rank(self.room_began.1);
        if let Some(Stage::Claiming(_, admitted, refusal)) = &mut put.stage
            && !ahead
            && admitted.units() >= self.room_least
        {
            let units = admitted.units();
            *refusal = self.room_refusal;
            self.report.run_waits += 1;
            self.unmark_waiter(table.slot(), units);
            self.room(table.slot(), u64::MAX, began);
            return;
        }
        if self.report.room_waiters == 0 {
            let _ = volume.storage().take_room();
        }
        let Some(Stage::Claiming(attempt, admitted, _)) = put.stage.take() else {
            return;
        };
        let units = admitted.units();
        let lengths = (
            Some(shape.metadata_len as usize),
            Some(shape.body_len as usize),
        );
        let mut budget = WorkBudget::new(work);
        match attempt.reserve_or_keep(admitted, lengths.0, lengths.1, tries, &mut budget) {
            Err((refusal, Some(attempt))) => {
                put.stage = Some(Stage::Claiming(attempt, admitted, refusal));
                match (refusal, room_bound(refusal, units)) {
                    (FillReserveError::PayloadFull, _) => {
                        self.run_waiter |= waited;
                        self.report.run_waits += 1;
                        self.mark_waiter(table.slot(), units);
                    }
                    (FillReserveError::Contended, _) => self.report.place_waits += 1,
                    (FillReserveError::ObjectSlotsFull, _)
                        if !volume.storage().awaits_certified() =>
                    {
                        let status = self.reserve_status(ReserveRefusal::Fill(refusal));
                        self.fail(requests, serve, table, status, now_us);
                    }
                    (_, Some(bound)) => {
                        let holds = self.holds(began, now_us);
                        self.report.run_waits += 1;
                        self.room_refusal = refusal;
                        self.unmark_waiter(table.slot(), units);
                        self.room(table.slot(), if holds { 0 } else { bound }, began);
                    }
                    _ => self.report.run_waits += 1,
                }
            }
            claimed => {
                self.report.run_waiters -= 1;
                self.unmark_waiter(table.slot(), units);
                match claimed {
                    Ok(fill) => {
                        *granted = Some(holding + 1);
                        self.taken_units += units;
                        put.grants = true;
                        self.granting += 1;
                        put.stage = Some(Stage::Filling(Filling::Priming, fill));
                        self.deadlines.set(table.slot(), put.deadline_us);
                        self.prime(requests, serve, volume, table, now_us);
                    }
                    Err((error, _)) => {
                        let status = self.reserve_status(ReserveRefusal::Fill(error));
                        self.fail(requests, serve, table, status, now_us);
                    }
                }
            }
        }
    }

    fn start_run_wait<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        table: RequestId,
        now_us: u64,
    ) {
        if self.report.run_waiters < self.config.run_waiters {
            self.report.run_waiters += 1;
            self.report.run_waits += 1;
            self.run_waiter = true;
            // This PUT can have begun ahead of the one that holds, and is then the first waiter.
            self.room_again |= self.held_by != NONE;
            if let Some(put) = requests.put_mut(table) {
                put.wait_began_us = now_us;
            }
            let until = now_us.saturating_add(self.config.run_wait_us);
            self.deadlines.lower(table.slot(), until);
            return;
        }
        // Taking the refused PUT's stage before `fail` ensures that `end` decrements the run-waiter count only for admitted waiters.
        if let Some(put) = requests.put_mut(table) {
            match put.stage.take() {
                Some(Stage::Placing(placing)) => placing.end(),
                Some(Stage::Claiming(attempt, ..)) => attempt.abort(),
                _ => {}
            }
        }
        self.report.run_wait_refused += 1;
        self.fail(requests, serve, table, Status::StoragePressure, now_us);
    }

    fn class_room(&self, peer: PeerId) -> Option<[bool; 2]> {
        let config = &self.config;
        if config.small_puts == 0 {
            return None;
        }
        let caps = [
            (config.small_puts, config.peer_small_puts),
            (
                config.puts - config.small_puts,
                config.peer_puts - config.peer_small_puts,
            ),
        ];
        let held = self.peer_classed.get(usize::from(peer.0)).copied();
        let held = held.unwrap_or([u32::MAX; 2]);
        Some([PutClass::Small, PutClass::Large].map(|class| {
            let (all, share) = caps[class as usize];
            self.classed[class as usize] < all && held[class as usize] < share
        }))
    }

    fn prime<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        table: RequestId,
        now_us: u64,
    ) {
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        let Some(Stage::Filling(Filling::Priming, fill)) = &put.stage else {
            return;
        };
        let units = fill.progress(volume).len_units;
        let peer = put.peer;
        let commands = self.commands(peer, volume);
        if commands == 0 {
            self.wait_for(volume, peer, Wait::Command);
            if volume.write_room() == 0 {
                self.stall(table.slot(), peer);
            }
            return;
        }
        // No READY asks for the one fragment that comes ahead of it: the receive that takes the fragment begins the
        // write set, and a page that joins a run takes no buffer of its own. With fewer free buffers than live PUTs the
        // fill takes its own here, so that a fragment held ahead waits for one no longer than its hold.
        let ahead = put.count() == 1
            && matches!(put.ahead, Ahead::Open { until_us, .. } if now_us < until_us)
            && volume.free_fill_buffers(units) >= self.live;
        let primed = match ahead {
            true => Ok((0, None)),
            false => self.receive(
                put,
                volume,
                (table.slot(), commands),
                Piece::Copied(&[], None),
            ),
        };
        match primed {
            Ok((_, wait)) => {
                if let Some(Stage::Filling(filling @ Filling::Priming, fill)) = &mut put.stage {
                    let total = put.fingerprint.manifest().total();
                    let may_lend = self.references
                        && put.class != Some(PutClass::Small)
                        && (put.ahead == Ahead::Unasked || u32::from(put.first) != FRAGMENT_LEN);
                    let lent = (may_lend.then(|| fill.lends(volume)).flatten())
                        .and_then(|first| u32::try_from(first).ok())
                        .filter(|first| (1..FRAGMENT_LEN).contains(first))
                        .filter(|&first| {
                            FragmentGeometry::cut_fragments(first, total) <= u64::from(LENT)
                        });
                    *filling = Filling::Ready;
                    if put.ahead == Ahead::Unasked
                        && let Some(first) = lent
                    {
                        put.cut(first);
                    }
                    put.lent = lent == Some(put.first());
                    put.granted = put.count().min(put.window);
                    if let Ahead::Open {
                        until_us,
                        answer_us,
                    } = put.ahead
                    {
                        let lane = &mut self.lanes[usize::from(put.lane)];
                        if now_us < until_us {
                            put.ahead = Ahead::Due;
                            if now_us < answer_us {
                                put.ahead = Ahead::Held { answer_us };
                                self.ahead_deadlines.set(table.slot(), answer_us);
                            }
                            if put.held > 0 {
                                self.ahead_ready.push(Place {
                                    table,
                                    index: 0,
                                    copied: put.writes_behind_checks(volume.may_send_ahead()),
                                });
                            }
                        } else {
                            self.report.ahead_returned += u64::from(put.held);
                            Self::shut(put, lane);
                        }
                    }
                }
                if put.consumed < put.count() && put.commands == 0 {
                    self.settle(table.slot());
                }
                put.ready_us = now_us;
                if put.count() > SHORT_FRAGMENTS && put.granted == put.count() {
                    self.body = Some(table);
                }
                self.report.begin_to_ready_us += now_us.saturating_sub(put.begun_us);
                if put.ahead.taken() {
                    put.withdraw_authority(serve);
                    self.owe_ack(table.slot());
                } else {
                    put.reply(serve, None, Kind::PutReady, None, 0);
                }
                if let Some(wait) = wait {
                    let peer = put.peer;
                    self.wait_for(volume, peer, wait);
                }
            }
            Err(
                refusal @ (ReceiveError::Budget(_)
                | ReceiveError::PoolExhausted
                | ReceiveError::TableFull
                | ReceiveError::Owed),
            ) => {
                let peer = put.peer;
                self.receive_wait(volume, peer, refusal);
            }
            Err(error) => {
                let status = self.receive_status(error);
                self.fail(requests, serve, table, status, now_us);
            }
        }
    }

    pub(super) fn keyed_by(&self, drawn: &[u8; DATA_DIGEST_LEN]) -> bool {
        bool::from(self.key.bytes.ct_eq(drawn))
    }

    #[cold]
    fn retained_after_release<C, P: Platform>(
        &mut self,
        requests: &Requests<C, Put<'_, '_, P>>,
        lease: &mut PacketLease<'m>,
    ) -> bool {
        let table = requests.table();
        for slot in 0..table.high_water() {
            if let Some(id) = table.live_id(slot)
                && let Some(Request::Put(put)) = table.get(id)
            {
                let lane = &mut self.lanes[usize::from(put.lane)];
                for at in 0..lane.ring.len() {
                    if lane.let_go(at, put.consumed, &self.key) && lease.retain_as_data().is_ok() {
                        return true;
                    }
                }
            }
        }
        false
    }

    #[inline(always)]
    pub(super) fn claim_place<'a, C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        receive: (&PacketPool<'a>, bool),
        opened: (Opened, &Header),
        received: &mut Option<(PacketLease<'m>, Received)>,
        keep: &mut Option<(Place, NicHold<'a>, PeerId)>,
        now_us: u64,
    ) -> Claim {
        let header = opened.1;
        let claim = self.claim_frame(requests, receive, opened, received, keep, now_us);
        if header.flags & PUT_AHEAD != 0 && matches!(claim, Claim::Dropped) {
            self.report.ahead_dropped += 1;
        }
        claim
    }

    #[inline(always)]
    fn claim_frame<'a, C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        (receive, ahead): (&PacketPool<'a>, bool),
        (opened, header): (Opened, &Header),
        received: &mut Option<(PacketLease<'m>, Received)>,
        keep: &mut Option<(Place, NicHold<'a>, PeerId)>,
        now_us: u64,
    ) -> Claim {
        let Some((lease, _)) = received else {
            return Claim::Dropped;
        };
        let id = RequestId::from_wire(header.request);
        let Route::Same {
            active: Some(table),
            ..
        } = requests.route(opened.peer, id, Operation::Put)
        else {
            return Claim::Dropped;
        };
        let window = self.config.window;
        let Some(put) = requests.put_mut(table) else {
            return Claim::Dropped;
        };
        if put.holds(opened.epoch, header) {
            let lane = &mut self.lanes[usize::from(put.lane)];
            let at = (header.index % window) as usize;
            let open = matches!(put.ahead, Ahead::Open { until_us, .. } if now_us < until_us);
            if open && lane.ring[at].is_some() {
                return Claim::Dropped;
            }
            if open && lease.retain_as_data().is_ok() {
                lane.keep(at, received);
                put.held += 1;
                self.report.ahead_held += 1;
                return Claim::Held;
            }
            self.report.ahead_returned += u64::from(put.held);
            Self::shut(put, lane);
            return Claim::Dropped;
        }
        if !put.takes(opened.epoch, header) {
            let unprepared = matches!(put.stage, Some(Stage::Authority(_) | Stage::Standing(_)));
            let own = put.epoch == opened.epoch && put.fingerprint.key == header.key;
            if own && unprepared && put.ahead == Ahead::Unasked {
                put.ahead = Ahead::Missed;
            }
            return Claim::Dropped;
        }
        let consumed = put.consumed;
        let lane = &mut self.lanes[usize::from(put.lane)];
        let at = (header.index % window) as usize;
        if header.index < consumed {
            return if header.index >= put.base {
                Claim::Dropped
            } else {
                Claim::Resent
            };
        }
        if lane.waiting(at, consumed).is_some() {
            return Claim::Resent;
        }
        if lane.ring[at].is_some() {
            lane.let_go(at, consumed, &self.key);
        }
        if lease.retain_as_data().is_err() && !self.retained_after_release(requests, lease) {
            return Claim::Dropped;
        }
        let Some(put) = requests.put_mut(table) else {
            return Claim::Dropped;
        };
        let place = Place {
            table,
            index: header.index,
            copied: put.writes_behind_checks(ahead),
        };
        let body = put_body_at(lease.bytes())..lease.len();
        let hold = (put.count() > 1).then(|| receive.hold_inner(lease, body).ok());
        *keep = hold.flatten().map(|hold| (place, hold, opened.peer));
        self.lanes[usize::from(put.lane)].keep(at, received);
        put.held += 1;
        #[cfg(test)]
        OFFERS.with_borrow_mut(|offers| offers.iter_mut().for_each(|offers| offers.claimed += 1));
        Claim::Claimed(place)
    }

    #[inline]
    pub(super) fn taking<C, P: Platform>(
        &self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        opened: Opened,
        header: &Header,
    ) -> Option<RequestId> {
        let id = RequestId::from_wire(header.request);
        let Route::Same {
            active: Some(table),
            ..
        } = requests.lookup(opened.peer, id, Operation::Put)
        else {
            return None;
        };
        let put = requests.put_mut(table)?;
        put.takes(opened.epoch, header).then_some(table)
    }

    /// After header-tag and session verification, `lone_place` returns a [`Place`] for an accepted single-fragment PUT with `held == 0`, `consumed == 0` and `lends() == false`. On `None`, the caller uses [`claim_place`](Self::claim_place).
    #[inline]
    pub(super) fn lone_place<C, P: Platform>(
        &self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        opened: Opened,
        header: &Header,
    ) -> Option<Place> {
        if header.count != 1 {
            return None;
        }
        let table = self.taking(requests, opened, header)?;
        let put = requests.put_mut(table)?;
        (put.held == 0 && put.consumed == 0 && !put.lends()).then_some(Place {
            table,
            index: header.index,
            copied: true,
        })
    }

    /// The caller supplies the [`Place`] that [`lone_place`](Self::lone_place) returned for the same frame. On success, `claim_lone` moves the packet into the lane and marks the place checked. Otherwise it returns `false` and leaves `received` with the caller.
    #[inline]
    pub(super) fn claim_lone<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        place: Place,
        received: &mut Option<(PacketLease<'m>, Received)>,
    ) -> bool {
        let Some((lease, _)) = received else {
            return false;
        };
        if lease.retain_as_data().is_err() && !self.retained_after_release(requests, lease) {
            return false;
        }
        let Some(put) = requests.put_mut(place.table) else {
            return false;
        };
        debug_assert!(put.held == 0 && put.consumed == 0, "the place is free");
        self.lanes[usize::from(put.lane)].keep(place.index as usize, received);
        put.held += 1;
        #[cfg(test)]
        OFFERS.with_borrow_mut(|offers| offers.iter_mut().for_each(|offers| offers.claimed += 1));
        self.pass_place(put, place);
        true
    }

    #[inline(never)]
    pub(super) fn claim_run<'a, C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        (receive, ahead): (&PacketPool<'a>, bool),
        (table, peer): (RequestId, PeerId),
        run: &mut [Option<PacketLease<'m>>],
        keep: &mut [Option<(Place, NicHold<'a>, PeerId)>],
    ) -> usize {
        let Some(put) = requests.put_mut(table) else {
            return 0;
        };
        if !matches!(put.stage, Some(Stage::Filling(Filling::Ready, _))) {
            return 0;
        }
        let first = run.first().and_then(Option::as_ref);
        let flags = first.and_then(|lease| raw_count_and_flags(lease.bytes()));
        let granted = match flags {
            Some((_, flags)) if flags & PUT_AHEAD != 0 => {
                put.granted.min(u32::from(put.ahead_most))
            }
            _ => put.granted,
        };
        let (window, open) = (self.config.window, put.consumed..granted);
        let copied = put.writes_behind_checks(ahead);
        let Lane { ring, owed, .. } = &mut self.lanes[usize::from(put.lane)];
        let mut claimed = 0;
        for (received, keep) in run.iter_mut().zip(keep) {
            let Some(lease) = received else {
                break;
            };
            let bytes = lease.bytes();
            let index = raw_index(bytes);
            let (body, at) = (put_body_at(bytes)..bytes.len(), (index % window) as usize);
            let slot = &mut ring[at];
            if !open.contains(&index) || slot.is_some() || !lease.has_data_room() {
                break;
            }
            let Ok(hold) = receive.hold_inner(lease, body) else {
                break;
            };
            let Some(mut packet) = received.take() else {
                break;
            };
            let retained = packet.retain_as_data();
            debug_assert!(retained.is_ok());
            // `keep` and `slot` are empty here. `forget` lets each write skip the drop code of a hold and a lease.
            debug_assert!(keep.is_none() && slot.is_none());
            let place = Place {
                table,
                index,
                copied,
            };
            std::mem::forget(keep.replace((place, hold, peer)));
            std::mem::forget(slot.replace(packet));
            owed[at / 64] |= 1 << (at % 64);
            claimed += 1;
        }
        put.held += claimed as u32;
        #[cfg(test)]
        OFFERS.with_borrow_mut(|offers| {
            offers
                .iter_mut()
                .for_each(|offers| offers.claimed += claimed as u64);
        });
        claimed
    }

    pub(super) fn placed<C, P: Platform>(
        &self,
        requests: &Requests<C, Put<'_, '_, P>>,
        place: Place,
    ) -> Option<(&PacketLease<'m>, PeerId)> {
        let Some(Request::Put(put)) = requests.table().get(place.table) else {
            return None;
        };
        self.placed_of(put, place).map(|held| (held, put.peer))
    }

    /// [`placed`](Self::placed) with the upload that owes the check.
    #[inline]
    pub(super) fn placed_mut<'r, 's, 'a, C, P: Platform>(
        &self,
        requests: &'r mut Requests<C, Put<'s, 'a, P>>,
        place: Place,
    ) -> Option<(&'r mut Put<'s, 'a, P>, &PacketLease<'m>)> {
        let put = requests.put_mut(place.table)?;
        let held = self.placed_of(put, place)?;
        Some((put, held))
    }

    #[inline]
    fn placed_of<P: Platform>(
        &self,
        put: &Put<'_, '_, P>,
        place: Place,
    ) -> Option<&PacketLease<'m>> {
        let lane = &self.lanes[usize::from(put.lane)];
        let at = (place.index % self.config.window) as usize;
        if !lane.owes(at) {
            return None;
        }
        let waiting = lane.ring[at]
            .as_ref()
            .filter(|held| raw_index(held.bytes()) == place.index);
        let lent = || {
            let kept = lane.kept.get(place.index as usize).and_then(Option::as_ref);
            kept.filter(|_| (put.base..put.consumed).contains(&place.index))
        };
        waiting.or_else(lent)
    }

    pub(super) fn settle_place<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        place: Place,
        checked: Result<(Admitted, &Header), Status>,
        now_us: u64,
    ) -> bool {
        let Some(put) = requests.put_mut(place.table) else {
            return false;
        };
        let taken = checked.and_then(|(session, header)| {
            let same = session.peer == put.peer
                && header.request == put.request
                && header.index == place.index;
            if same && put.takes(session.epoch, header) {
                Ok(())
            } else {
                Err(Status::IntegrityError)
            }
        });
        if let Err(status) = taken {
            if let Some(Stage::Filling(Filling::Ready, fill)) = &mut put.stage {
                fill.refuted();
            }
            self.fail(requests, serve, place.table, status, now_us);
            return false;
        }
        self.pass_place(put, place);
        true
    }

    pub(super) fn pass_place<P: Platform>(&mut self, put: &mut Put<'_, '_, P>, place: Place) {
        let window = self.config.window;
        let lane = &mut self.lanes[usize::from(put.lane)];
        let at = (place.index % window) as usize;
        lane.owed[at / 64] &= !(1 << (at % 64));
        while put.base < put.granted {
            let at = (put.base % window) as usize;
            let lent = put.base < put.consumed && !lane.owes(at);
            if !lent && lane.checked(at, put.consumed).is_none() {
                break;
            }
            put.base += 1;
            put.told = false;
        }
        #[cfg(test)]
        self.record_validated(Validation {
            key: put.fingerprint.key,
            serial: put.fingerprint.serial,
            index: place.index,
            base: put.base,
        });
    }

    /// `refuse_place` ends the claim of `place` for a frame that failed its whole check. A fragment that waits in the lane leaves its place free, and the upload goes on. A fragment the fill took marks the fill as refuted and ends the upload with `IntegrityError`.
    pub(super) fn refuse_place<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        place: Place,
        now_us: u64,
    ) {
        let window = self.config.window;
        let Some(put) = requests.put_mut(place.table) else {
            return;
        };
        let lane = &mut self.lanes[usize::from(put.lane)];
        let at = (place.index % window) as usize;
        let waits = place.index >= put.consumed
            && (lane.ring[at].as_ref()).is_some_and(|held| raw_index(held.bytes()) == place.index);
        if waits {
            lane.ring[at] = None;
            lane.owed[at / 64] &= !(1 << (at % 64));
            put.held -= 1;
            if matches!(put.ahead, Ahead::Held { .. }) {
                put.ahead = Ahead::Due;
                self.owe_ack(place.table.slot());
            }
            return;
        }
        if let Some(Stage::Filling(Filling::Ready, fill)) = &mut put.stage {
            fill.refuted();
        }
        self.fail(requests, serve, place.table, Status::IntegrityError, now_us);
    }

    pub(super) fn resent<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        (session, header): (Admitted, &Header),
        lease: PacketLease<'m>,
        now_us: u64,
    ) -> bool {
        let id = RequestId::from_wire(header.request);
        let Route::Same {
            active: Some(table),
            ..
        } = requests.route(session.peer, id, Operation::Put)
        else {
            return false;
        };
        let window = self.config.window;
        let Some(put) = requests.put_mut(table) else {
            return false;
        };
        if !put.takes(session.epoch, header) {
            return false;
        }
        let consumed = put.consumed;
        let lane = &mut self.lanes[usize::from(put.lane)];
        let at = (header.index % window) as usize;
        let spent = &mut self.resent[usize::from(session.peer.0)];
        let turn = (self.turn_number, self.share);
        let conflict = if header.index < consumed {
            if !debit_comparison(&mut self.copy, spent, turn, header) {
                return false;
            }
            #[cfg(test)]
            RESEND_COMPARISONS.with(|count| count.set(count.get() + 1));
            match lane.consumed(at, header.index) {
                Some(held) => body_of(held.bytes()) != body_of(lease.bytes()),
                None => {
                    let resent = self.key.digest(body_of(lease.bytes()));
                    !bool::from(resent.ct_eq(&lane.digests[header.index as usize]))
                }
            }
        } else if let Some(held) = lane.checked(at, consumed) {
            if !debit_comparison(&mut self.copy, spent, turn, header) {
                return false;
            }
            body_of(held.bytes()) != body_of(lease.bytes())
        } else if lane.owes(at)
            && (lane.ring[at].as_ref()).is_some_and(|held| raw_index(held.bytes()) == header.index)
        {
            // The frame authenticated whole takes the place of the frame whose check is owed.
            let place = Place {
                table,
                index: header.index,
                copied: !put.lends(),
            };
            lane.ring[at] = None;
            let mut lease = lease;
            if lease.retain_as_data().is_err() {
                lane.owed[at / 64] &= !(1 << (at % 64));
                put.held -= 1;
                return false;
            }
            lane.ring[at] = Some(lease);
            self.pass_place(put, place);
            self.wait(table.slot());
            self.owe_ack(table.slot());
            return true;
        } else {
            return false;
        };
        if conflict {
            self.fail(requests, serve, table, Status::ConflictingData, now_us);
        } else {
            put.told = false;
            self.owe_ack(table.slot());
        }
        true
    }

    fn acknowledge<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        table: RequestId,
    ) {
        let window = self.config.window;
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        let lane = &self.lanes[usize::from(put.lane)];
        let count = put.count();
        debug_assert_eq!(
            put.held as usize,
            (0..lane.ring.len())
                .filter(|at| lane.waiting(*at, put.consumed).is_some())
                .count()
        );
        let grant = (put.base + put.window.saturating_sub(put.held))
            .min(count)
            .max(put.granted);
        let mut mask = 0u64;
        // Every entry in `consumed..base` is held, so only a count above that range leaves a bit to set.
        if put.held > put.base.saturating_sub(put.consumed) {
            let mut unnamed = 0u32;
            let mut at = (put.base % window) as usize;
            for index in put.base..grant.min(put.base.saturating_add(65)) {
                let flow = 1 << (index % FLOWS);
                if index < put.consumed || lane.owes(at) {
                    unnamed |= flow;
                } else if index > put.base
                    && unnamed & flow == 0
                    && lane.checked(at, put.consumed).is_some()
                {
                    mask |= 1 << (index - put.base - 1);
                }
                at = if at + 1 == lane.ring.len() { 0 } else { at + 1 };
            }
        }
        let opens = grant > put.granted || mask != 0 || !put.told;
        if !opens && lane.owed.iter().any(|places| *places != 0) {
            return;
        }
        put.ack_refused = !serve.takes_reply(put.peer);
        if put.ack_refused {
            put.told = false;
            return self.owe_ack(table.slot());
        }
        put.granted = grant;
        put.told = true;
        put.reply(serve, None, Kind::PutAck, None, mask);
    }

    fn fail<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        table: RequestId,
        status: Status,
        now_us: u64,
    ) {
        self.refuse_with(requests, serve, table, status, fill_failure(status), now_us);
    }

    fn end_revoked<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        table: RequestId,
        now_us: u64,
    ) {
        let status = self.reserve_status(ReserveRefusal::Fill(FillReserveError::Superseded));
        self.fail(requests, serve, table, status, now_us);
    }

    /// A window that begins to rest ends the hold of the first waiter and returns no room, so the next pass asks those behind it.
    pub(super) fn window_rests(&mut self, resting: bool) {
        if resting && !self.window_resting && self.report.room_waiters != 0 {
            self.room_again = true;
        }
        self.window_resting = resting;
    }

    fn refuse_with<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        table: RequestId,
        status: Status,
        cause: Option<FillFailure>,
        now_us: u64,
    ) {
        if let Some(put) = requests.put_mut(table) {
            put.withdraw_authority(serve);
            put.reply(serve, Some(table), Kind::PutError, Some(status), 0);
        }
        match status {
            Status::TimedOut | Status::UnknownOutcome => self.report.failed_timed_out += 1,
            Status::Cancelled => self.report.cancelled += 1,
            _ => self.report.failed_other += 1,
        }
        self.end(
            requests,
            table,
            Some(Terminal::Failed(status)),
            cause,
            now_us,
        );
    }

    #[inline(always)]
    fn end<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        table: RequestId,
        terminal: Option<Terminal>,
        cause: Option<FillFailure>,
        now_us: u64,
    ) {
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        let (peer, slot) = (put.peer, RequestId::from_wire(put.request).slot());
        self.unpublished |= !matches!(terminal, Some(Terminal::Published(_)));
        self.clear_ack(table.slot());
        self.ahead_deadlines.remove(table.slot());
        self.unstall(table.slot(), peer);
        if let Some(terminal) = terminal {
            let cached = Cached {
                epoch: put.epoch,
                expires_us: put.deadline_us.max(now_us).saturating_add(self.linger_us),
                outcome: Outcome::Put(PutRow {
                    fingerprint: put.fingerprint,
                    terminal,
                }),
            };
            requests.retain(peer, slot, table, cached);
        }
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        let lane = &mut self.lanes[usize::from(put.lane)];
        let places = (put.count().max(1) as usize).min(lane.ring.len());
        let (ring, past) = lane.ring.split_at_mut(places);
        ring.iter_mut().for_each(|entry| *entry = None);
        debug_assert!(past.iter().all(Option::is_none));
        lane.owed.fill(0);
        put.held = 0;
        self.granting -= u32::from(std::mem::take(&mut put.grants));
        if std::mem::take(&mut put.recording) {
            self.report.record_waiters -= 1;
        }
        self.journal_again |= put.stage.as_ref().is_none_or(Stage::holds_grant);
        match put.stage.take() {
            Some(Stage::Authority(attempt)) => drop(attempt),
            Some(Stage::Standing(attempt)) => {
                self.report.class_waiters -= 1;
                attempt.abort();
            }
            Some(Stage::Claiming(attempt, admitted, _)) => {
                self.report.run_waiters -= 1;
                attempt.abort();
                self.unmark_waiter(table.slot(), admitted.units());
                let rank = self.rank[usize::from(table.slot())];
                if self.awaits_journal(rank) {
                    self.leave_journal(rank);
                } else if !self.waiting(table.slot()) {
                    self.leave_room();
                }
            }
            Some(Stage::Placing(placing)) => {
                self.report.run_waiters -= u32::from(placing.waiting());
                let units = placing.wait_units();
                placing.end();
                self.unmark_waiter(table.slot(), units);
            }
            Some(Stage::Filling(_, fill)) => {
                self.ended_unwritten = true;
                put.stage = Some(Stage::Draining(fill, cause));
                requests.begin_drain(table);
                self.wait(table.slot());
                return;
            }
            Some(Stage::Draining(fill, failure)) => {
                put.stage = Some(Stage::Draining(fill, failure));
                requests.begin_drain(table);
                self.wait(table.slot());
                return;
            }
            None => {}
        }
        self.release(requests, table);
    }

    #[inline(always)]
    fn release<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        table: RequestId,
    ) {
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        let (peer, slot, lane) = (put.peer, RequestId::from_wire(put.request).slot(), put.lane);
        let class = put.class;
        let lent = if put.lends() { put.count() as usize } else { 0 };
        if requests.release(table, peer, slot) {
            let (kept, past) = self.lanes[usize::from(lane)].kept.split_at_mut(lent);
            kept.iter_mut().for_each(|packet| *packet = None);
            debug_assert!(past.iter().all(Option::is_none));
            self.unpark(table.slot());
            self.unstall(table.slot(), peer);
            if let Some(class) = class {
                self.classed[class as usize] -= 1;
                self.peer_classed[usize::from(peer.0)][class as usize] -= 1;
            }
            self.free.push(lane);
            self.flip(table.slot());
            self.settle(table.slot());
            self.release_rank(table.slot());
            self.deadlines.remove(table.slot());
            self.ahead_deadlines.remove(table.slot());
            self.body = self.body.filter(|body| *body != table);
            self.live -= 1;
            self.peers[usize::from(peer.0)] -= 1;
            self.released = true;
        }
    }

    /// Whether a fill took its upload's last fragment since the last call.
    pub(super) fn take_whole(&mut self) -> bool {
        std::mem::take(&mut self.whole)
    }

    /// Whether an upload ended unpublished since the last call.
    pub(super) fn take_unpublished(&mut self) -> bool {
        std::mem::take(&mut self.unpublished)
    }

    pub(super) fn tick<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        now_us: u64,
    ) {
        while let Some(slot) = self.ahead_deadlines.pop_due(now_us) {
            self.ahead_due(requests, slot, now_us);
        }
        #[cfg(test)]
        debug_assert_eq!(
            (
                self.overdue_ahead(requests, now_us),
                self.ahead_deadlines.len() <= self.live
            ),
            (None, true)
        );
        while let Some(slot) = self.deadlines.pop_due(now_us) {
            let Some((table, put)) = requests.live_put(u32::from(slot)) else {
                continue;
            };
            if put.draining() {
                continue;
            }
            let until_us = put.journal_until(self.config.run_wait_us);
            if self.awaits_journal(self.rank[usize::from(slot)]) && now_us < until_us {
                self.deadlines.set(slot, until_us);
                continue;
            }
            let status = match &put.stage {
                // An INVALIDATE that came ahead of this turn is the earlier cause.
                Some(Stage::Claiming(..)) if put.claim_revoked() => {
                    self.reserve_status(ReserveRefusal::Fill(FillReserveError::Superseded))
                }
                Some(Stage::Filling(..)) if put.record_revoked() => {
                    self.report.failed_publish += 1;
                    publish_status(FillPublishError::Superseded)
                }
                Some(Stage::Claiming(.., refusal)) => {
                    let fill = ReserveRefusal::Fill(*refusal);
                    self.reserve_status(put.journal.map_or(fill, ReserveRefusal::Journal))
                }
                Some(stage) if stage.run_wait().is_some() => {
                    self.reserve_status(ReserveRefusal::Fill(FillReserveError::PayloadFull))
                }
                Some(Stage::Filling(Filling::Ready, _)) if put.recording => {
                    self.report.failed_publish += 1;
                    self.report.record_refused += 1;
                    let short = SuffixShort::of_stamp(self.recorded_at);
                    publish_status(FillPublishError::History(short))
                }
                Some(Stage::Filling(Filling::Ready, fill)) if fill.returned() => {
                    self.report.failed_publish += 1;
                    publish_status(FillPublishError::Contended)
                }
                _ => put.ending(Status::TimedOut),
            };
            self.fail(requests, serve, table, status, now_us);
        }
    }

    fn shut<P: Platform>(put: &mut Put<'_, '_, P>, lane: &mut Lane<'m>) {
        put.ahead = Ahead::Shut;
        lane.ring.iter_mut().for_each(|entry| *entry = None);
        lane.owed.fill(0);
        put.held = 0;
    }

    #[cfg(test)]
    fn overdue_ahead<C, P: Platform>(
        &self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        now_us: u64,
    ) -> Option<u32> {
        let mut from = 0;
        while let Some(slot) = next_set(&self.occupied, from) {
            from = slot + 1;
            let live = requests.live_put(slot).filter(|(_, put)| !put.draining());
            let ahead = live.map(|(_, put)| put.ahead);
            if let Some(Ahead::Open { until_us: at, .. } | Ahead::Held { answer_us: at }) = ahead
                && at <= now_us
            {
                return Some(slot);
            }
        }
        None
    }

    fn ahead_due<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        slot: u16,
        now_us: u64,
    ) {
        let Some((_, put)) = requests.live_put(u32::from(slot)) else {
            return;
        };
        let (Ahead::Open {
            until_us: bound_us, ..
        }
        | Ahead::Held {
            answer_us: bound_us,
        }) = put.ahead
        else {
            return;
        };
        debug_assert!(bound_us <= now_us, "an entry stands at its upload's bound");
        if put.ahead.taken() {
            put.ahead = Ahead::Due;
            self.owe_ack(slot);
            return;
        }
        self.report.ahead_returned += u64::from(put.held);
        Self::shut(put, &mut self.lanes[usize::from(put.lane)]);
    }

    #[inline]
    pub(super) fn progress<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        receive: &PacketPool<'a>,
        coverage: Option<&Fencing>,
        now_us: u64,
    ) {
        self.progress_owed = self.live != 0;
        self.wake(volume);
        if self.report.record_waiters != 0 {
            let storage = volume.storage();
            let moved = storage.suffix_room() != self.recorded_at;
            if moved || storage.is_closed() || volume.is_lost() {
                self.record(requests, serve, volume, coverage, now_us);
            }
        }
        if self.report.run_waiters != 0
            && let Some(closed) = volume.storage().closed_to_fills()
        {
            self.end_closed_waiters(requests, serve, closed, now_us);
        }
        let waiters = self.report.run_waiters + self.report.record_waiters;
        if std::mem::take(&mut self.revoked) && waiters != 0 {
            self.end_revoked_waiters(requests, serve, now_us);
        }
        let waits = self.report.room_waiters != 0;
        if waits != self.fills {
            self.fills = waits;
            volume.storage().fills_wait(waits);
        }
        if waits && self.held_by != NONE && !self.is_marked(self.held_by) {
            self.room_again = true;
        }
        let woken = waits && (std::mem::take(&mut self.room_again) || volume.storage().take_room());
        let stalled_due = self.stalled != 0 && volume.write_room() != 0;
        self.journal_asks = self.journal_waiters == 0 || self.journal_moved(volume.storage());
        let asked = self.journal_waiters != 0 && self.journal_asks;
        if self.pending != 0 || woken || stalled_due || asked {
            let woken = (woken, asked);
            self.progress_pending(requests, serve, volume, receive, coverage, (now_us, woken));
        }
        if self.stalled != 0 {
            self.serve_stalled(volume);
        }
    }

    #[inline(never)]
    fn record<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        coverage: Option<&Fencing>,
        now_us: u64,
    ) {
        let held = (self.next_rank as usize).div_ceil(u64::BITS as usize);
        let mut from = 0;
        while let Some(rank) = next_set(&self.ranked_live[..held], from) {
            from = rank + 1;
            let slot = self.ranked[rank as usize];
            if !self.is_parked(slot as u16) {
                continue;
            }
            let Some((table, put)) = requests.live_put(slot) else {
                continue;
            };
            #[cfg(test)]
            PROGRESS_VISITS.with(|total| total.set(total.get() + 1));
            if !put.recording {
                continue;
            }
            self.publish(requests, serve, volume, table, coverage, (true, now_us));
            if (requests.live_put(slot)).is_some_and(|(_, put)| put.recording) {
                break;
            }
        }
    }

    /// Out-of-line visits keep the hot path in [`progress`](Self::progress) small.
    #[inline(never)]
    fn progress_pending<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        receive: &PacketPool<'a>,
        coverage: Option<&Fencing>,
        (now_us, (woken, asked)): (u64, (bool, bool)),
    ) {
        self.refresh_wait_floor(requests);
        let storage = volume.storage();
        let all_marked = (self.marked_waiters.iter())
            .zip(self.waiting.iter())
            .all(|(marked, waiting)| marked == waiting);
        let stalled_due = self.stalled != 0 && volume.write_room() != 0;
        let idle = !woken && !asked && !stalled_due;
        if idle && all_marked && storage.proves_no_run(self.wait_floor) {
            #[cfg(test)]
            {
                let pending = self.pending as usize;
                PROGRESS_VISITS.with(|total| total.set(total.get() + pending));
                PROVEN_RUN_WAITS.with(|total| total.set(total.get() + pending));
            }
            self.report.run_waits += u64::from(self.pending);
            return;
        }
        // Whether the serving token admits fills at the owner's latest deadline sample, read once for the pass when a fully submitted upload asks.
        let mut admitted = None;
        // Whether the pass's first run waiter, in rank order, holds the later run waiters: it has waited at least `run_wait_us / 2` microseconds and `window_resting` is false. While it holds, the pass skips the claims and placements of every later run waiter. `None` until the pass visits a run waiter.
        let mut first_holds = None;
        // The slot of that first run waiter and the count of run waiters ahead of its visit. Where the visit lowers the count, that one waits no longer and the next one is the first.
        let mut first = (NONE, 0);
        let mut granted = None;
        if woken {
            self.room_least = u64::MAX;
            self.room_began = (u64::MAX, NONE);
            self.held_by = NONE;
        } else if self.report.room_waiters != 0 && self.holds(self.room_began.0, now_us) {
            self.room_least = 0;
        }
        let ranked = self.next_rank;
        let held = (ranked as usize).div_ceil(u64::BITS as usize);
        let mut from = 0;
        while let Some(rank) = self.next_visit(volume, held, (from, woken)) {
            from = rank + 1;
            let slot = self.ranked[rank as usize];
            if self.awaits_journal(rank) {
                if !self.journal_asks {
                    continue;
                }
                if first_holds == Some(true) || self.grants == 0 {
                    (self.journal_asks, self.journal_again) = (false, true);
                    continue;
                }
                #[cfg(test)]
                PROGRESS_VISITS.with(|total| total.set(total.get() + 1));
                self.leave_journal(rank);
                self.wait(slot as u16);
            } else if woken && !self.waiting(slot as u16) {
                #[cfg(test)]
                PROGRESS_VISITS.with(|total| total.set(total.get() + 1));
                let claim = requests
                    .live_put(slot)
                    .and_then(|(_, put)| match &put.stage {
                        Some(Stage::Claiming(_, admitted, _)) => {
                            Some((admitted.units(), put.wait_began_us))
                        }
                        _ => None,
                    });
                let Some((units, began)) = claim else {
                    continue;
                };
                // At a bound of zero a PUT that waits for room holds this one. The pass asks it nothing and still takes the time of its wait.
                if first_holds == Some(true) && self.room_least != 0 {
                    self.held_by = first.0;
                }
                if first_holds == Some(true) || units >= self.room_least {
                    self.room_began = self.room_began.min((began, slot));
                    continue;
                }
                self.report.room_waiters -= 1;
                self.wait(slot as u16);
            } else {
                #[cfg(test)]
                PROGRESS_VISITS.with(|total| total.set(total.get() + 1));
            }
            debug_assert!(
                self.waiting(slot as u16),
                "rank {rank} names a waiting slot"
            );
            if self.is_marked(slot) {
                let proven = match first_holds {
                    Some(true) => None,
                    Some(false) => Some(storage.proves_no_run(self.wait_floor)),
                    None => {
                        let read = requests.live_put(slot).map(|(_, put)| {
                            let units = put.stage.as_ref().and_then(Stage::run_wait);
                            (put.wait_began_us, units)
                        });
                        let units = read.and_then(|read| read.1).unwrap_or(self.wait_floor);
                        let proven = storage.proves_no_run(units);
                        if proven && let Some((began, _)) = read {
                            first_holds = Some(self.holds(began, now_us));
                            first = (slot, self.report.run_waiters);
                        }
                        Some(proven)
                    }
                };
                if proven != Some(false) {
                    #[cfg(test)]
                    if proven.is_some() {
                        PROVEN_RUN_WAITS.with(|total| total.set(total.get() + 1));
                    }
                    self.report.run_waits += 1;
                    continue;
                }
            }
            let Some((table, put)) = requests.live_put(slot) else {
                continue;
            };
            let peer = put.peer;
            self.unstall(slot as u16, peer);
            self.observe(put, volume);
            if put
                .stage
                .as_ref()
                .is_some_and(|stage| stage.run_wait().is_some())
            {
                match first_holds {
                    Some(true) => {
                        self.report.run_waits += 1;
                        continue;
                    }
                    Some(false) => {}
                    None if put.journal.is_some() => {}
                    None => {
                        first_holds = Some(self.holds(put.wait_began_us, now_us));
                        first = (slot, self.report.run_waiters);
                    }
                }
            }
            match &put.stage {
                // A grant costs the turn a reservation and, for a fragment sent ahead, its check and its write. A pass that granted every waiter of a full table would keep the next receive batch waiting for all of them.
                Some(
                    stage @ (Stage::Placing(_)
                    | Stage::Claiming(..)
                    | Stage::Filling(Filling::Priming, _)),
                ) => {
                    if self.grants == 0 {
                        continue;
                    }
                    let reserved = matches!(stage, Stage::Filling(Filling::Priming, _));
                    match stage {
                        Stage::Placing(_) => self.place(requests, serve, volume, table, now_us),
                        Stage::Claiming(..) => {
                            self.claim(requests, serve, volume, table, &mut granted, now_us);
                        }
                        _ => self.prime(requests, serve, volume, table, now_us),
                    }
                    let grants = u32::from(self.was_granted(requests, table, reserved));
                    self.grants -= grants;
                    if first.0 == slot && self.report.run_waiters < first.1 {
                        first_holds = None;
                    }
                    #[cfg(test)]
                    GRANTED.with(|total| total.set(total.get() + grants));
                }
                Some(Stage::Filling(Filling::Ready, fill)) if put.consumed == put.count() => {
                    // A fill whose every unit is submitted changes only when one of its commands ends, or fails when its token stops admitting fills. Every live upload's write set carries the serving token, because a token change retires every upload before this pass, so the token's admission answers for each of them.
                    if put.quiet != 0
                        && put.quiet == put.commands
                        && *admitted.get_or_insert_with(|| {
                            volume
                                .admit_authority_at_sample(
                                    crate::failover::serving::Operation::Fill,
                                    volume.serving_token(),
                                )
                                .is_ok()
                        })
                    {
                        if fill.tag_writes(volume, slot) {
                            self.park(slot as u16);
                        }
                        continue;
                    }
                    #[cfg(test)]
                    FILL_READS.with(|total| total.set(total.get() + 1));
                    let progress = fill.progress(volume);
                    put.quiet = 0;
                    if progress.failed {
                        // A set whose run a flush ended unwritten answers the cause the flush saved, as a refused receive answers it. A failed terminal and a token refused at a terminal answer `DeviceError`.
                        let status = (fill.flush_refusal(volume))
                            .map_or(Status::DeviceError, receive_status);
                        self.fail(requests, serve, table, status, now_us);
                    } else if progress.is_ready() {
                        // An upload whose writes ended while `checked` is false stays in the waiting set. [`publish_ended`](Self::publish_ended) publishes it in the turn whose [`count`](Self::count) counts its last fragment.
                        if put.checked() {
                            self.publish(requests, serve, volume, table, coverage, (false, now_us));
                        }
                    } else if progress.submitted_units < progress.len_units {
                        if fill.is_bound() {
                            self.publish(requests, serve, volume, table, coverage, (false, now_us));
                        } else {
                            // A staged segment waits for its submit.
                            self.consume(requests, serve, volume, receive, table, now_us);
                        }
                    } else {
                        put.quiet = progress.outstanding_commands;
                        if fill.tag_writes(volume, slot) {
                            self.park(slot as u16);
                        }
                    }
                }
                Some(Stage::Filling(Filling::Ready, _)) => {
                    self.consume(requests, serve, volume, receive, table, now_us);
                    self.idle(requests, table);
                }
                Some(Stage::Draining(..)) if put.commands == 0 => {
                    if let Some(Stage::Draining(fill, failure)) = put.stage.take() {
                        self.departed.push((fill.shard(), fill.serial()));
                        match failure {
                            Some(failure) => fill.fail(failure),
                            None => fill.abort(),
                        }
                        self.release(requests, table);
                    }
                }
                _ => {}
            }
        }
        debug_assert_eq!(self.next_rank, ranked, "a progress pass admits no PUT");
        self.room_again &= self.room_least != 0 && self.report.room_waiters != 0;
        #[cfg(test)]
        debug_assert!(self.check_admission_order().is_ok());
        #[cfg(test)]
        debug_assert_eq!(self.check_holding(requests), Ok(()));
    }

    /// Whether the pass's visit granted the upload at `table`: it reserved the upload's storage, or readied one that was `reserved` already and waited for a write command.
    fn was_granted<C, P: Platform>(
        &self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        table: RequestId,
        reserved: bool,
    ) -> bool {
        requests.put_mut(table).is_some_and(|put| match put.stage {
            Some(Stage::Filling(Filling::Ready, _)) => true,
            Some(Stage::Filling(Filling::Priming, _)) => !reserved,
            _ => false,
        })
    }

    /// `fail_refused` fails each live, ready PUT whose write set holds a saved flush refusal, with `receive_status(refusal)`. The live-rank scan includes ready PUTs that have left the waiting set but still expect fragments.
    pub(super) fn fail_refused<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &Volume<'s, 'a, P, D>,
        now_us: u64,
    ) {
        #[cfg(test)]
        REFUSED_WALKS.with(|total| total.set(total.get() + 1));
        let held = (self.next_rank as usize).div_ceil(u64::BITS as usize);
        let mut from = 0;
        while let Some(rank) = next_set(&self.ranked_live[..held], from) {
            from = rank + 1;
            let slot = self.ranked[rank as usize];
            let Some((table, put)) = requests.live_put(slot) else {
                continue;
            };
            let Some(Stage::Filling(Filling::Ready, fill)) = &put.stage else {
                continue;
            };
            let Some(refusal) = fill.flush_refusal(volume) else {
                continue;
            };
            self.observe(put, volume);
            self.fail(requests, serve, table, receive_status(refusal), now_us);
        }
    }

    /// Settles a primed upload that now waits only on its peer: nothing held, no segment staged by a refused submit, no writes in flight, and fragments still to come.
    fn idle<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        table: RequestId,
    ) {
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        if matches!(put.stage, Some(Stage::Filling(Filling::Ready, _)))
            && !put.staged
            && put.held == 0
            && put.commands == 0
            && put.consumed < put.count()
        {
            self.settle(table.slot());
        }
    }

    fn observe<P: Platform, D: Disk>(
        &mut self,
        put: &mut Put<'_, '_, P>,
        volume: &Volume<'_, '_, P, D>,
    ) {
        let Some(Stage::Filling(_, fill) | Stage::Draining(fill, _)) = &put.stage else {
            return;
        };
        put.commands = fill.outstanding_commands(volume);
    }

    /// Write commands a PUT of `peer` may submit now: the commands the volume admits, within the turn's budget and, in a turn that lends nothing, within what remains of the peer's share.
    fn commands<P: Platform, D: Disk>(&self, peer: PeerId, volume: &Volume<'_, '_, P, D>) -> usize {
        let free = self.free_commands(volume);
        let within = if self.lending {
            free
        } else {
            free.min(self.below_share(peer, volume))
        };
        within.min(self.turn.operations_remaining() as u64) as usize
    }

    /// [`Volume::write_room`] counts additional writes across all PUTs before the turn budget and peer share apply. The WRITE-ROOM limit includes the write share and unclaimed metadata slots for every kind. For `ebs` (`ReadShare::Lent`), the limit also includes lent read slots; `nvme` and `hdd` keep their read slots (`ReadShare::Kept`). `write_room` returns zero when `write_held` reaches or exceeds the limit. The device can refuse a submission even when room remains. The count stays within [`Volume::turn_write_room`], so the fills of a turn whose flushes submit runs opened before it take what its allowance has left.
    fn free_commands<P: Platform, D: Disk>(&self, volume: &Volume<'_, '_, P, D>) -> u64 {
        u64::from(volume.write_room().min(volume.turn_write_room()))
    }

    /// Commands `peer` may still take within its share.
    fn below_share<P: Platform, D: Disk>(
        &self,
        peer: PeerId,
        volume: &Volume<'_, '_, P, D>,
    ) -> u64 {
        self.peer_share()
            .saturating_sub(u64::from(volume.writes_of(peer.0)))
    }

    /// Each peer's share of the write cap: the cap divided by the peer count, rounded down.
    pub(super) fn peer_share(&self) -> u64 {
        self.write_cap / self.peers.len().max(1) as u64
    }

    /// Notes a PUT of `peer` that has a write to submit, or an object to prime, and finds no command it may take: the volume admits none, the turn's budget is spent, or the turn lends nothing and the peer holds its share. A peer below its share makes the next turn lend nothing. The note stands for the rest of the turn, whatever the PUT does after it, because [`begin_turn`](Self::begin_turn) alone clears it: a submit the same turn accepts on a retry, or a PUT the same turn ends, leaves the next turn lending nothing.
    fn wait_for<P: Platform, D: Disk>(
        &mut self,
        volume: &Volume<'_, '_, P, D>,
        peer: PeerId,
        wait: Wait,
    ) {
        let below = self.below_share(peer, volume) > 0;
        self.short |= below;
        self.awaits_command |= below && wait == Wait::Command;
    }

    fn receive_wait<P: Platform, D: Disk>(
        &mut self,
        volume: &Volume<'_, '_, P, D>,
        peer: PeerId,
        refusal: ReceiveError,
    ) {
        let wait = match refusal {
            ReceiveError::Owed => return,
            ReceiveError::PoolExhausted => Wait::Buffer,
            _ => Wait::Command,
        };
        self.wait_for(volume, peer, wait);
    }

    fn funded<T>(&mut self, commands: usize, run: impl FnOnce(&mut WorkBudget) -> T) -> T {
        let mut call = WorkBudget::with_io(0, commands, self.turn.bytes_remaining());
        let result = run(&mut call);
        self.report.write_commands += call.operations_used() as u64;
        self.turn = WorkBudget::with_io(
            0,
            self.turn.operations_remaining() - call.operations_used(),
            self.turn.bytes_remaining() - call.bytes_used(),
        );
        result
    }

    /// If `fill.receive` unwinds, [`Lent`] clears `put.stage` and drops its fill.
    ///
    /// Returns the bytes taken and the PUT's wait, if any: [`Wait::Command`] when the fill accepted the bytes and reports a refused submit, so a segment waits staged, and [`Wait::Buffer`] when the fill took fewer bytes than offered and the call submitted no write command. The caller passes the wait to [`wait_for`](Self::wait_for) after releasing the borrow of `put`.
    ///
    /// # Panics
    ///
    /// When `put` is in neither its priming nor its ready stage; [`prime`](Self::prime) and [`consume`](Self::consume), the only callers, matched it in one.
    fn receive<'s, 'a, P: Platform, D: Disk>(
        &mut self,
        put: &mut Put<'s, 'a, P>,
        volume: &mut Volume<'s, 'a, P, D>,
        (slot, commands): (u16, usize),
        piece: Piece<'_, 'm, 'a>,
    ) -> Result<(usize, Option<Wait>), ReceiveError> {
        let lent = Lent(&mut put.stage);
        let Some(Stage::Filling(_, fill)) = &mut *lent.0 else {
            unreachable!("prime and consume receive only into a priming or ready fill");
        };
        let written = self.report.write_commands;
        let kept = volume.counters().writes_kept_back;
        let joined = volume.joined_segments();
        let offered = piece.len();
        let result = self.funded(commands, |call| match piece {
            Piece::Copied(bytes, Some(part)) => fill.receive_verified(volume, bytes, part, call),
            Piece::Copied(bytes, None) => fill.receive(volume, bytes, call),
            Piece::Offered(mut pieces, taken) => match fill.lend_offer(volume, &mut pieces, call) {
                Ok(count) => {
                    *taken = count;
                    #[cfg(test)]
                    OFFERED_PIECES.with_borrow_mut(|offers| {
                        offers.iter_mut().for_each(|offers| offers.push(count))
                    });
                    Ok(0)
                }
                Err((count, _, refusal)) => {
                    *taken = count;
                    Err(refusal)
                }
            },
            Piece::Lent(hold, checksum) => match fill.lend(volume, hold, checksum, call) {
                Ok(()) => Ok(offered),
                Err((_, refusal)) => Err(refusal),
            },
        });
        let kept = volume.counters().writes_kept_back - kept;
        let joined = volume.joined_segments().saturating_sub(joined) as usize;
        if joined != 0 {
            self.turn = WorkBudget::with_io(
                0,
                self.turn.operations_remaining().saturating_add(joined),
                self.turn.bytes_remaining(),
            );
        }
        let waits = matches!(
            result,
            Err(ReceiveError::Budget(_) | ReceiveError::PoolExhausted | ReceiveError::TableFull)
        );
        self.report.order_waits += kept;
        self.report.receive_waits += u64::from(waits && kept == 0);
        if fill.holds_places(volume) {
            self.pair_peer = Some(put.peer);
        }
        let submit_refused = result.is_ok() && fill.submit_refused();
        let refused = submit_refused;
        let starved = !refused
            && self.report.write_commands == written
            && result.as_ref().is_ok_and(|&taken| taken < offered);
        self.report.write_commands = self.report.write_commands.saturating_sub(kept);
        put.staged = submit_refused
            || (put.staged
                && matches!(
                    result,
                    Err(ReceiveError::Budget(_)
                        | ReceiveError::PoolExhausted
                        | ReceiveError::TableFull
                        | ReceiveError::Owed)
                ));
        std::mem::forget(lent);
        self.observe(put, volume);
        if put.commands != 0
            && let Some(Stage::Filling(_, fill)) = &put.stage
        {
            fill.tag_writes(volume, u32::from(slot));
        }
        let wait = if refused {
            Some(Wait::Command)
        } else if starved {
            Some(Wait::Buffer)
        } else {
            None
        };
        result.map(|taken| (taken, wait))
    }

    fn consume<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        receive: &PacketPool<'a>,
        table: RequestId,
        now_us: u64,
    ) {
        let window = self.config.window;
        let mut moved = false;
        loop {
            let Some(put) = requests.put_mut(table) else {
                return;
            };
            let Some(Stage::Filling(Filling::Ready, _)) = &put.stage else {
                return;
            };
            let at = (put.consumed % window) as usize;
            let lane = usize::from(put.lane);
            let ahead = put.lends()
                && self.lanes[lane].ring[at]
                    .as_ref()
                    .is_some_and(|held| raw_index(held.bytes()) == put.consumed);
            // No fragment stands to take, and no segment waits for its command.
            if put.consumed >= put.base && !ahead && !put.staged && put.consumed != put.count() {
                break;
            }
            let peer = put.peer;
            let commands = self.commands(peer, volume);
            let Some(Stage::Filling(Filling::Ready, fill)) = &put.stage else {
                return;
            };
            let commands = match commands {
                1 if fill.writes_a_pair(volume) => {
                    let open = self.free_commands(volume).min(2) as usize;
                    open.min(self.turn.operations_remaining())
                }
                commands => commands,
            };
            if commands == 0 {
                let held = put.consumed < put.base || ahead;
                if held {
                    self.report.command_waits += 1;
                }
                if held || put.staged || (put.consumed == put.count() && fill.holds_staged(volume))
                {
                    let takes = self.lending || self.below_share(put.peer, volume) > 0;
                    if takes && put.consumed + put.held == put.count() {
                        fill.hold_places(volume);
                        if fill.holds_places(volume) {
                            self.pair_peer = Some(put.peer);
                        }
                    }
                    let peer = put.peer;
                    self.wait_for(volume, peer, Wait::Command);
                    if volume.write_room() == 0 {
                        self.stall(table.slot(), peer);
                        if let Some(put) = requests.put_mut(table)
                            && let Some(Stage::Filling(Filling::Ready, fill)) = &put.stage
                        {
                            fill.tag_writes(volume, u32::from(table.slot()));
                        }
                    }
                }
                break;
            }
            if ahead && put.consumed > 0 {
                let (index, count) = (put.consumed, put.count());
                // The lane lends its ring to the offer, and the packets stay in their places until the fill took them.
                let mut ring = std::mem::take(&mut self.lanes[lane].ring);
                let place = |fragment: u32| (fragment % window) as usize;
                let holds = |fragment: u32| {
                    let held = ring[place(fragment)].as_ref();
                    held.is_some_and(|held| raw_index(held.bytes()) == fragment)
                };
                let most = count.min(index.saturating_add(RUN as u32));
                let end = (index + 1..most).find(|&next| !holds(next)).unwrap_or(most);
                let mut taken = 0;
                let result = {
                    let pieces = Offer {
                        receive,
                        ring: &mut ring,
                        at,
                        left: end - index,
                    };
                    let offer = Piece::Offered(pieces, &mut taken);
                    self.receive(put, volume, (table.slot(), commands), offer)
                };
                let held = &mut self.lanes[lane];
                for fragment in index..index + taken as u32 {
                    held.kept[fragment as usize] = ring[place(fragment)].take();
                }
                held.ring = ring;
                put.held -= taken as u32;
                put.consumed += taken as u32;
                moved |= taken > 0;
                if taken > 0 && !count_lent(put, &self.lanes[lane]) {
                    return self.refute(requests, serve, table, now_us);
                }
                match result {
                    Ok((_, wait)) => {
                        if let Some(wait) = wait {
                            let peer = put.peer;
                            self.wait_for(volume, peer, wait);
                        }
                        continue;
                    }
                    Err(
                        refusal @ (ReceiveError::Budget(_)
                        | ReceiveError::PoolExhausted
                        | ReceiveError::TableFull),
                    ) => {
                        let peer = put.peer;
                        self.receive_wait(volume, peer, refusal);
                        break;
                    }
                    Err(ReceiveError::Owed) => break,
                    Err(error) => {
                        let status = self.receive_status(error);
                        return self.fail(requests, serve, table, status, now_us);
                    }
                }
            }
            let held = if put.consumed < put.base || ahead {
                self.lanes[lane].ring[at].take()
            } else {
                None
            };
            let Some(mut held) = held else {
                // A segment a refused submit left staged is retried before the next fragment arrives, so the PUT does not wait on its client for a write it holds.
                if (put.staged || put.consumed == put.count()) && fill.holds_staged(volume) {
                    match self.receive(
                        put,
                        volume,
                        (table.slot(), commands),
                        Piece::Copied(&[], None),
                    ) {
                        Ok((_, wait)) => {
                            if let Some(wait) = wait {
                                let peer = put.peer;
                                self.wait_for(volume, peer, wait);
                            }
                        }
                        Err(
                            refusal @ (ReceiveError::Budget(_)
                            | ReceiveError::PoolExhausted
                            | ReceiveError::TableFull),
                        ) => {
                            let peer = put.peer;
                            self.receive_wait(volume, peer, refusal);
                        }
                        Err(ReceiveError::Owed) => {}
                        Err(error) => {
                            let status = self.receive_status(error);
                            return self.fail(requests, serve, table, status, now_us);
                        }
                    }
                }
                break;
            };
            let body_at = put_body_at(held.bytes());
            let len = held.len() - body_at;
            let (lends, index) = (put.lends(), put.consumed);
            // The fill copies the first lent fragment and reads subsequent lent fragments in place.
            let charged = if lends && index > 0 {
                0
            } else {
                len - put.offset as usize
            };
            let room = self.copy.bytes_remaining().min(charged);
            let short = if lends { room < charged } else { room == 0 };
            let result = if short {
                Ok((0, None))
            } else if lends {
                let checksum = raw_body_crc(held.bytes());
                let front = (body_at - HEADER_LEN - HEADER_TAG_LEN) as u32;
                // SAFETY: The `held.bytes()` borrow used by `raw_body_crc` ends before `hold_edged`.
                let piece = unsafe { receive.hold_edged(&mut held, body_at..body_at + len, front) };
                let piece = piece.expect("a packet the lane holds takes a reference");
                self.receive(
                    put,
                    volume,
                    (table.slot(), commands),
                    Piece::Lent(piece, checksum),
                )
            } else {
                let rest = &held.bytes()[body_at + put.offset as usize..][..room];
                let part = Part {
                    checksum: raw_body_crc(held.bytes()),
                    taken: put.offset as usize,
                    behind: charged - room,
                };
                self.receive(
                    put,
                    volume,
                    (table.slot(), commands),
                    Piece::Copied(rest, Some(part)),
                )
            };
            match result {
                Ok((taken, wait)) if put.offset as usize + taken == len => {
                    let copied = self
                        .copy
                        .debit_command(WorkKind::Update, 0, taken.min(charged));
                    debug_assert!(copied.is_ok());
                    put.held -= 1;
                    put.consumed += 1;
                    put.offset = 0;
                    moved = true;
                    if lends {
                        self.lanes[lane].kept[index as usize] = Some(held);
                        if !count_lent(put, &self.lanes[lane]) {
                            return self.refute(requests, serve, table, now_us);
                        }
                    } else {
                        self.lanes[lane].ring[at] = Some(held);
                    }
                    if let Some(wait) = wait {
                        let peer = put.peer;
                        self.wait_for(volume, peer, wait);
                    }
                }
                Ok((taken, wait)) => {
                    let copied = self.copy.debit_command(WorkKind::Update, 0, taken);
                    debug_assert!(copied.is_ok());
                    put.offset += taken as u32;
                    self.lanes[lane].ring[at] = Some(held);
                    if let Some(wait) = wait {
                        let peer = put.peer;
                        self.wait_for(volume, peer, wait);
                    }
                    break;
                }
                Err(
                    refusal @ (ReceiveError::Budget(_)
                    | ReceiveError::PoolExhausted
                    | ReceiveError::TableFull),
                ) => {
                    let peer = put.peer;
                    self.receive_wait(volume, peer, refusal);
                    self.lanes[lane].ring[at] = Some(held);
                    break;
                }
                Err(ReceiveError::Owed) => {
                    self.lanes[lane].ring[at] = Some(held);
                    break;
                }
                Err(error) => {
                    self.lanes[lane].ring[at] = Some(held);
                    let status = self.receive_status(error);
                    return self.fail(requests, serve, table, status, now_us);
                }
            }
        }
        if moved && let Some(put) = requests.put_mut(table) {
            self.whole |= put.consumed == put.count();
            if put.base < put.count() {
                self.owe_ack(table.slot());
            }
        }
    }

    fn refute<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        table: RequestId,
        now_us: u64,
    ) {
        if let Some(put) = requests.put_mut(table)
            && let Some(Stage::Filling(Filling::Ready, fill)) = &mut put.stage
        {
            fill.refuted();
        }
        self.report.failed_receive += 1;
        self.fail(requests, serve, table, Status::IntegrityError, now_us);
    }

    /// A missing PUT at `table` satisfies the grant check.
    pub(super) fn holds_granted<C, P: Platform>(
        &self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        table: RequestId,
    ) -> bool {
        (requests.put_mut(table)).is_none_or(|put| put.consumed + put.held >= put.granted)
    }

    pub(super) fn offer<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        receive: &PacketPool<'a>,
        table: RequestId,
        now_us: u64,
    ) {
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        if !put.lends() || !matches!(put.stage, Some(Stage::Filling(Filling::Ready, _))) {
            return;
        }
        #[cfg(test)]
        OFFERS.with_borrow_mut(|offers| {
            if let Some(offers) = offers {
                offers.offered.push((put.peer.0, offers.claimed));
            }
        });
        self.observe(put, volume);
        self.consume(requests, serve, volume, receive, table, now_us);
        self.idle(requests, table);
    }

    pub(super) fn offer_ahead<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        receive: &PacketPool<'a>,
        table: RequestId,
        now_us: u64,
    ) {
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        if !put.ahead.taken() || !matches!(put.stage, Some(Stage::Filling(Filling::Ready, _))) {
            return;
        }
        self.observe(put, volume);
        self.consume(requests, serve, volume, receive, table, now_us);
        self.idle(requests, table);
    }

    /// `count` puts a ready upload whose fragments passed into the waiting set and owes its ACK. For a lending upload, `count` ends the upload with `IntegrityError` if `count_lent` returns `false`. It calls [`offer`](Self::offer) only when `counted` changes and reaches `consumed`.
    pub(super) fn count<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        receive: &PacketPool<'a>,
        table: RequestId,
        now_us: u64,
    ) {
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        if !matches!(put.stage, Some(Stage::Filling(Filling::Ready, _))) {
            return;
        }
        self.wait(table.slot());
        self.owe_ack(table.slot());
        if !put.lends() {
            self.checked_ahead |= put.ahead.taken();
            return;
        }
        let before = put.counted;
        if !count_lent(put, &self.lanes[usize::from(put.lane)]) {
            return self.refute(requests, serve, table, now_us);
        }
        if put.counted != before && put.counted == put.consumed {
            if put.counted == put.count() {
                self.counted_whole = true;
                self.note_ended(table.slot());
            }
            self.offer(requests, serve, volume, receive, table, now_us);
        }
    }

    /// Whether a fragment passed its check since the last call of [`take_checked`](Self::take_checked).
    #[inline(always)]
    pub(super) fn has_checked(&self) -> bool {
        self.checked_ahead
    }

    /// `take_checked` consumes checked fragments in waiting-rank order. A PUT in `Claiming`, `Placing`, or `Filling::Priming` ends the scan before any higher rank.
    pub(super) fn take_checked<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        receive: &PacketPool<'a>,
        now_us: u64,
    ) {
        if !std::mem::take(&mut self.checked_ahead) || self.stalled != 0 {
            return;
        }
        let held = (self.next_rank as usize).div_ceil(u64::BITS as usize);
        let mut from = 0;
        while let Some(rank) = next_set(&self.ranked_waiting[..held], from) {
            from = rank + 1;
            let Some((table, put)) = requests.live_put(self.ranked[rank as usize]) else {
                continue;
            };
            match &put.stage {
                Some(Stage::Filling(Filling::Ready, _))
                    if put.consumed < put.base || put.staged =>
                {
                    self.observe(put, volume);
                    self.consume(requests, serve, volume, receive, table, now_us);
                    self.idle(requests, table);
                }
                Some(
                    Stage::Claiming(..) | Stage::Placing(_) | Stage::Filling(Filling::Priming, _),
                ) => return,
                _ => {}
            }
        }
    }

    /// Calls with a waiting PUT consume both progress signals and return `true` if either is set: [`Volume::write_ends`] differs from `ends_seen`, or [`count`](Self::count) counted a final fragment. Calls with `pending == 0` return `false` and preserve both signals.
    #[inline]
    pub(super) fn ends_pending<P: Platform, D: Disk>(
        &mut self,
        volume: &mut Volume<'_, '_, P, D>,
    ) -> bool {
        let ends = volume.write_ends();
        if ends != self.ends_seen {
            self.wake(volume);
        }
        if self.pending == 0 {
            return false;
        }
        let moved = ends != self.ends_seen || self.counted_whole;
        self.ends_seen = ends;
        self.counted_whole = false;
        moved
    }

    /// The `from` cursor uses admission ranks; `ranked` maps each waiting rank to its request slot.
    #[inline(never)]
    pub(super) fn next_ended<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        volume: &Volume<'s, 'a, P, D>,
        mut from: u32,
    ) -> Option<(u32, RequestId)> {
        #[cfg(test)]
        let first = from;
        let held = (self.next_rank as usize).div_ceil(u64::BITS as usize);
        while let Some(rank) = next_set(&self.ranked_ended[..held], from) {
            from = rank + 1;
            self.ranked_ended[rank as usize / 64] &= !(1 << (rank % 64));
            let slot = self.ranked[rank as usize];
            if !self.waiting(slot as u16) {
                continue;
            }
            let Some((table, put)) = requests.live_put(slot) else {
                continue;
            };
            #[cfg(test)]
            if matches!(put.stage, Some(Stage::Filling(Filling::Ready, _)))
                && put.consumed == put.count()
            {
                FILL_READS.with(|total| total.set(total.get() + 1));
            }
            if ended(put, volume) {
                #[cfg(test)]
                debug_assert_eq!(self.walk_ended(requests, volume, first), Some(rank));
                return Some((rank, table));
            }
        }
        #[cfg(test)]
        debug_assert_eq!(self.walk_ended(requests, volume, first), None);
        None
    }

    #[cfg(test)]
    fn walk_ended<'s, 'a, C, P: Platform, D: Disk>(
        &self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        volume: &Volume<'s, 'a, P, D>,
        mut from: u32,
    ) -> Option<u32> {
        while let Some(rank) = next_set(&self.ranked_waiting, from) {
            from = rank + 1;
            let put = requests.live_put(self.ranked[rank as usize]);
            if put.is_some_and(|(_, put)| ended(put, volume)) {
                return Some(rank);
            }
        }
        None
    }

    /// Publishes the upload `table` that [`next_ended`](Self::next_ended) returned. With `moved` set, the owner took datagrams since that answer, so the upload is asked again.
    pub(super) fn publish_ended<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        coverage: Option<&Fencing>,
        (table, moved): (RequestId, bool),
        now_us: u64,
    ) {
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        debug_assert!(moved || ended(put, volume), "nothing ran since the answer");
        if !moved || ended(put, volume) {
            self.observe(put, volume);
            self.publish(requests, serve, volume, table, coverage, (false, now_us));
        }
    }

    fn receive_status(&mut self, error: ReceiveError) -> Status {
        self.report.failed_receive += 1;
        self.lost |= matches!(error, ReceiveError::Lost | ReceiveError::ForeignVolume);
        receive_status(error)
    }

    /// Tallies the refusal in `reserve_refused` and in its pressure, bootstrap or history part, if any, and returns its status; the caller ends the PUT with that status in the same turn. This method is the only writer of the nine counters.
    pub(super) fn reserve_status(&mut self, refusal: ReserveRefusal) -> Status {
        self.report.reserve_refused += 1;
        match refusal {
            ReserveRefusal::Fill(FillReserveError::ObjectSlotsFull) => {
                self.report.reserve_refused_slots += 1;
            }
            ReserveRefusal::Fill(FillReserveError::PayloadFull) => {
                self.report.reserve_refused_payload += 1;
            }
            ReserveRefusal::Fill(FillReserveError::CleanReserve) => {
                self.report.reserve_refused_clean_reserve += 1;
            }
            ReserveRefusal::Fill(FillReserveError::RetiredPressure) => {
                self.report.reserve_refused_retired += 1;
            }
            ReserveRefusal::Fill(FillReserveError::WritesFailed) => {
                self.report.reserve_refused_writes_failed += 1;
            }
            ReserveRefusal::Fill(FillReserveError::Bootstrapping) => {
                self.report.reserve_refused_bootstrapping += 1;
            }
            ReserveRefusal::Fill(FillReserveError::HistoryUnready) => {
                self.report.reserve_refused_history_unready += 1;
            }
            ReserveRefusal::Fill(FillReserveError::HistoryFull) => {
                self.report.reserve_refused_history_full += 1;
            }
            ReserveRefusal::Journal(_) => self.report.refused_journal += 1,
            ReserveRefusal::Class(units) => {
                self.report.refused_class += 1;
                self.refused_run = self.refused_run.max(units);
            }
            ReserveRefusal::Before(_)
            | ReserveRefusal::Fill(
                FillReserveError::TornDown
                | FillReserveError::Layout(_)
                | FillReserveError::Closed
                | FillReserveError::Withdrawn
                | FillReserveError::BudgetExhausted
                | FillReserveError::Contended
                | FillReserveError::Superseded
                | FillReserveError::Corrupt
                | FillReserveError::IndexFull
                | FillReserveError::LeaseLimit,
            ) => {}
        }
        refusal.status()
    }

    fn publish<'s, 'a, C, P: Platform, D: Disk>(
        &mut self,
        requests: &mut Requests<C, Put<'s, 'a, P>>,
        serve: &mut ServeCore,
        volume: &mut Volume<'s, 'a, P, D>,
        table: RequestId,
        coverage: Option<&Fencing>,
        (walk, now_us): (bool, u64),
    ) {
        let (tries, work) = (self.config.publish_tries, self.config.publish_work);
        let Some(put) = requests.put_mut(table) else {
            return;
        };
        if !matches!(put.stage, Some(Stage::Filling(Filling::Ready, _))) {
            return;
        }
        // The FILL's outcome is decided here: the owner thread alone changes the coverage, so none changes between this recheck and the index insert below.
        #[cfg(test)]
        let coverage = coverage.filter(|_| !SKIP_INSERT_RECHECK.with(std::cell::Cell::get));
        let (key, version) = (&put.fingerprint.key, put.fingerprint.version);
        let covered = coverage
            .filter(|fencing| !fencing.admits(key, version))
            .map(|fencing| fenced(fencing, key, version));
        let fills = crate::failover::serving::Operation::Fill;
        let admitted = || {
            volume
                .admit_authority_at_sample(fills, volume.serving_token())
                .is_ok()
                && !volume.is_lost()
        };
        let revoked =
            matches!(&put.stage, Some(Stage::Filling(Filling::Ready, fill)) if fill.revoked());
        if covered.is_none() && !revoked && (!put.recording || admitted()) {
            let storage = volume.storage();
            let asks = match (walk, put.recording) {
                (true, _) => true,
                (false, true) => storage.suffix_room() != self.recorded_at,
                (false, false) => self.report.record_waiters == 0,
            };
            let short = match asks {
                true => storage.suffix_short(),
                false => Some(Some(self.recorded_at)),
            };
            match short {
                None => return,
                Some(Some(stamp)) => {
                    self.recorded_at = stamp;
                    if !put.recording {
                        put.recording = true;
                        self.report.record_waiters += 1;
                        self.report.record_waits += 1;
                        let until_us = put.deadline_us.saturating_sub(ANSWER_WAY_US);
                        self.deadlines.lower(table.slot(), until_us);
                    }
                    self.park(table.slot());
                    return;
                }
                Some(None) => {}
            }
        }
        if std::mem::take(&mut put.recording) {
            self.report.record_waiters -= 1;
        }
        let expires_at = u64::from(put.expires_s) * NANOS;
        let lent = Lent(&mut put.stage);
        let Some(Stage::Filling(Filling::Ready, fill)) = &mut *lent.0 else {
            unreachable!("the stage was read above");
        };
        self.settle(table.slot());
        let departed = (fill.shard(), fill.serial());
        self.departed.push(departed);
        if let Some(status) = covered {
            drop(lent);
            self.report.failed_publish += 1;
            self.fail(requests, serve, table, status, now_us);
            return;
        }
        let mut kept = Kept::Nothing;
        let turn = sample_of_turn(&mut self.turn_ticks, volume.storage());
        let published = fill.publish_keeping(
            volume,
            (expires_at, turn),
            tries,
            &mut WorkBudget::new(work),
            &mut kept,
        );
        match kept {
            Kept::Fill => std::mem::forget(lent),
            Kept::Nothing | Kept::Followed => drop(lent),
        }
        match published {
            Ok(lease) => {
                drop(lease);
                self.report.published += 1;
                self.report.ready_to_published_us += now_us.saturating_sub(put.ready_us);
                put.reply(serve, None, Kind::PutResult, None, 0);
                let terminal = Terminal::Published(put.fingerprint.manifest());
                self.end(requests, table, Some(terminal), None, now_us);
            }
            Err(error) => {
                match kept {
                    Kept::Fill => {
                        self.departed.retract(departed);
                        self.wait(table.slot());
                        self.report.publish_retried += 1;
                        return;
                    }
                    Kept::Followed => self.report.publish_followed += 1,
                    Kept::Nothing => {}
                }
                self.report.failed_publish += 1;
                self.lost |= error == FillPublishError::Lost;
                self.fail(requests, serve, table, publish_status(error), now_us);
            }
        }
    }

    pub(super) fn stop_fills<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        serve: &mut ServeCore,
        status: Status,
        now_us: u64,
    ) {
        let mut from = 0;
        while let Some(slot) = next_set(&self.occupied, from) {
            from = slot + 1;
            if let Some((table, put)) = requests.live_put(slot)
                && !put.draining()
            {
                let status = put.ending(status);
                self.fail(requests, serve, table, status, now_us);
            }
        }
    }

    /// Each ended fill records `cause` for its followers: `Closed` from the
    /// owner's close, none from a session's end.
    pub(super) fn retire_peer<C, P: Platform>(
        &mut self,
        requests: &mut Requests<C, Put<'_, '_, P>>,
        peer: PeerId,
        cause: Option<FillFailure>,
    ) {
        let mut from = 0;
        while let Some(slot) = next_set(&self.occupied, from) {
            from = slot + 1;
            if let Some((table, put)) = requests.live_put(slot)
                && put.peer == peer
                && !put.draining()
            {
                self.end(requests, table, None, cause, 0);
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Every PUT the progress scan examined on this thread, so a test can bound a turn's work.
    static PROGRESS_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// The uploads that progress passes granted on this thread, so a test can bound a turn's grants.
    static GRANTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The grants a case gives each turn of this thread; `None` leaves a turn its [`GRANTS`].
    pub(super) static GRANTS_AT: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// The pieces that the offers of [`OFFERED_PIECES`] took together since the case began its record.
#[cfg(test)]
pub(super) fn offered_pieces() -> usize {
    OFFERED_PIECES.with_borrow(|offers| offers.as_ref().expect("the case's record").iter().sum())
}

#[cfg(test)]
pub(crate) fn take_granted() -> u32 {
    GRANTED.with(|total| total.replace(0))
}

#[cfg(test)]
pub(super) fn take_progress_visits() -> usize {
    PROGRESS_VISITS.with(|total| total.replace(0))
}

#[cfg(test)]
thread_local! {
    /// Progress visits, on this thread, that read the fill on entry because the upload had consumed every fragment before the visit.
    static FILL_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_fill_reads() -> usize {
    FILL_READS.with(|total| total.replace(0))
}

#[cfg(test)]
thread_local! {
    static REFUSED_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_refused_walks() -> usize {
    REFUSED_WALKS.with(|total| total.replace(0))
}

#[cfg(test)]
thread_local! {
    static RENUMBERINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_renumberings() -> usize {
    RENUMBERINGS.with(|total| total.replace(0))
}

#[cfg(test)]
thread_local! {
    /// Run waits on this thread that a progress pass counted from the run bound without a retry.
    static PROVEN_RUN_WAITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_proven_run_waits() -> usize {
    PROVEN_RUN_WAITS.with(|total| total.replace(0))
}

#[cfg(test)]
thread_local! {
    /// Planted: publication skips the coverage recheck at the index insert.
    pub(super) static SKIP_INSERT_RECHECK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    static FLOOR_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_floor_reads() -> usize {
    FLOOR_READS.with(|total| total.replace(0))
}

/// Fills one [`Departed`] names; a turn's further departures set its `more`, which owes every parked GET a visit.
const DEPARTURES: usize = 4;

/// Fills that departed, by shard and serial: the first `DEPARTURES`, and whether more departed.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Departed {
    pub(super) fills: [Option<(ShardIndex, u64)>; DEPARTURES],
    pub(super) more: bool,
}

impl Departed {
    /// Records `fill`'s departure; the first slot fills first, so an empty first slot means none departed.
    fn push(&mut self, fill: (ShardIndex, u64)) {
        match self.fills.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => *slot = Some(fill),
            None => self.more = true,
        }
    }

    /// If an error leaves a `Kept::Fill`, the caller retracts its recorded departure.
    fn retract(&mut self, fill: (ShardIndex, u64)) {
        if let Some(slot) = self.fills.iter_mut().rev().find(|slot| slot.is_some())
            && *slot == Some(fill)
        {
            *slot = None;
        }
    }
}

/// Each set bit in `held` identifies a table slot whose `at` entry holds a live PUT's deadline. Between passes, `floor` is a lower bound on all held deadlines.
pub(super) struct Deadlines {
    at: Box<[u64]>,
    held: Box<[u64]>,
    floor: u64,
    /// A pass resumes at slot `next`, which is zero between passes.
    next: u32,
}

impl Deadlines {
    fn bytes(slots: u32) -> usize {
        let slots = slots as usize;
        (slots + slots.div_ceil(u64::BITS as usize)) * size_of::<u64>()
    }

    pub(super) fn new(slots: u32) -> Self {
        let slots = slots as usize;
        Self {
            at: vec![0; slots].into_boxed_slice(),
            held: vec![0; slots.div_ceil(u64::BITS as usize)].into_boxed_slice(),
            floor: u64::MAX,
            next: 0,
        }
    }

    fn holds(&self, slot: u16) -> bool {
        self.held[usize::from(slot) / 64] >> (slot % 64) & 1 == 1
    }

    /// Gives `slot` the deadline `deadline_us`, in the place of the one it holds, if any.
    pub(super) fn set(&mut self, slot: u16, deadline_us: u64) {
        self.at[usize::from(slot)] = deadline_us;
        self.held[usize::from(slot) / 64] |= 1 << (slot % 64);
        self.floor = self.floor.min(deadline_us);
    }

    pub(super) fn lower(&mut self, slot: u16, deadline_us: u64) {
        if self.holds(slot) && deadline_us < self.at[usize::from(slot)] {
            self.set(slot, deadline_us);
        }
    }

    pub(super) fn remove(&mut self, slot: u16) {
        self.held[usize::from(slot) / 64] &= !(1 << (slot % 64));
    }

    /// Removes one deadline at or below `now_us` and returns its slot, or returns `None` when none is due. Successive calls share one pass over the held slots, in slot order.
    pub(super) fn pop_due(&mut self, now_us: u64) -> Option<u16> {
        if self.floor > now_us && self.next == 0 {
            return None;
        }
        self.pass(now_us)
    }

    #[cold]
    #[inline(never)]
    fn pass(&mut self, now_us: u64) -> Option<u16> {
        loop {
            if self.next == 0 {
                self.floor = u64::MAX;
            }
            while let Some(slot) = next_set(&self.held, self.next) {
                self.next = slot + 1;
                let deadline_us = self.at[slot as usize];
                if deadline_us <= now_us {
                    self.remove(slot as u16);
                    return Some(slot as u16);
                }
                self.floor = self.floor.min(deadline_us);
            }
            self.next = 0;
            // A deadline set during the pass, or read at an earlier `now_us`, can be due now.
            if self.floor > now_us || self.held.iter().all(|word| *word == 0) {
                return None;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> u32 {
        self.held.iter().map(|word| word.count_ones()).sum()
    }

    /// Returns the held deadlines in ascending order, and `floor` between passes.
    #[cfg(test)]
    pub(super) fn held(&self) -> (Vec<(u64, u16)>, Option<u64>) {
        let slots = 0..self.at.len() as u16;
        let held = slots.filter(|slot| self.holds(*slot));
        let mut held: Vec<_> = held
            .map(|slot| (self.at[usize::from(slot)], slot))
            .collect();
        held.sort_unstable();
        (held, (self.next == 0).then_some(self.floor))
    }
}

/// The lowest bit at or above bit `from` that is set in `words`.
pub(super) fn next_set(words: &[u64], from: u32) -> Option<u32> {
    let start = from as usize / 64;
    let first = words.get(start)? & (u64::MAX << (from % 64));
    if first != 0 {
        return Some(start as u32 * 64 + first.trailing_zeros());
    }
    let (n, word) = words[start + 1..]
        .iter()
        .enumerate()
        .find(|(_, word)| **word != 0)?;
    Some((start + 1 + n) as u32 * 64 + word.trailing_zeros())
}

fn sample_of_turn<P: Platform>(
    kept: &mut Option<u64>,
    storage: &crate::storage::Storage<P>,
) -> Option<u64> {
    if kept.is_none() {
        *kept = storage.clock_ticks();
    }
    *kept
}

fn digests(config: &PutConfig, fragments: u32) -> usize {
    fragments as usize + usize::from(config.ahead_large > 1)
}

fn reserve<'s, 'a, P: Platform, D: Disk>(
    put: &mut Put<'s, 'a, P>,
    volume: &Volume<'s, 'a, P, D>,
    shape: Shape,
    (tries, work): (usize, usize),
    (queued, asking): (bool, u32),
    (room, turn_ticks): (Option<[bool; 2]>, &mut Option<u64>),
) -> Result<u64, ReserveRefusal> {
    let storage = volume.storage();
    let lengths = (
        Some(shape.metadata_len as usize),
        Some(shape.body_len as usize),
    );
    let before = ReserveRefusal::Before;
    let admitted = match storage.decide_admission(lengths.0, lengths.1) {
        Decision::Admit(admitted) => admitted,
        Decision::Ineligible(Ineligible::Layout(_)) => return Err(before(Status::TooLarge)),
        Decision::Ineligible(Ineligible::TornDown) => {
            return Err(before(Status::OwnerUnavailable));
        }
        Decision::Closed => return Err(before(Status::Closed)),
    };
    let class = match room {
        Some(room) => {
            let class = PutClass::of(admitted.units() * IO_UNIT as u64);
            if !room[class as usize] {
                let units = match class {
                    PutClass::Large => admitted.units(),
                    PutClass::Small => 0,
                };
                return Err(ReserveRefusal::Class(units));
            }
            class
        }
        None => PutClass::Large,
    };
    let end = |ticks: Option<u64>| {
        let ticks = ticks.ok_or(before(Status::ClockUnavailable))?;
        ticks
            .checked_add(u64::from(shape.ttl_ms) * 1_000_000)
            .and_then(|deadline| u32::try_from(deadline / NANOS).ok())
            .filter(|&seconds| seconds < u32::MAX)
            .map(|seconds| (ticks, seconds))
            .ok_or(before(Status::InvalidRequest))
    };
    let cached = turn_ticks.is_some();
    let (mut ticks, mut expires_s) = end(sample_of_turn(turn_ticks, storage))?;
    // A deadline derived from the cached turn sample may already have passed.
    if cached && expired(ticks.saturating_add(NANOS), expires_s) {
        (ticks, expires_s) = end(storage.clock_ticks())?;
    }
    // The end rounds down to a whole second, so a life under one second can end at a second this sample has already reached. The publication judges the same predicate on the same end, so no sample at or above this one passes its expiry check and the put could never be published: the PREPARE ends here, ahead of any claim on the storage, and the client uploads nothing.
    if expired(ticks, expires_s) {
        return Err(before(Status::Expired));
    }
    let Some(Stage::Authority(attempt)) = &mut put.stage else {
        return Err(before(Status::InvalidRequest));
    };
    let Some(attempt) = attempt.take() else {
        unreachable!("an attempt leaves its stage with this claim alone");
    };
    put.stage = None;
    let extents = admitted.extents();
    // Asked ahead of any claim of the storage, under one try of the capture mutex: a FILL whose widest record
    // would end at or past the tenure's bound ends here, before a payload write. The refused attempt departs its
    // record as it drops. The claim alone reads the pool's pressure, so at the bound the PUT ends under the log's
    // cause whatever the claim would have found. The read debits nothing of `work`: its one try is a fixed
    // allowance beside the reservation's work bound. Its answer is the journal's room for the PUTs that hold a
    // grant and this one, short for want of room or under a required log that never opened.
    let short = storage
        .admits_prepare(extents, asking)
        .map_err(ReserveRefusal::Fill)?
        .err();
    // A claim of one extent waits for the journal's room. A placement of several extents starts at the PREPARE and holds no claim back, so that PUT ends here.
    if let Some(short) = short
        && extents != 1
    {
        return Err(ReserveRefusal::Journal(short));
    }
    let mut budget = WorkBudget::new(work);
    if extents == 1 {
        // A queued PREPARE defers its claim to give waiting PUTs priority, and one short of journal room until the room comes.
        let claimed = if queued || short.is_some() {
            Err((FillReserveError::PayloadFull, Some(attempt)))
        } else {
            attempt.reserve_or_keep(admitted, lengths.0, lengths.1, tries, &mut budget)
        };
        match claimed {
            Ok(fill) => put.stage = Some(Stage::Filling(Filling::Priming, fill)),
            Err((
                refusal @ (FillReserveError::PayloadFull | FillReserveError::CleanReserve),
                Some(attempt),
            )) => put.stage = Some(Stage::Claiming(attempt, admitted, refusal)),
            Err((
                refusal @ (FillReserveError::RetiredPressure | FillReserveError::ObjectSlotsFull),
                Some(attempt),
            )) if storage.awaits_certified() => {
                put.stage = Some(Stage::Claiming(attempt, admitted, refusal));
            }
            Err((error, _)) => return Err(ReserveRefusal::Fill(error)),
        }
    } else {
        // The placement spans progress turns, each funded with one reservation work, so an object of any admitted size is placed under the per-call bound. The PREPARE places what the promise left it; a short remainder, as the shard hold after a completed placement, waits for a turn's fresh work, and a placement that finds no free run waits until a run forms or the deadline, or ends its PUT at PREPARE when the run-waiter cap is reached.
        let mut placing = attempt
            .promise_storage(admitted, lengths.0, lengths.1, &mut budget)
            .map_err(ReserveRefusal::Fill)?;
        match placing.place(&mut budget) {
            Ok(_)
            | Err(
                FillReserveError::Contended
                | FillReserveError::BudgetExhausted
                | FillReserveError::PayloadFull,
            ) => put.stage = Some(Stage::Placing(placing)),
            Err(error) => {
                placing.end();
                return Err(ReserveRefusal::Fill(error));
            }
        }
    }
    put.expires_s = expires_s;
    put.class = Some(class);
    put.journal = short.filter(|_| matches!(put.stage, Some(Stage::Claiming(..))));
    Ok(match put.stage {
        Some(Stage::Claiming(..)) => 0,
        _ => admitted.units(),
    })
}

/// `puts` counts the grant-holding PUTs plus the requesting PUT. At each claim of a progress pass, [`journal_admits`] checks for one widest-body record per counted PUT via [`Storage::suffix_admits`](crate::storage::Storage::suffix_admits); the PREPARE reads the same room through [`Storage::admits_prepare`](crate::storage::Storage::admits_prepare). If the capture mutex is busy, [`journal_admits`] returns `Ok`. It also returns `Ok`, with no log read, while [`Storage::closed_to_fills`](crate::storage::Storage::closed_to_fills) returns a cause, and the claim behind it refuses the PUT with that cause. The answer is a reading: an INVALIDATE and a REMOVE record without asking it. `publish` asks again for the PUT's own record through [`Storage::suffix_short`](crate::storage::Storage::suffix_short).
fn journal_admits<P: Platform>(
    storage: &crate::storage::Storage<P>,
    puts: u32,
) -> Result<(), SuffixShort> {
    if storage.closed_to_fills().is_some() {
        return Ok(());
    }
    storage.suffix_admits(puts).unwrap_or(Ok(()))
}

fn journal_word<P: Platform>(storage: &crate::storage::Storage<P>) -> (u64, u64) {
    (storage.suffix_stamp(), storage.suffix_room())
}

fn room_bound(refusal: FillReserveError, units: u64) -> Option<u64> {
    match refusal {
        FillReserveError::CleanReserve => Some(units),
        FillReserveError::RetiredPressure | FillReserveError::ObjectSlotsFull => Some(0),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
enum BeginRefusal {
    Live(LiveCause),
    Namespace(Refusal),
    Fill(BeginError),
    /// The owner is closed to PUTs or the peer lacks a PUT permit.
    Admission(Status),
}

#[derive(Debug, Clone, Copy)]
enum LiveCause {
    GlobalCap,
    PeerShare,
    GetBacklog,
    LaneGuard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// `Budget` and `TableFull` both cause the PUT to record `Wait::Command`.
    Command,
    /// A receive-write buffer.
    Buffer,
}

/// Why a PREPARE or a placement turn refused its reservation.
#[derive(Debug, Clone, Copy)]
pub(super) enum ReserveRefusal {
    /// The PREPARE ended before its reservation with `TooLarge`, `OwnerUnavailable`, `Closed`, `ClockUnavailable`, `InvalidRequest` or `Expired`.
    Before(Status),
    /// The storage refused the reservation or a placement step.
    Fill(FillReserveError),
    /// The tenure's journal refused room for one widest-body record per grant-holding PUT plus one for the requesting PUT. A multi-extent PUT reports the refusal at PREPARE; a single-extent waiter reports the refusal from its latest claim check.
    Journal(SuffixShort),
    Class(u64),
}

impl ReserveRefusal {
    fn status(self) -> Status {
        match self {
            Self::Before(status) => status,
            Self::Fill(error) => reserve_status(error),
            Self::Journal(SuffixShort::Room) => Status::ObjectPressure,
            Self::Journal(SuffixShort::Unopened) => Status::Contended,
            Self::Class(_) => Status::RequestPressure,
        }
    }
}

impl BeginRefusal {
    fn status(self) -> Status {
        match self {
            Self::Live(_) => Status::RequestPressure,
            Self::Namespace(refusal) => refusal_status(refusal),
            Self::Fill(error) => begin_status(error),
            Self::Admission(status) => status,
        }
    }
}

fn refusal_status(refusal: Refusal) -> Status {
    match refusal {
        Refusal::Outside => Status::InvalidRequest,
        Refusal::Exhausted => Status::CounterExhausted,
        Refusal::Busy | Refusal::Stale | Refusal::Pressure(_) => Status::RequestPressure,
    }
}

fn begin_status(error: BeginError) -> Status {
    match error {
        BeginError::InProgress => Status::InProgress,
        BeginError::AttemptExhausted => Status::AttemptExhausted,
        BeginError::Closed => Status::Closed,
        BeginError::FillSlotsFull => Status::StoragePressure,
        BeginError::BudgetExhausted | BeginError::Contended => Status::Contended,
        BeginError::NoIndex | BeginError::Corrupt => Status::OwnerUnavailable,
    }
}

fn reserve_status(error: FillReserveError) -> Status {
    match error {
        FillReserveError::Layout(_) => Status::TooLarge,
        FillReserveError::Closed | FillReserveError::Withdrawn => Status::Closed,
        FillReserveError::BudgetExhausted
        | FillReserveError::Contended
        | FillReserveError::Superseded
        | FillReserveError::Bootstrapping
        | FillReserveError::HistoryUnready => Status::Contended,
        FillReserveError::ObjectSlotsFull
        | FillReserveError::PayloadFull
        | FillReserveError::CleanReserve
        | FillReserveError::RetiredPressure
        | FillReserveError::WritesFailed => Status::StoragePressure,
        FillReserveError::TornDown | FillReserveError::Corrupt => Status::OwnerUnavailable,
        FillReserveError::LeaseLimit => Status::LeasePressure,
        FillReserveError::IndexFull | FillReserveError::HistoryFull => Status::ObjectPressure,
    }
}

/// A draining fill records a `FillFailure` for its followers based on the
/// owner's chosen `status`. `Cancelled`, `Expired`, `ConflictingData` (a
/// status of PUT alone) and every status an upload reaches only before its
/// grant map to `None`, so followers report missing. The `PutCancel` path
/// passes `None` directly, since its sender picks the status.
pub(crate) fn fill_failure(status: Status) -> Option<FillFailure> {
    Some(match status {
        Status::DeviceError => FillFailure::DeviceError,
        Status::TimedOut => FillFailure::TimedOut,
        Status::Closed => FillFailure::Closed,
        Status::OwnerUnavailable => FillFailure::OwnerUnavailable,
        Status::ClockUnavailable => FillFailure::ClockUnavailable,
        Status::Contended | Status::Covered => FillFailure::Contended,
        Status::StoragePressure => FillFailure::StoragePressure,
        Status::ObjectPressure => FillFailure::ObjectPressure,
        _ => return None,
    })
}

fn receive_status(error: ReceiveError) -> Status {
    match error {
        ReceiveError::Closed => Status::Closed,
        ReceiveError::Revoked | ReceiveError::Bootstrapping => Status::Contended,
        ReceiveError::Refused(_) => Status::DeviceError,
        ReceiveError::Refuted => Status::IntegrityError,
        ReceiveError::Budget(_)
        | ReceiveError::PoolExhausted
        | ReceiveError::TableFull
        | ReceiveError::Owed => Status::StoragePressure,
        ReceiveError::LengthExceeded | ReceiveError::Lost | ReceiveError::ForeignVolume => {
            Status::OwnerUnavailable
        }
    }
}

/// The cache version a PUT BEGIN names in its offset field.
fn begin_version(header: &Header) -> CacheVersion {
    CacheVersion(header.offset)
}

/// For a rejected FILL, `fenced` returns `Covered` when coverage excludes `version` of `key`, and `Contended` when fencing is incomplete or the tenure is withdrawn.
fn fenced(fencing: &Fencing, key: &Key, version: CacheVersion) -> Status {
    match fencing.excludes(key, version) {
        true => Status::Covered,
        false => Status::Contended,
    }
}

/// The status a refused publication ends its PUT with. A record the suffix log refused reads by the log's state, as the journal's room reads a shortage at a reservation ([`ReserveRefusal::status`]) and not as the shard hold of several extents reads the log's ends: `Contended` under a required log that never opened, which the log's open clears, and `ObjectPressure` for `Room`, the fallback for every other refusal, that of an opened log with room, as for a stalled block, and a failed allocation of the record's entry among them, and no reading that the journal lacked space. The status alone follows the cause: what the refusal does with the fill's payload and the PUT's grant is the same for every cause.
fn publish_status(error: FillPublishError) -> Status {
    match error {
        FillPublishError::Expired => Status::Expired,
        FillPublishError::ClockUnavailable => Status::ClockUnavailable,
        FillPublishError::Closed => Status::Closed,
        FillPublishError::IndexFull | FillPublishError::History(SuffixShort::Room) => {
            Status::ObjectPressure
        }
        FillPublishError::Contended
        | FillPublishError::BudgetExhausted
        | FillPublishError::Superseded
        | FillPublishError::History(SuffixShort::Unopened) => Status::Contended,
        FillPublishError::Incomplete => Status::DeviceError,
        FillPublishError::ForeignVolume | FillPublishError::Lost | FillPublishError::Corrupt => {
            Status::OwnerUnavailable
        }
    }
}
