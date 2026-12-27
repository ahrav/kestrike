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

use std::collections::TryReserveError;

use crate::storage::EngineBudget;

use super::datagram::PeerId;
use super::fetch::{Fetch, FetchCoreError, Releases};
use super::frame::{Header, Status};
use super::namespace::{Operated, Operation};
use super::requests::{RequestId, RequestPressure, RequestTable};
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
        Wires::charge(table.peers(), Wires::width(table))
    }

    /// A namespace over the empty `table` and the board `releases`, charging [`charge`](Self::charge) bytes. It allocates its wire slots and ends the process where the allocator refuses them; [`room`](Self::room) and [`over`](Self::over) are the same namespace in two steps, for a caller that must be handed the refusal.
    ///
    /// # Errors
    ///
    /// `BoardInUse` when another live namespace holds `releases`, `Board` when it numbers fewer slots than `table`, or `Budget`; `budget` is unchanged on every error.
    pub fn new(
        table: RequestTable<R>,
        releases: &'p Releases,
        budget: &mut EngineBudget,
    ) -> Result<Self, FetchCoreError> {
        Self::build(table, releases, budget, Wires::new)
    }

    /// Room for the wire slots of a namespace over a table of `slots` slots and `peers` peers, each peer's live requests capped at `peer_cap`: seven reservations, of exactly the slots' routes, of the identities kept for the requests the client ended, of their due bits, and of the words of their busy bits, their refusal marks, their armed bits and their uploads' bits, which together ask the allocator for the bytes [`charge`](Self::charge) gives for that table.
    ///
    /// # Errors
    ///
    /// The allocator's refusal of one of the seven, with nothing kept.
    pub fn room(slots: u32, peers: u16, peer_cap: u32) -> Result<WiresRoom, TryReserveError> {
        Wires::room(peers, peer_cap.min(slots))
    }

    /// Whether `room` was reserved for a namespace over a table of `slots` slots and `peers` peers, each peer's live requests capped at `peer_cap`.
    pub(super) fn roomed(slots: u32, peers: u16, peer_cap: u32, room: &WiresRoom) -> bool {
        room.holds(peers, peer_cap.min(slots))
    }

    /// The namespace [`new`](Self::new) builds, with the same checks and the same charge, its wire slots filled into `room`, so the build allocates nothing. `room` is one reserved for `table`'s slots, peers and peer cap.
    ///
    /// # Errors
    ///
    /// As [`new`](Self::new), with `budget` unchanged and the room dropped.
    pub fn over(
        table: RequestTable<R>,
        releases: &'p Releases,
        room: WiresRoom,
        budget: &mut EngineBudget,
    ) -> Result<Self, FetchCoreError> {
        debug_assert!(
            room.holds(table.peers(), Wires::width(&table)),
            "the wire slots' room of another table"
        );
        Self::build(table, releases, budget, |_, _| Wires::filling(room))
    }

    /// The one body of both entries: the board's check, the charge and the attach, then the namespace over the wire slots `wires` gives for the table's peers and width, which is called behind them alone.
    fn build(
        table: RequestTable<R>,
        releases: &'p Releases,
        budget: &mut EngineBudget,
        wires: impl FnOnce(u16, u32) -> Wires,
    ) -> Result<Self, FetchCoreError> {
        debug_assert_eq!(table.census().live(), 0, "a namespace starts empty");
        releases.check(table.slots())?;
        budget
            .charge(Self::charge(&table).unwrap_or(usize::MAX))
            .map_err(FetchCoreError::Budget)?;
        releases.attach();
        let wires = wires(table.peers(), Wires::width(&table));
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

    /// Admission prefers the lowest free unmarked wire slot of `peer` below `cap` and falls back to the lowest free marked slot. `build` receives the selected wire ID.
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

/// The room of a namespace's wire slots, reserved ahead of the namespace and holding none of their values: what [`ClientNamespace::room`] gives and [`ClientNamespace::over`] fills.
pub struct WiresRoom {
    routes: Vec<u16>,
    left: Vec<[Option<Left>; 2]>,
    due: Vec<[u64; 2]>,
    /// The four blocks of one bit a wire slot: the busy bits, the refusal marks, the armed bits and the uploads' bits.
    bits: [Vec<u64>; 4],
    /// The peers and the wire slots a peer the room was reserved for.
    peers: u16,
    width: u32,
}

impl WiresRoom {
    /// Whether the room was reserved for `peers` peers of `width` wire slots each.
    fn holds(&self, peers: u16, width: u32) -> bool {
        (self.peers, self.width) == (peers, width)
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
}

fn of(operation: Operation) -> usize {
    match operation {
        Operation::Get => 0,
        Operation::Put => 1,
    }
}

impl Wires {
    /// Wire slots per peer: as many as one peer's live requests can hold.
    fn width<R>(table: &RequestTable<R>) -> u32 {
        table.peer_cap().min(table.slots())
    }

    fn charge(peers: u16, width: u32) -> Option<usize> {
        usize::from(peers).checked_mul(
            width as usize * (size_of::<u16>() + size_of::<[Option<Left>; 2]>())
                + 6 * width.div_ceil(64) as usize * size_of::<u64>(),
        )
    }

    fn new(peers: u16, width: u32) -> Self {
        let (slots, words) = Self::counts(peers, width);
        Self::over(
            width,
            vec![0; slots].into_boxed_slice(),
            vec![[None; 2]; slots].into_boxed_slice(),
            vec![[0; 2]; words].into_boxed_slice(),
            std::array::from_fn(|_| vec![0; words].into_boxed_slice()),
        )
    }

    /// The wire slots and the words of one bit a wire slot of `peers` peers of `width` wire slots each, which both constructors build from: the routes and the kept identities are one for each wire slot, and the busy bits, the refusal marks, the armed bits, the uploads' bits and the two words of due bits take that many words each.
    fn counts(peers: u16, width: u32) -> (usize, usize) {
        let peers = usize::from(peers);
        (peers * width as usize, peers * width.div_ceil(64) as usize)
    }

    /// Room for the wire slots of `peers` peers of `width` each: seven reservations, of exactly the routes, the kept identities, the due bits and the four blocks of one bit a wire slot.
    fn room(peers: u16, width: u32) -> Result<WiresRoom, TryReserveError> {
        let (count, words) = Self::counts(peers, width);
        let (mut routes, mut left, mut due) = (Vec::new(), Vec::new(), Vec::new());
        routes.try_reserve_exact(count)?;
        left.try_reserve_exact(count)?;
        due.try_reserve_exact(words)?;
        let mut bits: [Vec<u64>; 4] = Default::default();
        for block in &mut bits {
            block.try_reserve_exact(words)?;
        }
        Ok(WiresRoom {
            routes,
            left,
            due,
            bits,
            peers,
            width,
        })
    }

    /// The wire slots [`new`](Self::new) builds, filled into `room`, where they become the boxed slices as they stand, so the fill allocates nothing.
    fn filling(room: WiresRoom) -> Self {
        let WiresRoom {
            mut routes,
            mut left,
            mut due,
            mut bits,
            peers,
            width,
        } = room;
        let (count, words) = Self::counts(peers, width);
        routes.resize(count, 0);
        left.resize(count, [None; 2]);
        due.resize(words, [0; 2]);
        for block in &mut bits {
            block.resize(words, 0);
        }
        Self::over(
            width,
            routes.into_boxed_slice(),
            left.into_boxed_slice(),
            due.into_boxed_slice(),
            bits.map(Vec::into_boxed_slice),
        )
    }

    /// The wire slots over their blocks, with no slot held, none marked, no request kept and none due, which both constructors end in. `bits` holds the four blocks of one bit a wire slot: the busy bits, the refusal marks, the armed bits and the uploads' bits, in that order.
    fn over(
        width: u32,
        routes: Box<[u16]>,
        left: Box<[[Option<Left>; 2]]>,
        due: Box<[[u64; 2]]>,
        bits: [Box<[u64]>; 4],
    ) -> Self {
        let [busy, refused, armed, uploads] = bits;
        Self {
            width,
            words: width.div_ceil(64) as usize,
            routes,
            busy,
            refused,
            left,
            due,
            armed,
            uploads,
            dues: 0,
        }
    }

    /// The lowest unmarked wire slot of `peer` below `cap` that no live request holds, else the lowest marked one; `None` for a peer outside the table.
    fn free(&self, peer: PeerId, cap: u32) -> Option<u16> {
        let row = usize::from(peer.0) * self.words;
        let limit = self.width.min(cap);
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

    #[inline]
    fn hold(&mut self, peer: PeerId, slot: u16, table: u16) {
        let row = usize::from(peer.0) * self.words;
        let at = row + usize::from(slot) / 64;
        self.busy[at] |= 1 << (slot % 64);
        if self.refused[at] & 1 << (slot % 64) != 0 {
            self.refused[row..row + self.words].fill(0);
        }
        self.routes[usize::from(peer.0) * self.width as usize + usize::from(slot)] = table;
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
        let unanswered = left.operation == Operation::Put && left.serial == 0;
        if !(unanswered && self.left[at][of(Operation::Put)].is_some()) {
            self.lower(left.operation, word, bit);
            self.left[at][of(left.operation)] = Some(left);
        }
        if left.operation == Operation::Put {
            self.armed[word] |= bit;
            self.uploads[word] |= bit;
        }
    }

    fn answer(&mut self, session: Admitted, header: &Header, operation: Operation) -> bool {
        match self.named(session, header, operation) {
            Some((_, word, bit)) => {
                if operation == Operation::Put {
                    self.armed[word] &= !bit;
                }
                self.raise(operation, word, bit)
            }
            None => false,
        }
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
    }
}
