//! Client request admission and wire routing for every operation the client runs.
//!
//! - Every operation draws wire generations from the one release-board counter.
//!   The counter advances only after table admission succeeds, so a refusal
//!   leaves the counter, the table, its census and the wire slots unchanged, and
//!   a slot reused by any operation carries a higher generation.
//! - Routing returns a request only when its peer, full wire ID and operation
//!   all match the frame, so a delayed frame of a released request, or a frame of
//!   another operation, reaches no request.
//! - Release and destruction close the request's slot on the board. Leases the
//!   application still holds from that request count as orphans until dropped.
//! - Refusal marks set the selection order for a peer's free wire slots:
//!   admission takes the lowest free unmarked slot below the cap, else the
//!   lowest free marked one. Taking a marked slot clears every mark of its peer.
//! - Construction charges and allocates the wire slots and takes the board.
//!   Destruction returns the board for a successor namespace.

use crate::storage::EngineBudget;

use super::datagram::PeerId;
use super::fetch::{Fetch, FetchCoreError, Releases};
use super::frame::{Header, Status};
use super::namespace::{Operated, Operation};
use super::requests::{RequestId, RequestPressure, RequestTable};
use super::serve::Manifest;
use super::session::Admitted;
use super::upload::Upload;

/// What the namespace reads from each record it routes and closes.
pub trait ClientRecord: Operated {
    fn peer(&self) -> PeerId;
    /// The wire ID this request's frames carry, fixed at admission.
    fn wire(&self) -> u64;
    /// Fragment leases handed to the application, which the board counts against its releases at close.
    fn handed(&self) -> u32;
}

/// Why the namespace refused to admit a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityPressure {
    /// The peer's busy wire slots reach the session's slot cap, or the table refused.
    Requests(RequestPressure),
    /// The board issued its last wire generation.
    Generations,
}

/// Wire identity for a request the client ended while the owner may still hold it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Left {
    pub peer: PeerId,
    pub epoch: u64,
    pub wire: u64,
    pub key: [u8; 32],
    pub serial: u64,
    pub status: Status,
    pub operation: Operation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Receipt {
    pub manifest: Manifest,
    pub grant: u32,
}

/// One endpoint's requests of every operation, with their wire identities and their release-board slots.
pub struct ClientNamespace<'p, R: ClientRecord> {
    table: RequestTable<R>,
    wires: Wires,
    releases: &'p Releases,
    /// One bit per [`Operation`] whose transfer core runs over this namespace.
    cores: u8,
}

impl<'p, R: ClientRecord> ClientNamespace<'p, R> {
    /// Bytes construction charges beyond the table, or `None` when they overflow `usize`.
    pub fn charge(table: &RequestTable<R>) -> Option<usize> {
        Self::charge_of(table.peers(), table.peer_cap(), table.slots())
    }

    /// [`charge`](Self::charge) ahead of the table's build, for a table of `slots` request slots over `peers` peers that each hold at most `peer_cap` live requests.
    pub fn charge_of(peers: u16, peer_cap: u32, slots: u32) -> Option<usize> {
        Wires::charge(peers, Wires::width(peer_cap, slots))
    }

    /// A namespace over the empty `table` and the board `releases`, charging [`charge`](Self::charge) bytes.
    ///
    /// # Errors
    ///
    /// `BoardInUse` when another live namespace holds `releases`, `Board` when it numbers fewer slots than `table`, or `Budget`; `budget` is unchanged on every error.
    pub fn new(
        table: RequestTable<R>,
        releases: &'p Releases,
        budget: &mut EngineBudget,
    ) -> Result<Self, FetchCoreError> {
        debug_assert_eq!(table.census().live(), 0, "a namespace starts empty");
        releases.check(table.slots())?;
        budget
            .charge(Self::charge(&table).unwrap_or(usize::MAX))
            .map_err(FetchCoreError::Budget)?;
        releases.attach();
        let wires = Wires::new(table.peers(), Wires::width(table.peer_cap(), table.slots()));
        Ok(Self {
            table,
            wires,
            releases,
            cores: 0,
        })
    }

    pub fn table(&self) -> &RequestTable<R> {
        &self.table
    }

    pub(super) fn releases(&self) -> &'p Releases {
        self.releases
    }

    pub(super) fn serves(&self, operation: Operation) -> bool {
        self.cores & 1 << operation as u8 != 0
    }

    pub(super) fn serve(&mut self, operation: Operation) {
        self.cores |= 1 << operation as u8;
    }

    /// Admission ranks free wire slots of `peer` below `cap`: first the unmarked slot whose kept receipt has the earliest final ACK time, then the lowest unmarked slot, then the lowest marked slot.
    ///
    /// # Errors
    ///
    /// `Generations` once the board issued its last generation; `Requests(Peer)` when `peer`'s live requests hold every wire slot below `cap`; or the table's pressure. Every refusal leaves the generation counter, table, census and wire slots unchanged.
    #[inline]
    pub fn admit(
        &mut self,
        peer: PeerId,
        cap: u32,
        build: impl FnOnce(u64) -> R,
    ) -> Result<RequestId, IdentityPressure> {
        let generation = self
            .releases
            .next_generation()
            .ok_or(IdentityPressure::Generations)?;
        let slot = self
            .wires
            .free(peer, cap)
            .ok_or(IdentityPressure::Requests(RequestPressure::Peer))?;
        let wire = u64::from(slot) << 48 | generation;
        let record = build(wire);
        debug_assert!(record.peer() == peer && record.wire() == wire);
        let id = self
            .table
            .admit(peer, record)
            .map_err(|(pressure, _)| IdentityPressure::Requests(pressure))?;
        self.releases.issue(generation, id);
        self.wires.hold(peer, slot, id.slot());
        // Admission makes final ACKs due for `peer`'s kept receipts whose own requests still hold their wire slots.
        if self.wires.waits > 0 && self.wires.hasten(peer) {
            self.releases.mark_left(self.table.slots());
        }
        Ok(id)
    }

    /// The live `operation` request of `peer` whose wire ID is `wire`.
    pub fn route(&self, peer: PeerId, wire: u64, operation: Operation) -> Option<RequestId> {
        let table_slot = self.wires.route(peer, RequestId::from_wire(wire).slot())?;
        let id = self.table.live_id(u32::from(table_slot))?;
        let record = self.table.get(id)?;
        (record.peer() == peer && record.wire() == wire && record.operation() == operation)
            .then_some(id)
    }

    /// Releases request `id`, dropping its record in place, freeing its wire slot and closing its board slot. Returns whether `id` named a live request.
    #[inline]
    pub(super) fn release(&mut self, id: RequestId) -> bool {
        let Some((peer, (slot, handed))) = self.table.discard_with(id, |record| {
            (RequestId::from_wire(record.wire()).slot(), record.handed())
        }) else {
            return false;
        };
        self.wires.release(peer, slot);
        self.releases.close(id, handed);
        true
    }

    /// Admission considers the marked slot only when every free slot of `peer` below `cap` is marked.
    pub(super) fn mark_refused(&mut self, peer: PeerId, wire: u64) {
        self.wires.mark(peer, RequestId::from_wire(wire).slot());
    }

    pub(super) fn forget_refused(&mut self) {
        self.wires.refused.fill(0);
    }

    pub(super) fn leave(&mut self, left: Left) {
        self.wires.leave(left);
    }

    /// `succeed` drops the previous request's kept receipt from the slot named by `wire`.
    #[inline]
    pub(super) fn succeed(&mut self, peer: PeerId, wire: u64) {
        self.wires.succeed(peer, wire);
    }

    pub(super) fn leave_received(&mut self, left: Left, receipt: Receipt, due_us: u64) {
        self.wires.leave(left);
        self.wires.wait(left, receipt, due_us);
    }

    pub(super) fn receipt(&self, left: &Left) -> Option<Receipt> {
        self.wires.receipt(left)
    }

    pub(super) fn ack_deadline(&self) -> Option<u64> {
        (self.wires.waits > 0).then_some(self.wires.ack_floor)
    }

    #[inline]
    pub(super) fn ripen(&mut self, now_us: u64) {
        if self.wires.waits > 0 && now_us >= self.wires.ack_floor && self.wires.ripen(now_us) {
            self.releases.mark_left(self.table.slots());
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn answer(&mut self, session: Admitted, header: &Header) {
        if self.wires.answer(session, header, Operation::Get) {
            self.releases.mark_left(self.table.slots());
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn answer_upload(&mut self, session: Admitted, header: &Header) {
        if self.wires.answer(session, header, Operation::Put) {
            self.releases.mark_left(self.table.slots());
        }
    }

    pub(super) fn heard(&mut self) {
        if self.wires.heard() {
            self.releases.mark_left(self.table.slots());
        }
    }

    pub(super) fn refused(&mut self, peer: PeerId) {
        if self.wires.refused(peer) {
            self.releases.mark_left(self.table.slots());
        }
    }

    pub(super) fn settle(&mut self, session: Admitted, header: &Header) {
        self.wires.settle(session, header);
    }

    pub(super) fn left_due(&self) -> bool {
        self.wires.dues > 0
    }

    pub(super) fn take_left(&mut self) -> Option<Left> {
        self.wires.take()
    }

    pub(super) fn unsend_left(&mut self, wire: u64) {
        if self.wires.unsend(wire) {
            self.releases.mark_left(self.table.slots());
        }
    }

    pub(super) fn forget_left(&mut self) {
        self.wires.forget();
    }
}

impl<R: ClientRecord> Drop for ClientNamespace<'_, R> {
    fn drop(&mut self) {
        for slot in 0..self.table.high_water() {
            if let Some(id) = self.table.live_id(slot)
                && let Some(record) = self.table.get(id)
            {
                self.releases.close(id, record.handed());
            }
        }
        self.releases.detach();
    }
}

/// Each request the client runs, by operation.
pub enum ClientRequest {
    Get(Fetch),
    Put(Upload),
}

impl Operated for ClientRequest {
    fn operation(&self) -> Operation {
        match self {
            Self::Get(_) => Operation::Get,
            Self::Put(_) => Operation::Put,
        }
    }
}

impl ClientRecord for ClientRequest {
    fn peer(&self) -> PeerId {
        match self {
            Self::Get(fetch) => fetch.peer(),
            Self::Put(upload) => upload.peer(),
        }
    }

    fn wire(&self) -> u64 {
        match self {
            Self::Get(fetch) => fetch.wire(),
            Self::Put(upload) => upload.wire(),
        }
    }

    fn handed(&self) -> u32 {
        match self {
            Self::Get(fetch) => fetch.handed(),
            Self::Put(_) => 0,
        }
    }
}

/// The client's request namespace.
pub type ClientRequests<'p> = ClientNamespace<'p, ClientRequest>;

impl ClientRequests<'_> {
    pub(super) fn fetch(&self, id: RequestId) -> Option<&Fetch> {
        match self.table.get(id)? {
            ClientRequest::Get(fetch) => Some(fetch),
            ClientRequest::Put(_) => None,
        }
    }

    pub(super) fn fetch_mut(&mut self, id: RequestId) -> Option<&mut Fetch> {
        match self.table.get_mut(id)? {
            ClientRequest::Get(fetch) => Some(fetch),
            ClientRequest::Put(_) => None,
        }
    }

    pub(super) fn live_fetch_mut(&mut self, slot: u32) -> Option<(RequestId, &mut Fetch)> {
        match self.table.live_mut(slot)? {
            (id, ClientRequest::Get(fetch)) => Some((id, fetch)),
            (_, ClientRequest::Put(_)) => None,
        }
    }

    pub(super) fn upload(&self, id: RequestId) -> Option<&Upload> {
        match self.table.get(id)? {
            ClientRequest::Put(upload) => Some(upload),
            ClientRequest::Get(_) => None,
        }
    }

    pub(super) fn upload_mut(&mut self, id: RequestId) -> Option<&mut Upload> {
        match self.table.get_mut(id)? {
            ClientRequest::Put(upload) => Some(upload),
            ClientRequest::Get(_) => None,
        }
    }

    /// The live upload in table slot `slot` with its handle, for a scan over the upload core's live list.
    pub(super) fn live_upload_mut(&mut self, slot: u32) -> Option<(RequestId, &mut Upload)> {
        match self.table.live_mut(slot)? {
            (id, ClientRequest::Put(upload)) => Some((id, upload)),
            (_, ClientRequest::Get(_)) => None,
        }
    }

    /// The live upload of `peer` whose wire ID is `wire`, as [`route`](Self::route) selects it, read once.
    pub(super) fn route_upload_mut(
        &mut self,
        peer: PeerId,
        wire: u64,
    ) -> Option<(RequestId, &mut Upload)> {
        let table_slot = self.wires.route(peer, RequestId::from_wire(wire).slot())?;
        match self.table.live_mut(u32::from(table_slot))? {
            (id, ClientRequest::Put(upload)) if upload.peer() == peer && upload.wire() == wire => {
                Some((id, upload))
            }
            _ => None,
        }
    }
}

/// Each peer's wire slots: which live requests hold them, which carry a refusal mark, and the table slot each one last routed to.
struct Wires {
    /// Wire slots per peer.
    width: u32,
    /// Words of `busy` per peer: `width.div_ceil(64)`.
    words: usize,
    /// `routes[peer * width + slot]` is the table slot of the request that last held wire slot `slot` of `peer`, or 0 before any request held it.
    routes: Box<[u16]>,
    /// The wire slots live requests hold, one bit each. Each peer occupies `words` words starting at word `peer * words`.
    busy: Box<[u64]>,
    /// `refused` uses the same bit layout as `busy`. When [`hold`](Self::hold) takes a marked slot, it clears every refusal mark of that peer.
    refused: Box<[u64]>,
    left: Box<[[Option<Left>; 2]]>,
    due: Box<[[u64; 2]]>,
    armed: Box<[u64]>,
    uploads: Box<[u64]>,
    dues: u32,
    receipts: Box<[Option<Receipt>]>,
    ack_at: Box<[u64]>,
    /// `kept` uses the same bit layout as `busy`: a bit is set exactly while the slot's `ack_at` holds a time.
    kept: Box<[u64]>,
    waits: u32,
    ack_floor: u64,
}

const SUCCEEDED: u64 = 1 << 63;

#[cfg(test)]
thread_local! {
    static TIMES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The final ACK times this thread's namespaces read since the last call.
#[cfg(test)]
pub(super) fn take_times_read() -> usize {
    TIMES_READ.replace(0)
}

fn of(operation: Operation) -> usize {
    match operation {
        Operation::Get => 0,
        Operation::Put => 1,
    }
}

impl Wires {
    /// Wire slots per peer: as many as one peer's live requests can hold, in a table of `slots` request slots whose peers each hold at most `peer_cap`.
    fn width(peer_cap: u32, slots: u32) -> u32 {
        peer_cap.min(slots)
    }

    fn charge(peers: u16, width: u32) -> Option<usize> {
        let slot = size_of::<u16>()
            + size_of::<[Option<Left>; 2]>()
            + size_of::<Option<Receipt>>()
            + size_of::<u64>();
        usize::from(peers)
            .checked_mul(width as usize * slot + 7 * width.div_ceil(64) as usize * size_of::<u64>())
    }

    fn new(peers: u16, width: u32) -> Self {
        let peers = usize::from(peers);
        let words = width.div_ceil(64) as usize;
        Self {
            width,
            words,
            routes: vec![0; peers * width as usize].into_boxed_slice(),
            busy: vec![0; peers * words].into_boxed_slice(),
            refused: vec![0; peers * words].into_boxed_slice(),
            left: vec![[None; 2]; peers * width as usize].into_boxed_slice(),
            due: vec![[0; 2]; peers * words].into_boxed_slice(),
            armed: vec![0; peers * words].into_boxed_slice(),
            uploads: vec![0; peers * words].into_boxed_slice(),
            dues: 0,
            receipts: vec![None; peers * width as usize].into_boxed_slice(),
            ack_at: vec![u64::MAX; peers * width as usize].into_boxed_slice(),
            kept: vec![0; peers * words].into_boxed_slice(),
            waits: 0,
            ack_floor: u64::MAX,
        }
    }

    /// `free` ranks free wire slots of `peer` below `cap`: first the unmarked slot whose kept receipt has the earliest final ACK time, then the lowest unmarked slot, then the lowest marked slot. It returns `None` if no slot qualifies or `peer` is outside the table.
    fn free(&self, peer: PeerId, cap: u32) -> Option<u16> {
        let row = usize::from(peer.0) * self.words;
        let limit = self.width.min(cap);
        if self.waits > 0
            && let Some(slot) = self.waiting(peer, limit)
        {
            return Some(slot);
        }
        let (mut first, mut marked) = (0, None);
        while first < limit {
            let at = row + first as usize / 64;
            let word = *self.busy.get(at)?;
            if word != u64::MAX {
                let slot = first + (!word).trailing_zeros();
                if slot >= limit {
                    break;
                }
                let refused = self.refused[at];
                if refused & 1 << (slot % 64) == 0 {
                    return Some(slot as u16);
                }
                let below = u64::MAX >> (63 - (limit - first - 1).min(63));
                let open = !word & !refused & below;
                if open != 0 {
                    return Some((first + open.trailing_zeros()) as u16);
                }
                marked = marked.or(Some(slot as u16));
            }
            first += 64;
        }
        marked
    }

    /// `waiting` returns the free unmarked wire slot of `peer` below `limit` whose kept receipt has the earliest final ACK time. It reads the time of each such slot and of no other.
    fn waiting(&self, peer: PeerId, limit: u32) -> Option<u16> {
        let first = usize::from(peer.0) * self.width as usize;
        let row = usize::from(peer.0) * self.words;
        let mut earliest: Option<(u64, u16)> = None;
        for from in (0..limit as usize).step_by(64) {
            let at = row + from / 64;
            let below = u64::MAX >> (63 - (limit as usize - from - 1).min(63));
            let mut open = *self.kept.get(at)? & !self.busy[at] & !self.refused[at] & below;
            while open != 0 {
                let slot = from + open.trailing_zeros() as usize;
                open &= open - 1;
                let due_us = self.due_us(first + slot);
                if earliest.is_none_or(|(least, _)| due_us < least) {
                    earliest = Some((due_us, slot as u16));
                }
            }
        }
        earliest.map(|(_, slot)| slot)
    }

    /// `hasten` makes due the final ACK of each kept receipt of `peer` whose own request still holds its wire slot, and returns whether one became due. It reads the time of each busy slot that keeps a receipt and of no other.
    fn hasten(&mut self, peer: PeerId) -> bool {
        let first = usize::from(peer.0) * self.width as usize;
        let row = usize::from(peer.0) * self.words;
        let mut raised = false;
        for word in 0..self.words {
            let mut held = self.kept[row + word] & self.busy[row + word];
            while held != 0 {
                let bit = held.isolate_lowest_one();
                let at = first + word * 64 + held.trailing_zeros() as usize;
                held &= held - 1;
                if self.due_us(at) < SUCCEEDED {
                    self.unwait(at, row + word, bit);
                    raised |= self.raise(Operation::Get, row + word, bit);
                }
            }
        }
        raised
    }

    /// The word of `ack_at` at `at`, counted for a test that bounds what an admission reads.
    #[inline(always)]
    fn due_us(&self, at: usize) -> u64 {
        #[cfg(test)]
        TIMES_READ.set(TIMES_READ.get() + 1);
        self.ack_at[at]
    }

    /// `hold` keeps the previous request's receipt and its final ACK time until [`succeed`](Self::succeed).
    #[inline]
    fn hold(&mut self, peer: PeerId, slot: u16, table: u16) {
        let row = usize::from(peer.0) * self.words;
        let at = row + usize::from(slot) / 64;
        self.busy[at] |= 1 << (slot % 64);
        if self.refused[at] & 1 << (slot % 64) != 0 {
            self.refused[row..row + self.words].fill(0);
        }
        let place = usize::from(peer.0) * self.width as usize + usize::from(slot);
        self.routes[place] = table;
        if self.ack_at[place] != u64::MAX {
            self.ack_at[place] |= SUCCEEDED;
        }
    }

    /// `succeed` drops the previous request's kept receipt from the slot named by `wire`.
    #[inline]
    fn succeed(&mut self, peer: PeerId, wire: u64) {
        let Some((at, word, bit)) = self.place(peer, RequestId::from_wire(wire).slot()) else {
            return;
        };
        if self.receipts[at].is_some() && self.left[at][0].is_some_and(|kept| kept.wire != wire) {
            self.receipts[at] = None;
            self.left[at][0] = None;
            self.lower(Operation::Get, word, bit);
            self.unwait(at, word, bit);
        }
    }

    /// `mark` sets the refusal bit only when `peer` has a row and `slot` is below `width`.
    fn mark(&mut self, peer: PeerId, slot: u16) {
        let at = usize::from(peer.0) * self.words + usize::from(slot) / 64;
        if u32::from(slot) < self.width
            && let Some(word) = self.refused.get_mut(at)
        {
            *word |= 1 << (slot % 64);
        }
    }

    fn release(&mut self, peer: PeerId, slot: u16) {
        let at = usize::from(peer.0) * self.words + usize::from(slot) / 64;
        self.busy[at] &= !(1 << (slot % 64));
        let place = usize::from(peer.0) * self.width as usize + usize::from(slot);
        if self.ack_at[place] != u64::MAX {
            self.ack_at[place] &= !SUCCEEDED;
        }
    }

    /// The table slot that last held wire slot `slot` of `peer`. A `slot` at or past `width` indexes a later peer's row, and a never-held slot reads 0; [`route`](ClientNamespace::route) accepts the routed request only when its peer, wire ID and operation equal the frame's, so neither reaches another request.
    fn route(&self, peer: PeerId, slot: u16) -> Option<u16> {
        self.routes
            .get(usize::from(peer.0) * self.width as usize + usize::from(slot))
            .copied()
    }

    fn place(&self, peer: PeerId, slot: u16) -> Option<(usize, usize, u64)> {
        let (peer, slot, width) = (usize::from(peer.0), usize::from(slot), self.width as usize);
        (slot < width && peer * width + slot < self.left.len()).then(|| {
            (
                peer * width + slot,
                peer * self.words + slot / 64,
                1 << (slot % 64),
            )
        })
    }

    fn named(
        &self,
        session: Admitted,
        header: &Header,
        operation: Operation,
    ) -> Option<(usize, usize, u64)> {
        let place = self.place(session.peer, RequestId::from_wire(header.request).slot())?;
        self.left[place.0][of(operation)]
            .is_some_and(|left| {
                left.wire == header.request && left.epoch == session.epoch && left.key == header.key
            })
            .then_some(place)
    }

    fn raise(&mut self, operation: Operation, word: usize, bits: u64) -> bool {
        let due = &mut self.due[word][of(operation)];
        let fresh = bits & !*due;
        *due |= bits;
        self.dues += fresh.count_ones();
        fresh != 0
    }

    fn lower(&mut self, operation: Operation, word: usize, bit: u64) {
        let due = &mut self.due[word][of(operation)];
        self.dues -= u32::from(*due & bit != 0);
        *due &= !bit;
    }

    fn leave(&mut self, left: Left) {
        let slot = RequestId::from_wire(left.wire).slot();
        let Some((at, word, bit)) = self.place(left.peer, slot) else {
            return;
        };
        // When `kept.wire != left.wire`, the ending GET preserves the slot's existing receipt.
        if left.operation == Operation::Get
            && self.receipts[at].is_some()
            && self.left[at][0].is_some_and(|kept| kept.wire != left.wire)
        {
            return;
        }
        let unanswered = left.operation == Operation::Put && left.serial == 0;
        if !(unanswered && self.left[at][of(Operation::Put)].is_some()) {
            self.lower(left.operation, word, bit);
            self.left[at][of(left.operation)] = Some(left);
            if left.operation == Operation::Get {
                self.receipts[at] = None;
                self.unwait(at, word, bit);
            }
        }
        if left.operation == Operation::Put {
            self.armed[word] |= bit;
            self.uploads[word] |= bit;
            // The owner may still hold the ended upload on this wire slot, so the next request passes over the slot while another is free and unmarked.
            self.refused[word] |= bit;
        }
    }

    fn answer(&mut self, session: Admitted, header: &Header, operation: Operation) -> bool {
        match self.named(session, header, operation) {
            Some((at, word, bit)) => {
                if operation == Operation::Put {
                    self.armed[word] &= !bit;
                } else {
                    self.unwait(at, word, bit);
                }
                self.raise(operation, word, bit)
            }
            None => false,
        }
    }

    fn wait(&mut self, left: Left, receipt: Receipt, due_us: u64) {
        let slot = RequestId::from_wire(left.wire).slot();
        if let Some((at, word, bit)) = self.place(left.peer, slot) {
            self.unwait(at, word, bit);
            self.receipts[at] = Some(receipt);
            self.ack_at[at] = due_us;
            self.kept[word] |= bit;
            self.waits += 1;
            self.ack_floor = self.ack_floor.min(due_us);
        }
    }

    fn receipt(&self, left: &Left) -> Option<Receipt> {
        let slot = RequestId::from_wire(left.wire).slot();
        let (at, ..) = self.place(left.peer, slot)?;
        self.receipts[at].filter(|_| self.left[at][0] == Some(*left))
    }

    fn unwait(&mut self, at: usize, word: usize, bit: u64) {
        if self.kept[word] & bit != 0 {
            self.kept[word] &= !bit;
            self.ack_at[at] = u64::MAX;
            self.waits -= 1;
            if self.waits == 0 {
                self.ack_floor = u64::MAX;
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn ripen(&mut self, now_us: u64) -> bool {
        let (width, mut raised, mut floor) = (self.width as usize, false, u64::MAX);
        for word in 0..self.kept.len() {
            let mut kept = self.kept[word];
            while kept != 0 {
                let (slot, bit) = (kept.trailing_zeros() as usize, kept.isolate_lowest_one());
                kept &= kept - 1;
                let at = word / self.words * width + word % self.words * 64 + slot;
                let due_us = self.due_us(at) & !SUCCEEDED;
                if due_us > now_us {
                    floor = floor.min(due_us);
                    continue;
                }
                self.kept[word] &= !bit;
                self.ack_at[at] = u64::MAX;
                self.waits -= 1;
                raised |= self.raise(Operation::Get, word, bit);
            }
        }
        self.ack_floor = floor;
        raised
    }

    fn heard(&mut self) -> bool {
        let mut raised = false;
        for word in 0..self.armed.len() {
            let armed = std::mem::take(&mut self.armed[word]);
            raised |= armed != 0 && self.raise(Operation::Put, word, armed);
        }
        raised
    }

    fn refused(&mut self, peer: PeerId) -> bool {
        let row = usize::from(peer.0) * self.words;
        let mut raised = false;
        for word in row..(row + self.words).min(self.uploads.len()) {
            let uploads = self.uploads[word];
            self.armed[word] &= !uploads;
            raised |= uploads != 0 && self.raise(Operation::Put, word, uploads);
        }
        raised
    }

    fn settle(&mut self, session: Admitted, header: &Header) {
        if let Some((at, word, bit)) = self.named(session, header, Operation::Put) {
            self.lower(Operation::Put, word, bit);
            self.armed[word] &= !bit;
            self.uploads[word] &= !bit;
            self.left[at][of(Operation::Put)] = None;
        }
    }

    fn take(&mut self) -> Option<Left> {
        if self.dues == 0 {
            return None;
        }
        let word = self.due.iter().position(|due| due[0] | due[1] != 0)?;
        let [gets, puts] = self.due[word];
        let bit = (gets | puts).trailing_zeros() as usize;
        let kind = usize::from(gets & 1 << bit == 0);
        self.due[word][kind] &= !(1 << bit);
        self.dues -= 1;
        self.left[word / self.words * self.width as usize + word % self.words * 64 + bit][kind]
    }

    fn unsend(&mut self, wire: u64) -> bool {
        let (slot, width) = (
            usize::from(RequestId::from_wire(wire).slot()),
            self.width as usize,
        );
        if slot >= width {
            return false;
        }
        let named = |left: Option<Left>| left.is_some_and(|left| left.wire == wire);
        let kept = self.left.iter().skip(slot).step_by(width);
        let found = kept.enumerate().find_map(|(peer, kept)| {
            let operation = [Operation::Get, Operation::Put]
                .into_iter()
                .find(|operation| named(kept[of(*operation)]))?;
            Some((peer, operation))
        });
        match found {
            Some((peer, operation)) => {
                self.raise(operation, peer * self.words + slot / 64, 1 << (slot % 64))
            }
            None => false,
        }
    }

    fn forget(&mut self) {
        self.left.fill([None; 2]);
        self.due.fill([0; 2]);
        self.armed.fill(0);
        self.uploads.fill(0);
        self.dues = 0;
        self.receipts.fill(None);
        self.ack_at.fill(u64::MAX);
        self.kept.fill(0);
        self.waits = 0;
        self.ack_floor = u64::MAX;
    }
}
