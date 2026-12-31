//! The product's `Sessions`, `KeyRing` and frame encoders make every frame.

super::binding::head_form! {
use std::collections::VecDeque;

use super::loads::{self, Answer, End, Planned};
use super::memory::{Inside, Port, Posted};
use super::ops::{Class, Compare, Op};
use super::peer::{
    ASK_AGAIN_US, BATCH, Form, GETS, LARGE, LaidLines, NEAR_NS, Phase, Prepares, READY, SMALL,
    Shared, Wire, seat, short,
};
use crate::net::{
    Bootstrap, Caps, Direction, FLOWS, FRAGMENT_LEN, FragmentGeometry, HEADER_LEN, HEADER_TAG_LEN,
    Header, KeyEntry, KeyRing, Kind, MAX_DATAGRAM, MAX_PACKED_GETS, PeerId, Role, Sessions, Status,
    encode, encode_with_body_crc, formed_ahead, frame_header, mac_input_for, parse, parse_apart,
    put_offset, put_pad, seal, sends_ahead,
};
use crate::storage::{Crc32c, EngineBudget};

const OWNER: PeerId = PeerId(0);
const GROUP: usize = BATCH as usize;
const EARLY: usize = 4;
const TAKES: usize = 4;
const RETRY_NS: u64 = 3_000_000;
const GREET_NS: u64 = 1_000_000_000;
/// The product's client waits this long for a fragment that a receipt leaves out before it sends it again.
const GAP_NS: u64 = 500_000;
/// The flag of a PUT PREPARE that leaves ahead of its AUTHORITY, as the product's frames state it.
const PUT_AHEAD: u8 = 0x01;
const WAIT_NS: u64 = 10_000_000_000;
/// The wait for the answer of an INVALIDATE, which is sent once.
const ONCE_NS: u64 = 1_000_000_000;
/// A piece of work ahead of its need begins only while the next send is at least this far away.
const CLEAR_NS: u64 = 2_500;
/// How far ahead of its instant a watched lane makes a first frame: longer than a processor stands still and than the lane's own work holds its thread.
const MADE_NS: u64 = 40_000;
/// Posted buffers that laying and sealing ahead leave for the frames of gets and of control and for the fills under way.
const KEPT: usize = 48;
const LAID: usize = 24;
/// A seal made ahead is used while fewer frames than this were sealed behind it: the owner drops a sequence that lies
/// further back than its session's window, which holds at least 64 more than the fragments of a grant.
const FRESH: u64 = 48;
static ZEROS: [u8; MAX_DATAGRAM] = [0; MAX_DATAGRAM];

struct Part {
    posted: Posted,
    /// The bytes of the datagram, and of the fragment that ends it.
    len: usize,
    body: usize,
    crc: u32,
    digest: [u8; 16],
    /// The send sequence of the heads that stand in the buffer.
    sealed: Option<u64>,
}

/// The fragments of one body from index `from` on, in posted buffers of the owner's pool.
pub(super) struct Laid {
    send: usize,
    cut: u32,
    from: u32,
    parts: VecDeque<Part>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Begin,
    Prepare,
    Ready,
}

struct Get {
    count: u32,
    allocation: u64,
    base: u32,
    seen: u32,
    acked: u32,
    burst: u32,
    advertised: u32,
    got: usize,
    like: bool,
    /// Bit `i` stands for fragment `base + i`.
    bits: u64,
}

impl Get {
    fn new(window: u32) -> Self {
        Self {
            count: 0,
            allocation: 0,
            base: 0,
            seen: 0,
            acked: 0,
            burst: 0,
            advertised: window,
            got: 0,
            like: true,
            bits: 0,
        }
    }
}

struct Hole {
    index: u32,
    /// Ahead of this instant a receipt that leaves the fragment out asks for it in vain.
    until: u64,
    /// Whether `until` ends the wait of a gap, behind which the fragment goes again.
    gap: bool,
}

pub(super) struct Put {
    step: Step,
    serial: u64,
    cut: u32,
    grant: u32,
    base: u32,
    sent: u32,
    laid: Option<Laid>,
    copied: bool,
    /// The fragments to hand over once more, lowest first: each was handed over, and no receipt has passed it.
    pub(super) again: Vec<u32>,
    /// The fragments that a receipt left out and none has passed.
    holes: Vec<Hole>,
    /// The least end of a gap's wait among the holes of the last receipt, or `u64::MAX`.
    gap: u64,
    /// The instant at which the fill's last control frame is due again.
    retry: u64,
    /// Whether the fill's PREPARE leaves with its BEGIN, flagged and under no serial.
    early: bool,
    /// Of an early fill's BEGIN and PREPARE, the frames still to send: 2 for both, 1 for the PREPARE.
    lead: u8,
    ahead: u32,
    behind: u64,
    whole: bool,
}

fn frames(whole: bool) -> [u16; 3] {
    if whole { [3, 3, 1] } else { [1, 1, 0] }
}

impl Put {
    pub(super) fn new((step, sent): (Step, u32), cut: u32, laid: Option<Laid>) -> Self {
        Self {
            step,
            serial: 0,
            cut,
            grant: 0,
            base: 0,
            sent,
            laid,
            copied: false,
            again: Vec::new(),
            holes: Vec::new(),
            gap: u64::MAX,
            retry: u64::MAX,
            early: false,
            lead: 0,
            ahead: 0,
            behind: 0,
            whole: false,
        }
    }

    fn windowed(&self) -> bool {
        self.ahead > 0 && self.lead == 0
    }

    /// Takes a receipt of `base` and `mask` at `now`, by the rule of the product's upload: bit `i` of the mask names
    /// fragment `base + 1 + i`. Each fragment left out below the highest one named waits `GAP_NS` from the first
    /// receipt that left it out, and a receipt that names it ends the wait. A later fragment of its own flow shows a
    /// loss, and the fragment goes again at once. One that went again is asked for once in `RETRY_NS`. The base is
    /// always left out.
    pub(super) fn receipt(&mut self, (base, mask): (u32, u64), now: u64) {
        if base > self.sent {
            return;
        }
        if base > self.base {
            self.retry = now + RETRY_NS;
        }
        let stands = base >= self.base;
        self.base = self.base.max(base);
        self.again.retain(|index| *index >= self.base);
        self.holes.retain(|hole| hole.index >= self.base);
        if !stands {
            return;
        }
        self.gap = u64::MAX;
        let named = u64::BITS - mask.leading_zeros();
        if named == 0 {
            return;
        }
        for index in base..(base + named + 1).min(self.sent) {
            let above = index - base;
            if above > 0 && mask & 1 << (above - 1) != 0 {
                self.holes.retain(|hole| hole.index != index || !hole.gap);
                continue;
            }
            let later = mask.checked_shr(above + FLOWS - 1).unwrap_or(0);
            let lost = (0..u64::BITS)
                .step_by(FLOWS as usize)
                .any(|bit| later & 1 << bit != 0);
            let known = self.holes.iter().position(|hole| hole.index == index);
            let at = known.unwrap_or_else(|| {
                self.holes.push(Hole {
                    index,
                    until: 0,
                    gap: false,
                });
                self.holes.len() - 1
            });
            let hole = &mut self.holes[at];
            if !lost && !hole.gap && now >= hole.until {
                (hole.gap, hole.until) = (true, now + GAP_NS);
            }
            if now >= hole.until || (lost && hole.gap) {
                self.repeat(at, now);
            } else if hole.gap {
                self.gap = self.gap.min(hole.until);
            }
        }
    }

    /// Owes the fragment of `holes[at]` again.
    fn repeat(&mut self, at: usize, now: u64) {
        let hole = &mut self.holes[at];
        (hole.gap, hole.until) = (false, now + RETRY_NS);
        if let Err(place) = self.again.binary_search(&hole.index) {
            self.again.insert(place, hole.index);
        }
    }

    /// Owes again each hole of the last receipt whose wait ended by `now`, and returns whether one did.
    pub(super) fn gap_ends(&mut self, now: u64) -> bool {
        if now < self.gap {
            return false;
        }
        self.gap = u64::MAX;
        for at in 0..self.holes.len() {
            let Hole { until, gap, .. } = self.holes[at];
            if gap && now >= until {
                self.repeat(at, now);
            } else if gap {
                self.gap = self.gap.min(until);
            }
        }
        !self.again.is_empty()
    }

    /// Whether the last control frame is due again at `now`. A granted fill then hands over each fragment that no
    /// receipt has passed as well.
    fn due_again(&mut self, now: u64) -> bool {
        if now < self.retry {
            return false;
        }
        self.retry = now + RETRY_NS;
        if self.step == Step::Begin && self.early {
            self.lead = 2;
            self.again = (0..self.sent).collect();
        }
        if self.step == Step::Ready {
            self.again = (self.base..self.sent).collect();
            self.holes.retain(|hole| !hole.gap);
            self.gap = u64::MAX;
        }
        true
    }
}

enum Work {
    Get(Get),
    Put(Put),
    Invalidate,
}

struct Flight {
    send: usize,
    planned: Planned,
    generation: u64,
    kind: usize,
    work: Work,
    due: bool,
    /// Whether the watcher has the first frame, and with it the instant at which that frame leaves.
    watched: bool,
    retries: u32,
    /// The frames of a get, or the fragments of a fill, handed over once more.
    again: u32,
    /// The instant from which a refused get asks again, or `u64::MAX` where none was refused.
    asks: u64,
    /// The requests by which a get was asked again behind a refusal.
    asked_again: u32,
    moved: u64,
    begun: u64,
    /// The planned instant, which the first frame leaves at or behind.
    instant: u64,
    sent: u64,
    first_data: u64,
    ready: u64,
    own: u64,
    ended: u64,
    wrote: u64,
    /// The frames of the send that were written into a posted buffer behind a clock reading ahead of `instant`.
    written_ahead: u16,
    /// When the latest clock reading is less than `instant`, `ahead` counts fill header writes to posted buffers, ring count increments for fill datagrams, and fill fragment handoffs, in that order.
    ahead: [u16; 3],
    /// `changed` records the body-relative offset of the byte changed in the fill's laid buffer.
    changed: Option<u32>,
}

/// The advance of a planted fault, which a case sets and the session's next send takes. Outside a test build the member holds no value: a member behind `#[cfg(test)]` among a macro's tokens is an element whose end the receipt verifier's census cannot read, so the member stands in both builds and its type differs.
#[cfg(test)]
pub(super) type EarlyNs = u64;
#[cfg(not(test))]
pub(super) type EarlyNs = ();

pub(super) struct Ahead<'e> {
    port: Port,
    crc: Crc32c,
    ring: KeyRing,
    sessions: Sessions,
    wire: &'e Wire,
    principal: u32,
    window: u32,
    bodies: &'e [u8],
    classes: &'e [Class],
    cuts: Vec<u32>,
    flights: Vec<Option<Flight>>,
    free: Vec<u16>,
    due: VecDeque<u16>,
    data: VecDeque<u16>,
    sealing: VecDeque<u16>,
    /// At most the least end of a gap's wait among the fills in flight.
    gap: u64,
    /// At most the least [`Flight::asks`] among the gets in flight.
    asks: u64,
    sequence: u64,
    generation: u64,
    spare: Vec<Posted>,
    laid: VecDeque<Laid>,
    laying: usize,
    lines: LaidLines,
    changes: bool,
    prepares: Prepares,
    /// The life that each PREPARE states for its object.
    ttl_ms: u32,
    /// The `put_ahead` word of the owner's session READY.
    takes: u16,
    cut_ahead: u16,
    greeted: u64,
    /// The owner's datagrams counted at the last look, and for each look that found new ones its count and its clock.
    seen: u64,
    stood: VecDeque<(u64, u64)>,
    pub(super) held: [u32; 3],
    ended: Vec<(usize, Answer)>,
    /// A planted fault: the session aims the first frame of its next send this far ahead of the send's planned instant.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "a case plants the advance and a test build reads it; outside one the member holds no value"
        )
    )]
    pub(super) early_ns: EarlyNs,
}

pub(super) fn status_end(status: u16) -> End {
    match Status::from_wire(status) {
        Some(Status::Missing | Status::Expired) => End::Miss,
        _ => End::Refused(u8::try_from(status).unwrap_or(u8::MAX)),
    }
}

fn posted(spare: &mut Vec<Posted>, inside: &mut Inside<'_>) -> Option<Posted> {
    spare.pop().or_else(|| inside.acquire())
}

impl<'e> Ahead<'e> {
    pub(super) fn new(
        (lane, port): (usize, Port),
        wire: &'e Wire,
        (bodies, classes): (&'e [u8], &'e [Class]),
        lines: LaidLines,
        (prepares, ttl_ms): (Prepares, u32),
    ) -> Result<Self, String> {
        let (principal, key) = &wire.peers[lane];
        let entry = [KeyEntry {
            principal: *principal,
            key,
        }];
        let mut budget = EngineBudget::new(usize::MAX);
        let ring = KeyRing::load(&[*principal], &entry, wire.epoch, &mut budget)
            .map_err(|refused| format!("the peer's key: {refused:?}"))?;
        let slots = wire.config.caps.slots.min(wire.requests()).max(1);
        let caps = Caps {
            slots,
            window: wire.config.caps.window.clamp(1, 64),
        };
        let nonce = crate::net::boot_nonce().map_err(|failed| format!("the nonce: {failed:?}"))?;
        let sessions = Sessions::new(Role::Client, nonce, caps, 1, &mut budget)
            .map_err(|refused| format!("the peer's session: {refused:?}"))?;
        let slots = u16::try_from(slots).map_err(|_| "the session's slots")?;
        Ok(Self {
            port,
            crc: Crc32c::detect(),
            ring,
            sessions,
            wire,
            principal: *principal,
            window: caps.window,
            bodies,
            classes,
            cuts: vec![FRAGMENT_LEN; classes.len()],
            flights: (0..slots).map(|_| None).collect(),
            free: (0..slots).rev().collect(),
            due: VecDeque::new(),
            data: VecDeque::new(),
            sealing: VecDeque::new(),
            gap: u64::MAX,
            asks: u64::MAX,
            sequence: 0,
            generation: 0,
            spare: Vec::new(),
            laid: VecDeque::new(),
            laying: 0,
            lines,
            changes: false,
            prepares,
            ttl_ms,
            takes: 0,
            cut_ahead: 0,
            greeted: 0,
            seen: 0,
            stood: VecDeque::new(),
            held: [0; 3],
            ended: Vec::new(),
            early_ns: EarlyNs::default(),
        })
    }

    pub(super) fn active(&self) -> bool {
        self.sessions.active(OWNER).is_some()
    }

    pub(super) fn closed(&self) -> bool {
        self.port.closed()
    }

    fn unsent(&self) -> bool {
        (self.flights.iter().flatten()).any(|flight| flight.sent == 0 && !flight.watched)
    }

    /// How far ahead of its instant this lane begins a send.
    fn near(&self) -> u64 {
        if self.port.watched() {
            MADE_NS
        } else {
            NEAR_NS
        }
    }

    pub(super) fn ended(&mut self) -> impl Iterator<Item = (usize, Answer)> + '_ {
        self.ended.drain(..)
    }

    /// Ends every request in flight unanswered.
    pub(super) fn abandon(&mut self) {
        for slot in 0..self.flights.len() {
            self.end(slot as u16, End::Unanswered, 0);
        }
    }

    pub(super) fn greet(&mut self, now: u64) {
        if self.active() || now.saturating_sub(self.greeted) < GREET_NS {
            return;
        }
        self.greeted = now;
        if let Ok(hello) = self.sessions.hello(OWNER) {
            self.bootstrap(hello);
        }
    }

    fn bootstrap(&mut self, step: Bootstrap) {
        let body = step.caps.body();
        let header = Header {
            principal: self.principal,
            key_epoch: self.ring.epoch(),
            owner_nonce: step.owner_nonce,
            client_nonce: step.client_nonce,
            sequence: step.sequence,
            epoch: step.epoch,
            datagram_len: body.len() as u32,
            ..frame_header(step.kind, 0, [0; 32])
        };
        let mut head = [0; HEADER_LEN];
        if encode(self.crc, &header, [&body, &[]], &mut head).is_err() {
            return;
        }
        let input = mac_input_for(
            &head,
            [&body, &[]],
            self.wire.endpoint,
            Direction::ClientToOwner,
        );
        let Some(tag) = input.and_then(|input| self.ring.tag(OWNER, &input)) else {
            return;
        };
        seal(&mut head, tag);
        let Ok(mut inside) = self.port.enter() else {
            return;
        };
        if let Some(mut to) = posted(&mut self.spare, &mut inside) {
            inside.write(&mut to, 0, &head);
            inside.write(&mut to, HEADER_LEN, &body);
            inside.hand(to, HEADER_LEN + body.len());
        }
    }

    /// `header` under the active session with the next send sequence.
    fn stamped(&mut self, header: Header) -> Option<Header> {
        let epoch = self.sessions.active(OWNER)?.epoch;
        let (owner_nonce, client_nonce) = self.sessions.nonces(OWNER)?;
        self.sequence = self.sessions.next_sequence(OWNER).ok()?;
        Some(Header {
            principal: self.principal,
            key_epoch: self.ring.epoch(),
            owner_nonce,
            client_nonce,
            sequence: self.sequence,
            epoch,
            ..header
        })
    }

    fn sealed(&mut self, header: Header) -> Option<[u8; HEADER_LEN]> {
        let header = self.stamped(header)?;
        let mut head = [0; HEADER_LEN];
        encode(self.crc, &header, [&[], &[]], &mut head).ok()?;
        let input = mac_input_for(
            &head,
            [&[], &[]],
            self.wire.endpoint,
            Direction::ClientToOwner,
        )?;
        let tag = self.ring.tag(OWNER, &input)?;
        seal(&mut head, tag);
        Some(head)
    }

    fn wire_id(slot: u16, generation: u64) -> u64 {
        u64::from(slot) << 48 | generation
    }

    /// The control frame the flight in `slot` sends next.
    fn control(&self, slot: u16, now: u64) -> Option<Header> {
        let flight = self.flights[usize::from(slot)]
            .as_ref()
            .filter(|flight| flight.due)?;
        let request = Self::wire_id(slot, flight.generation);
        let planned = &flight.planned;
        let class = self.classes[usize::from(planned.class)];
        let left = (flight.begun.saturating_add(WAIT_NS)).saturating_sub(now);
        let remaining_ms = left.div_ceil(1_000_000).clamp(1, u64::from(u32::MAX)) as u32;
        let shaped = |kind| Header {
            total: class.staged() as u64,
            metadata_len: class.metadata as u32,
            body_len: class.body as u32,
            count: FragmentGeometry::fragments(class.staged() as u64) as u32,
            ..frame_header(kind, request, planned.key)
        };
        Some(match &flight.work {
            Work::Get(get) if get.count == 0 => Header {
                metadata_len: class.metadata as u32,
                body_len: class.body as u32,
                grant: self.window,
                remaining_ms,
                ..frame_header(Kind::Get, request, planned.key)
            },
            Work::Get(get) => Header {
                allocation: get.allocation,
                index: get.base,
                grant: self.window + get.base,
                ..shaped(Kind::Ack)
            },
            Work::Put(put) if put.step == Step::Begin && put.lead != 1 => Header {
                remaining_ms,
                ..frame_header(Kind::PutBegin, request, planned.key)
            },
            Work::Put(put) => {
                let cut = if put.ahead > 0 { put.cut } else { FRAGMENT_LEN };
                Header {
                    flags: if put.step == Step::Begin {
                        PUT_AHEAD
                    } else {
                        0
                    },
                    allocation: put.serial,
                    remaining_ms: self.ttl_ms,
                    count: FragmentGeometry::cut_fragments(cut, class.staged() as u64) as u32,
                    grant: put.ahead.max(u32::from(put.whole)),
                    offset: u64::from(FRAGMENT_LEN - cut),
                    ..shaped(Kind::PutPrepare)
                }
            }
            Work::Invalidate => frame_header(Kind::Invalidate, request, planned.key),
        })
    }

    fn instant(&self, slot: u16) -> u64 {
        let flight = self.flights[usize::from(slot)].as_ref();
        flight.map_or(0, |flight| flight.instant)
    }

    fn owes(&mut self, slot: u16) {
        if let Some(flight) = self.flights[usize::from(slot)].as_mut()
            && !flight.due
        {
            flight.due = true;
            self.due.push_back(slot);
        }
    }

    fn wait(&mut self, instant: u64) -> Result<u64, String> {
        loop {
            let now = loads::clock().ok_or("the load's clock gave no reading")?;
            if now >= instant {
                return Ok(now);
            }
            self.look()?;
        }
    }

    /// Takes the planted advance for the first frame of the send in `slot`, 0 for any other frame.
    #[cfg(test)]
    fn planted(&mut self, slot: u16) -> u64 {
        let flight = self.flights[usize::from(slot)].as_ref();
        let first = flight.is_some_and(|flight| flight.sent == 0 && !flight.watched);
        if first {
            std::mem::take(&mut self.early_ns)
        } else {
            0
        }
    }

    /// Hands over the due control frames, a run of gets in one datagram as the client packs them.
    pub(super) fn flush(&mut self, now: u64) -> Result<(), String> {
        while let Some(&slot) = self.due.front() {
            let mut slots = [0; MAX_PACKED_GETS];
            let mut count = 0;
            for &slot in self.due.iter().take(MAX_PACKED_GETS) {
                let get = self
                    .control(slot, now)
                    .is_some_and(|header| header.kind == Kind::Get);
                if !get || self.instant(slot) > now {
                    break;
                }
                slots[count] = slot;
                count += 1;
            }
            if count == 0 {
                (slots[0], count) = (slot, 1);
            }
            let room =
                !self.spare.is_empty() || self.port.enter().is_ok_and(|inside| inside.posted() > 0);
            if !room {
                return Ok(());
            }
            let instant = self.instant(slot);
            #[cfg(test)]
            let instant = instant.saturating_sub(self.planted(slot));
            if self.hand_whole(slot, instant, now)? {
                self.due.pop_front();
                continue;
            }
            let mut heads = [[0; HEADER_LEN]; MAX_PACKED_GETS];
            let mut made = 0;
            for &slot in &slots[..count] {
                self.due.pop_front();
                let Some(header) = self.control(slot, now) else {
                    continue;
                };
                heads[made] = (self.sealed(header)).ok_or("the session made no frame")?;
                made += 1;
            }
            if made == 0 {
                continue;
            }
            let watched = self.port.watched();
            let (mut marks, mut marked) = ([0; MAX_PACKED_GETS], 0);
            if watched {
                for &slot in &slots[..count] {
                    if let Some(flight) = self.flights[usize::from(slot)].as_mut()
                        && !flight.watched
                    {
                        flight.watched = true;
                        marks[marked] = slot;
                        marked += 1;
                    }
                }
            }
            let led = |flight: &Flight| matches!(&flight.work, Work::Put(put) if put.step == Step::Begin && put.lead == 1);
            let timed =
                marked > 0 || watched && self.flights[usize::from(slot)].as_ref().is_some_and(led);
            // `opened` is this thread's clock reading before it writes the frames into a posted buffer. It is `None` for the first frames of a watched lane, which the watcher writes.
            let opened = match (watched, timed) {
                (false, _) => Some(self.wait(instant)?),
                (true, false) => loads::clock(),
                (true, true) => None,
            };
            let Ok(mut inside) = self.port.enter() else {
                return Ok(());
            };
            let mut to = posted(&mut self.spare, &mut inside).ok_or("a posted buffer")?;
            let bytes = heads[..made].as_flattened();
            if timed {
                inside.hand_at(to, bytes, instant, &marks[..marked]);
            } else {
                inside.write(&mut to, 0, bytes);
                inside.hand(to, bytes.len());
            }
            drop(inside);
            let at = loads::clock().unwrap_or(now);
            for &slot in &slots[..count] {
                let mut prepare_owed = false;
                if let Some(flight) = self.flights[usize::from(slot)].as_mut() {
                    if opened.is_some_and(|opened| opened < flight.instant) {
                        flight.written_ahead = flight.written_ahead.saturating_add(1);
                        if matches!(flight.work, Work::Put(_)) {
                            for count in &mut flight.ahead[..2] {
                                *count = count.saturating_add(1);
                            }
                        }
                    }
                    flight.due = false;
                    flight.moved = at.max(instant);
                    if !watched && flight.sent == 0 {
                        flight.sent = at;
                        flight.wrote = opened.unwrap_or_default();
                    }
                    if let Work::Put(put) = &mut flight.work {
                        put.retry = at.max(instant) + RETRY_NS;
                        if put.step == Step::Begin && put.lead > 0 {
                            put.lead -= 1;
                            prepare_owed = put.lead == 1;
                            if put.windowed() {
                                put.behind = self.port.timed_laid();
                                self.data.push_back(slot);
                            }
                        }
                    }
                    if let Work::Get(get) = &mut flight.work {
                        get.advertised = self.window + get.base;
                        get.acked = get.base;
                        if get.count != 0 && get.base == get.count {
                            let end = match get.like {
                                true => End::Hit,
                                false => End::Unlike,
                            };
                            let took = flight.ended;
                            self.end(slot, end, took);
                        }
                    }
                }
                if prepare_owed {
                    self.owes(slot);
                }
            }
        }
        Ok(())
    }

    fn hand_whole(&mut self, slot: u16, instant: u64, now: u64) -> Result<bool, String> {
        let place = usize::from(slot);
        let whole = |flight: &Flight| matches!(&flight.work, Work::Put(put) if put.whole && put.early && put.sent == 0);
        if !self.flights[place].as_ref().is_some_and(whole) {
            return Ok(false);
        }
        let open = self.open_buffers();
        let Some(Flight {
            planned,
            generation,
            work: Work::Put(put),
            ..
        }) = &mut self.flights[place]
        else {
            return Ok(false);
        };
        let bare = (put.laid.as_ref()).is_none_or(|laid| laid.parts.is_empty());
        if open < 2 + usize::from(bare) {
            (put.early, put.lead) = (false, 0);
            return Ok(false);
        }
        let (planned, request) = (*planned, Self::wire_id(slot, *generation));
        let mut parts = put.laid.take().map(|laid| laid.parts).unwrap_or_default();
        if bare {
            parts.extend(self.lay(&planned, FRAGMENT_LEN, 0));
        }
        let unmade = "the session made no frame";
        let mut heads = [[0; HEADER_LEN]; 2];
        for (lead, head) in [2, 1].into_iter().zip(&mut heads) {
            if let Some(Flight {
                work: Work::Put(put),
                ..
            }) = &mut self.flights[place]
            {
                put.lead = lead;
            }
            let header = self.control(slot, now).ok_or(unmade)?;
            *head = self.sealed(header).ok_or(unmade)?;
        }
        let part = parts.front_mut().ok_or(unmade)?;
        let mut head = [self.headed((request, 0), &planned, (FRAGMENT_LEN, 0), part)?];
        let [tag, ..] = self.tags(&mut head, &[0], &parts)?;
        let mut first = [0; HEADER_LEN + HEADER_TAG_LEN];
        first[..HEADER_LEN].copy_from_slice(&head[0]);
        first[HEADER_LEN..].copy_from_slice(&tag);
        let part = parts.pop_front().ok_or(unmade)?;
        let watched = self.port.watched();
        let opened = match watched {
            true => None,
            false => Some(self.wait(instant)?),
        };
        let Ok(mut inside) = self.port.enter() else {
            return Ok(true);
        };
        let marks: [&[u16]; 2] = [&[slot], &[]];
        for (head, marks) in heads.iter().zip(marks) {
            let mut to = posted(&mut self.spare, &mut inside).ok_or("a posted buffer")?;
            if watched {
                inside.hand_at(to, head, instant, marks);
            } else {
                inside.write(&mut to, 0, head);
                inside.hand(to, HEADER_LEN);
            }
        }
        let mut to = part.posted;
        if watched {
            inside.hand_fragment_at(to, (&first, part.len), instant, slot);
        } else {
            inside.write(&mut to, 0, &first);
            inside.hand(to, part.len);
        }
        drop(inside);
        let at = loads::clock().unwrap_or(now);
        let Some(flight) = &mut self.flights[place] else {
            return Ok(true);
        };
        if opened.is_some_and(|opened| opened < flight.instant) {
            let early = frames(true);
            flight.written_ahead = flight.written_ahead.saturating_add(early[0]);
            for (count, more) in flight.ahead.iter_mut().zip(early) {
                *count = count.saturating_add(more);
            }
        }
        flight.due = false;
        flight.moved = at.max(instant);
        flight.watched = watched;
        if let Some(opened) = opened {
            (flight.sent, flight.first_data, flight.wrote) = (at, at, opened);
        }
        if let Work::Put(put) = &mut flight.work {
            (put.lead, put.sent, put.copied) = (0, 1, bare);
            put.retry = at.max(instant) + RETRY_NS;
        }
        Ok(true)
    }

    pub(super) fn start(
        &mut self,
        (send, planned): (usize, Planned),
        kind: usize,
        (now, instant): (u64, u64),
    ) -> bool {
        let Some(slot) = self.free.pop() else {
            return false;
        };
        self.generation += 1;
        self.port.unmark(slot);
        let mut changed = None;
        let work = match planned.op {
            Op::Get => Work::Get(Get::new(self.window)),
            Op::Fill => {
                let here = self.laid.iter().position(|laid| laid.send == send);
                let mut laid = here.and_then(|at| self.laid.remove(at));
                self.laying = self.laying.max(send + 1);
                if self.changes
                    && now < instant
                    && let Some(laid) = &mut laid
                {
                    changed = self.change(laid, &planned);
                    self.changes = changed.is_none();
                }
                let cut = self.cuts[usize::from(planned.class)];
                let class = self.classes[usize::from(planned.class)];
                let total = class.staged() as u64;
                let fragments = FragmentGeometry::fragments(total) as u32;
                let (whole, lengths) = sends_ahead(self.takes, fragments);
                let stated = u32::from(self.takes >> 8).min(self.window);
                let first = FragmentGeometry::ahead_first(self.cut_ahead, total);
                let (cut, ahead) = match (self.prepares, first) {
                    (Prepares::Window | Prepares::Whole, Some(first))
                        if stated > 1 && fragments >= 2 =>
                    {
                        let count = FragmentGeometry::cut_fragments(first, total) as u32;
                        (first, stated.min(count))
                    }
                    _ => (cut, 0),
                };
                let mut put = Put::new((Step::Begin, 0), cut, laid);
                put.whole = whole;
                put.early = whole || ahead > 0 || lengths && self.prepares == Prepares::Begin;
                put.lead = if put.early { 2 } else { 0 };
                (put.ahead, put.grant) = (ahead, ahead);
                Work::Put(put)
            }
            Op::Invalidate => Work::Invalidate,
        };
        self.held[kind] += 1;
        self.flights[usize::from(slot)] = Some(Flight {
            send,
            planned,
            generation: self.generation,
            kind,
            work,
            due: false,
            watched: false,
            retries: 0,
            again: 0,
            asks: u64::MAX,
            asked_again: 0,
            moved: now,
            begun: now,
            instant,
            sent: 0,
            first_data: 0,
            ready: 0,
            own: 0,
            ended: 0,
            written_ahead: 0,
            ahead: [0; 3],
            wrote: 0,
            changed,
        });
        self.owes(slot);
        true
    }

    /// When `laid.from == 0`, `change` attempts to write the complement of the planned body byte at `part.body / 2` into the first part's posted payload. It returns that body-relative offset on success and `None` otherwise.
    fn change(&mut self, laid: &mut Laid, planned: &Planned) -> Option<u32> {
        if laid.from != 0 {
            return None;
        }
        let part = laid.parts.front_mut()?;
        let at = part.body / 2;
        let byte = *Self::body(self.bodies, planned).get(at)?;
        let mut inside = self.port.enter().ok()?;
        let place = part.len - part.body + at;
        (inside.write(&mut part.posted, place, &[!byte])).then_some(at as u32)
    }

    fn end(&mut self, slot: u16, end_kind: End, end: u64) {
        let Some(flight) = self.flights[usize::from(slot)].take() else {
            return;
        };
        let mut copied = false;
        let mut ahead = flight.ahead;
        let fill = matches!(flight.work, Work::Put(_));
        let with_prepare = matches!(&flight.work, Work::Put(put) if put.early);
        let whole = matches!(&flight.work, Work::Put(put) if put.early && put.whole);
        if let Work::Put(put) = flight.work {
            copied = put.copied;
            let parts = put.laid.into_iter().flat_map(|laid| laid.parts);
            self.spare.extend(parts.map(|part| part.posted));
        }
        self.held[flight.kind] -= 1;
        self.free.push(slot);
        let sent = if flight.watched {
            self.port.left(slot)
        } else {
            flight.sent
        };
        let wrote = self.port.wrote(slot);
        let first_data = match flight.first_data {
            0 if flight.watched => self.port.fragment_left(slot),
            at => at,
        };
        let early = match flight.watched && wrote != 0 && wrote < flight.instant {
            true => frames(whole),
            false => [0; 3],
        };
        if fill {
            // The watcher writes the first frame and raises the ring's count after its reading `wrote`.
            for (count, more) in ahead.iter_mut().zip(early) {
                *count = count.saturating_add(more);
            }
        }
        self.ended.push((
            flight.send,
            Answer {
                sent,
                wrote: if flight.watched { wrote } else { flight.wrote },
                first_data,
                end,
                own: flight.own,
                waited: false,
                copied,
                again: flight.again,
                asked_again: flight.asked_again,
                written_ahead: flight.written_ahead.saturating_add(early[0]),
                ahead,
                changed: flight.changed,
                with_prepare,
                with_data: whole,
                end_kind,
            },
        ));
    }
}

enum Taken {
    Nothing,
    Data(u16),
    Control(usize),
}

impl<'e> Ahead<'e> {
    fn body(bodies: &'e [u8], planned: &Planned) -> &'e [u8] {
        let (at, len) = (planned.body.0 as usize, planned.body.1 as usize);
        bodies
            .get(at..)
            .and_then(|rest| rest.get(..len))
            .unwrap_or(&[])
    }

    /// Notes the clock for the datagrams that entered the ring since the last look. A datagram's time is the reading that
    /// follows the count in which it first stood, so work on earlier ones adds nothing to it.
    pub(super) fn look(&mut self) -> Result<(), String> {
        let sent = self.port.sent();
        if sent != self.seen {
            self.seen = sent;
            let at = loads::clock().ok_or("the load's clock gave no reading")?;
            self.stood.push_back((sent, at));
        }
        Ok(())
    }

    /// Takes up to `TAKES` of the datagrams that the last look counted.
    pub(super) fn receive(&mut self) -> Result<bool, String> {
        let mut control = [0; 1024];
        let mut taken = 0;
        let mut touched = [None; TAKES];
        while taken < TAKES {
            self.look()?;
            let read = self.port.carried().1;
            while self.stood.front().is_some_and(|(sent, _)| *sent <= read) {
                self.stood.pop_front();
            }
            let Some(&(_, took)) = self.stood.front() else {
                break;
            };
            let Self {
                port,
                crc,
                ring,
                flights,
                bodies,
                wire,
                ..
            } = self;
            let Ok(mut inside) = port.enter() else {
                return Ok(false);
            };
            let read = inside.take(|pieces| {
                let Some(head) = pieces[0].first_chunk::<HEADER_LEN>() else {
                    return Taken::Nothing;
                };
                if head[crate::net::KIND_AT] != Kind::Data as u8 {
                    let mut len = 0;
                    for piece in pieces {
                        let Some(to) = control.get_mut(len..len + piece.len()) else {
                            return Taken::Nothing;
                        };
                        to.copy_from_slice(piece);
                        len += piece.len();
                    }
                    return Taken::Control(len);
                }
                let len = pieces[0].len() - HEADER_LEN + pieces[1].len() + pieces[2].len();
                let Some(frame) = (ZEROS.get(..len)).and_then(|rest| parse_apart(*crc, head, rest))
                else {
                    return Taken::Nothing;
                };
                let header = frame.header();
                let slot = (header.request >> 48) as u16;
                let named = flights.get_mut(usize::from(slot)).and_then(Option::as_mut);
                let Some(flight) = named.filter(|flight| {
                    Self::wire_id(slot, flight.generation) == header.request
                        && flight.planned.key == header.key
                }) else {
                    return Taken::Nothing;
                };
                let Work::Get(get) = &mut flight.work else {
                    return Taken::Nothing;
                };
                flight.moved = took;
                flight.retries = 0;
                let bit = header.index.checked_sub(get.base).filter(|bit| *bit < 64);
                let Some(bit) = bit.filter(|bit| get.bits & 1 << bit == 0) else {
                    return Taken::Data(slot);
                };
                let want = Self::body(bodies, &flight.planned);
                let mut at = u64::from(header.index) * u64::from(FRAGMENT_LEN);
                if flight.planned.compare == Compare::Whole {
                    let whole = pieces.concat();
                    let verified = parse(*crc, &whole, false).ok().is_some_and(|frame| {
                        let direction = Direction::OwnerToClient;
                        ring.authenticate(&frame, OWNER, wire.endpoint, direction)
                            .is_ok()
                            && frame.check_body(*crc).is_ok()
                    });
                    get.like &= verified;
                }
                for piece in [&pieces[0][HEADER_LEN..], pieces[1], pieces[2]] {
                    let same = loads::alike(flight.planned.compare, want, at as usize, piece).0;
                    get.like &= same;
                    at += piece.len() as u64;
                }
                get.got += len;
                get.count = header.count;
                get.allocation = header.allocation;
                get.bits |= 1 << bit;
                get.seen = get.seen.max(header.index + 1);
                get.burst = get.burst.max(get.seen - get.acked);
                let run = get.bits.trailing_ones();
                get.bits = get.bits.checked_shr(run).unwrap_or(0);
                get.base += run;
                if get.base == get.count {
                    get.like &= get.got == want.len();
                    flight.ended = took;
                }
                Taken::Data(slot)
            });
            drop(inside);
            match read {
                None => break,
                Some(Taken::Nothing) => {}
                Some(Taken::Data(slot)) => touched[taken] = Some(slot),
                Some(Taken::Control(len)) => self.control_frame(&control[..len], took),
            }
            taken += 1;
        }
        for slot in touched.into_iter().flatten() {
            let window = self.window;
            let owes = self.flights[usize::from(slot)]
                .as_ref()
                .is_some_and(|flight| {
                    let Work::Get(get) = &flight.work else {
                        return false;
                    };
                    let grant = window + get.base;
                    get.base == get.count
                        || (grant > get.advertised
                            && (get.advertised.saturating_sub(get.seen) <= get.burst
                                || (get.advertised < get.count && grant >= get.count)))
                });
            if owes {
                self.owes(slot);
            }
        }
        Ok(taken > 0)
    }

    fn control_frame(&mut self, bytes: &[u8], took: u64) {
        let Ok(frame) = parse(self.crc, bytes, false) else {
            return;
        };
        let (endpoint, direction) = (self.wire.endpoint, Direction::OwnerToClient);
        let Ok(verified) = self.ring.authenticate(&frame, OWNER, endpoint, direction) else {
            return;
        };
        let header = frame.header();
        match header.kind {
            Kind::Challenge => {
                if let Ok(confirm) = self.sessions.on_challenge(&verified) {
                    self.bootstrap(confirm);
                }
                return;
            }
            Kind::Ready => {
                if self.sessions.on_ready(&verified).is_ok() {
                    (self.takes, self.cut_ahead) =
                        (formed_ahead(header.put_ahead), header.cut_ahead);
                }
                return;
            }
            kind if kind.is_ownership() => return,
            _ => {}
        }
        if self.sessions.admit(&verified).is_err() {
            return;
        }
        let slot = (header.request >> 48) as u16;
        let named = (self.flights.get_mut(usize::from(slot))).and_then(Option::as_mut);
        let Some(flight) = named.filter(|flight| {
            Self::wire_id(slot, flight.generation) == header.request
                && flight.planned.key == header.key
        }) else {
            return;
        };
        flight.moved = took;
        flight.retries = 0;
        let class = usize::from(flight.planned.class);
        match (&mut flight.work, header.kind) {
            (Work::Get(get), Kind::Error)
                if get.count == 0 && Status::from_wire(header.status).is_some_and(short) =>
            {
                flight.asks = took.saturating_add(ASK_AGAIN_US * 1_000);
                self.asks = self.asks.min(flight.asks);
            }
            (Work::Get(_), Kind::Error) => self.end(slot, status_end(header.status), took),
            (Work::Invalidate, Kind::Invalidated) => self.end(slot, End::Stored, took),
            (Work::Put(put), Kind::PutAuthority) if put.step == Step::Begin => {
                put.serial = header.allocation;
                put.step = Step::Prepare;
                let prepared = put.early && put.lead == 0;
                if !prepared {
                    self.owes(slot);
                }
                self.sealing.push_back(slot);
            }
            (Work::Put(put), Kind::PutReady) => {
                let unnamed = put.early && put.step == Step::Begin && put.lead == 0;
                if unnamed {
                    (put.serial, put.step) = (header.allocation, Step::Prepare);
                    self.sealing.push_back(slot);
                }
                if put.step == Step::Prepare {
                    put.retry = took + RETRY_NS;
                    put.step = Step::Ready;
                    put.cut = FRAGMENT_LEN - header.offset as u32;
                    flight.ready = took;
                    self.cuts[class] = put.cut;
                    if (put.whole || put.ahead > 0) && header.flags & PUT_AHEAD == 0 {
                        put.again = (put.base..put.sent).collect();
                    }
                }
                put.grant = put.grant.max(header.grant);
                self.data.push_back(slot);
            }
            (Work::Put(put), Kind::PutAck) if put.step == Step::Ready => {
                put.grant = put.grant.max(header.grant);
                put.receipt((header.index, header.offset), took);
                self.gap = self.gap.min(put.gap);
                flight.due = false;
                self.data.push_back(slot);
            }
            (Work::Put(_), Kind::PutResult) => self.end(slot, End::Stored, took),
            (Work::Put(put), Kind::PutError)
                if put.step == Step::Begin || header.allocation != 0 =>
            {
                self.end(slot, status_end(header.status), took);
            }
            _ => {}
        }
    }

    /// Lays fragment `index` of `planned`'s body, cut at `cut`, into a posted buffer where its datagram carries it.
    fn lay(&mut self, planned: &Planned, cut: u32, index: u32) -> Option<Part> {
        let body = Self::body(self.bodies, planned);
        let total = body.len() as u64;
        let range = FragmentGeometry::cut_fragment(cut, index, total);
        let count = FragmentGeometry::cut_fragments(cut, total) as u32;
        let pad = put_pad(put_offset(range.start, cut), count);
        let bytes = &body[range.start as usize..range.end as usize];
        let nonces = self.sessions.nonces(OWNER)?;
        let mut inside = self.port.enter().ok()?;
        let mut to = posted(&mut self.spare, &mut inside)?;
        let at = HEADER_LEN + HEADER_TAG_LEN;
        inside.write(&mut to, at, &ZEROS[..pad]);
        inside.write(&mut to, at + pad, bytes);
        if self.lines == LaidLines::Memory {
            inside.push_out(&to, at, pad + bytes.len());
        }
        drop(inside);
        let endpoint = self.wire.endpoint;
        let digest = (self.ring).data_digest(OWNER, endpoint, nonces, [bytes, &[]])?;
        Some(Part {
            posted: to,
            len: at + pad + bytes.len(),
            body: bytes.len(),
            sealed: None,
            crc: self.crc.checksum(bytes),
            digest,
        })
    }

    fn fresh(&self, part: &Part) -> bool {
        (part.sealed).is_some_and(|sequence| self.sequence - sequence < FRESH)
    }

    /// The head of the frame that carries fragment `index` of `planned`'s body, laid in `part`, for the request and
    /// the serial of `of`. It takes the session's next sequence.
    fn headed(
        &mut self,
        (request, serial): (u64, u64),
        planned: &Planned,
        (cut, index): (u32, u32),
        part: &mut Part,
    ) -> Result<[u8; HEADER_LEN], String> {
        let class = self.classes[usize::from(planned.class)];
        let body = Self::body(self.bodies, planned);
        let total = body.len() as u64;
        let range = FragmentGeometry::cut_fragment(cut, index, total);
        let bytes = &body[range.start as usize..range.end as usize];
        let header = Header {
            flags: if serial == 0 { PUT_AHEAD } else { 0 },
            allocation: serial,
            total,
            metadata_len: class.metadata as u32,
            body_len: class.body as u32,
            count: FragmentGeometry::cut_fragments(cut, total) as u32,
            index,
            offset: put_offset(range.start, cut),
            datagram_len: bytes.len() as u32,
            ..frame_header(Kind::PutData, request, planned.key)
        };
        let header = self.stamped(header).ok_or("the session made no frame")?;
        let mut head = [0; HEADER_LEN];
        encode_with_body_crc(self.crc, &header, [bytes, &[]], part.crc, &mut head)
            .map_err(|refused| format!("a fragment's frame: {refused:?}"))?;
        part.sealed = Some(header.sequence);
        Ok(head)
    }

    /// Hands over once more up to `GROUP` of the fragments that the fill in `slot` owes again, each laid anew, since
    /// the owner took the buffer of the first. Returns whether one went.
    fn hand_again(&mut self, slot: u16) -> Result<bool, String> {
        let Some(flight) = self.flights[usize::from(slot)].as_mut() else {
            return Ok(false);
        };
        let (planned, request) = (flight.planned, Self::wire_id(slot, flight.generation));
        let Work::Put(put) = &mut flight.work else {
            return Ok(false);
        };
        let (cut, serial) = (put.cut, put.serial);
        let owed: Vec<u32> = put.again.iter().copied().take(GROUP).collect();
        let (mut parts, mut heads) = (VecDeque::new(), [[0; HEADER_LEN]; GROUP]);
        for &index in &owed {
            let Some(mut part) = self.lay(&planned, cut, index) else {
                break;
            };
            heads[parts.len()] =
                self.headed((request, serial), &planned, (cut, index), &mut part)?;
            parts.push_back(part);
        }
        let made = parts.len();
        let places: [usize; GROUP] = std::array::from_fn(|at| at);
        self.tag_parts(&mut heads[..made], &places[..made], &mut parts)?;
        let Ok(mut inside) = self.port.enter() else {
            return Ok(false);
        };
        for part in parts {
            inside.hand(part.posted, part.len);
        }
        drop(inside);
        if let Some(flight) = self.flights[usize::from(slot)].as_mut() {
            flight.again += made as u32;
            let changed_part_anew = flight.changed.is_some() && owed[..made].contains(&0);
            if let Work::Put(put) = &mut flight.work {
                put.again.drain(..made);
                put.copied |= changed_part_anew;
            }
        }
        Ok(made > 0)
    }

    /// Seals up to `GROUP` of the first `within` fragments that the fill in `slot` sends next, where no fresh seal stands, and lays those that lie in no buffer. Returns whether it sealed one.
    fn seal_parts(&mut self, slot: u16, within: u32, most: usize) -> Result<bool, String> {
        let Some(flight) = self.flights[usize::from(slot)].as_mut() else {
            return Ok(false);
        };
        let planned = flight.planned;
        let request = Self::wire_id(slot, flight.generation);
        let put = match &mut flight.work {
            Work::Put(put) if put.step != Step::Begin || put.windowed() => put,
            _ => return Ok(false),
        };
        let (cut, first, serial) = (put.cut, put.sent, put.serial);
        let within = match put.step {
            Step::Begin => within.min(put.grant.saturating_sub(first)),
            _ => within,
        };
        let laid = put.laid.take();
        let mut copied = false;
        let mut unsent = false;
        let mut laid = match laid {
            Some(laid) if laid.cut == cut && laid.from == first => laid,
            other => {
                unsent = other.as_ref().is_some_and(|laid| laid.from == 0);
                let parts = other.into_iter().flat_map(|laid| laid.parts);
                self.spare.extend(parts.map(|part| part.posted));
                Laid {
                    send: 0,
                    cut,
                    from: first,
                    parts: VecDeque::new(),
                }
            }
        };
        let total = u64::from(planned.body.1);
        let count = FragmentGeometry::cut_fragments(cut, total) as u32;
        let end = within.min(count.saturating_sub(first)) as usize;
        let mut heads = [[0; HEADER_LEN]; GROUP];
        let mut places = [0; GROUP];
        let (mut made, mut at) = (0, 0);
        while made < most.min(GROUP) && at < end {
            let index = first + at as u32;
            if at == laid.parts.len() {
                copied = true;
                match self.lay(&planned, cut, index) {
                    Some(part) => laid.parts.push_back(part),
                    None => break,
                }
            }
            if self.fresh(&laid.parts[at]) {
                at += 1;
                continue;
            }
            let of = (request, serial);
            heads[made] = self.headed(of, &planned, (cut, index), &mut laid.parts[at])?;
            places[made] = at;
            made += 1;
            at += 1;
        }
        self.tag_parts(&mut heads[..made], &places[..made], &mut laid.parts)?;
        if let Some(flight) = self.flights[usize::from(slot)].as_mut() {
            // `moved` is a clock reading taken before `tag_parts` wrote these headers.
            if flight.moved < flight.instant {
                flight.ahead[0] = flight.ahead[0].saturating_add(made as u16);
            }
            if unsent && flight.changed.take().is_some() {
                self.changes = true;
            }
            if let Work::Put(put) = &mut flight.work {
                put.copied |= copied;
                put.laid = Some(laid);
            }
        }
        Ok(made > 0)
    }

    /// Tags `heads` and writes each into the buffer of the part that `places` names.
    fn tag_parts(
        &mut self,
        heads: &mut [[u8; HEADER_LEN]],
        places: &[usize],
        parts: &mut VecDeque<Part>,
    ) -> Result<(), String> {
        let tags = self.tags(heads, places, parts)?;
        let Ok(mut inside) = self.port.enter() else {
            return Ok(());
        };
        for ((head, tag), &place) in heads.iter().zip(&tags).zip(places) {
            let posted = &mut parts[place].posted;
            inside.write(posted, 0, head);
            inside.write(posted, HEADER_LEN, tag);
        }
        Ok(())
    }

    fn tags(
        &self,
        heads: &mut [[u8; HEADER_LEN]],
        places: &[usize],
        parts: &VecDeque<Part>,
    ) -> Result<[[u8; HEADER_TAG_LEN]; GROUP], String> {
        let unmade = "a fragment's tag was not made";
        let travels = (self.wire.endpoint, Direction::ClientToOwner);
        let mut inputs = heads.iter().zip(places).map(|(head, &place)| {
            let part = &parts[place];
            self.ring
                .mac_input_digested(head, part.body, travels, &part.digest)
        });
        let mut tags = [[0; HEADER_TAG_LEN]; GROUP];
        let Some(first) = inputs.next() else {
            return Ok(tags);
        };
        let mut made = [first.ok_or(unmade)?; GROUP];
        for (to, input) in made[1..].iter_mut().zip(inputs) {
            *to = input.ok_or(unmade)?;
        }
        let (ring, to) = (&self.ring, &mut tags[..places.len()]);
        ring.tags(OWNER, &made[..places.len()], to).ok_or(unmade)?;
        for (head, tag) in heads.iter_mut().zip(&*to) {
            seal(head, *tag);
        }
        ring.header_tags(OWNER, self.wire.endpoint, heads, to)
            .ok_or(unmade)?;
        Ok(tags)
    }

    /// Whether work ahead of its need may take a posted buffer. A body laid ahead keeps its buffers until its turn, and a fill whose
    /// grant stands takes its own from the same ones.
    fn roomy(&mut self) -> bool {
        self.open_buffers() > KEPT
    }

    fn open_buffers(&mut self) -> usize {
        let posted = self.port.enter().map_or(0, |inside| inside.posted());
        posted + self.spare.len()
    }

    /// Seals fragments of the oldest fill whose serial is known, ahead of the grant that lets them go.
    pub(super) fn seal_ahead(&mut self) -> Result<bool, String> {
        if !self.roomy() {
            return Ok(false);
        }
        while let Some(&slot) = self.sealing.front() {
            if self.seal_parts(slot, self.window, EARLY)? {
                return Ok(true);
            }
            self.sealing.pop_front();
        }
        Ok(false)
    }

    /// Hands over the fragments that the oldest granted fill has sealed, behind sealing up to `GROUP` of them where the next one is not.
    pub(super) fn data(&mut self) -> Result<bool, String> {
        let Some(&slot) = self.data.front() else {
            return Ok(false);
        };
        let waits = |flight: &Flight| match &flight.work {
            Work::Put(put) if put.step == Step::Begin => {
                put.lead > 0 || !self.port.timed_left(put.behind)
            }
            _ => false,
        };
        if self.flights[usize::from(slot)].as_ref().is_some_and(waits) {
            self.data.rotate_left(1);
            return Ok(false);
        }
        let owes = |flight: &Flight| match &flight.work {
            Work::Put(put) => (put.step == Step::Ready || put.windowed()) && !put.again.is_empty(),
            _ => false,
        };
        if self.flights[usize::from(slot)].as_ref().is_some_and(owes) {
            return self.hand_again(slot);
        }
        let open = |flight: &Flight| match &flight.work {
            Work::Put(put) if put.step == Step::Ready || put.windowed() => {
                put.grant.checked_sub(put.sent)
            }
            _ => None,
        };
        let granted = (self.flights[usize::from(slot)].as_ref()).and_then(open);
        let Some(granted) = granted.filter(|granted| *granted > 0) else {
            self.data.pop_front();
            return Ok(false);
        };
        let sealed = |ahead: &Self| {
            let flight = ahead.flights[usize::from(slot)].as_ref();
            flight.map_or(0, |flight| match &flight.work {
                Work::Put(Put {
                    laid: Some(laid),
                    cut,
                    sent,
                    ..
                }) if laid.cut == *cut && laid.from == *sent => {
                    let parts = laid.parts.iter().take(granted as usize);
                    parts.take_while(|part| ahead.fresh(part)).count()
                }
                _ => 0,
            })
        };
        let mut count = sealed(self);
        if count == 0 {
            self.seal_parts(slot, granted, GROUP)?;
            count = sealed(self);
        }
        let Self {
            port,
            flights,
            data,
            sealing,
            ..
        } = self;
        let Some(flight) = flights[usize::from(slot)].as_mut() else {
            return Ok(false);
        };
        let Work::Put(put) = &mut flight.work else {
            return Ok(false);
        };
        let Ok(mut inside) = port.enter() else {
            return Ok(false);
        };
        if let Some(laid) = &mut put.laid {
            for part in laid.parts.drain(..count) {
                inside.hand(part.posted, part.len);
            }
            laid.from += count as u32;
        }
        drop(inside);
        // The owner can give a drive command for the fill once it holds one of the fill's fragments.
        if flight.moved < flight.instant {
            for ahead in &mut flight.ahead[1..] {
                *ahead = ahead.saturating_add(count as u16);
            }
        }
        let at = loads::clock().ok_or("the load's clock gave no reading")?;
        put.sent += count as u32;
        if count > 0 && flight.first_data == 0 {
            flight.first_data = at;
        }
        if put.sent >= put.grant {
            if flight.own == 0 && flight.ready != 0 {
                flight.own = at - flight.ready;
            }
            data.pop_front();
            sealing.push_back(slot);
        }
        Ok(count > 0)
    }

    pub(super) fn begin(&mut self, changes: bool) {
        self.changes = changes;
        self.laying = 0;
        let parts = self.laid.drain(..).flat_map(|laid| laid.parts);
        self.spare.extend(parts.map(|part| part.posted));
    }

    /// Lays one fragment of the next fill of `phase` that stands on no buffers yet.
    pub(super) fn ahead(&mut self, phase: &Phase, mine: impl Fn(usize) -> bool) -> bool {
        // A fill that stays unsent never takes its body, so its buffers go back.
        while let Some(at) = self.laid.iter().position(|laid| phase.left_out(laid.send)) {
            let parts = self.laid.remove(at).into_iter().flat_map(|laid| laid.parts);
            self.spare.extend(parts.map(|part| part.posted));
        }
        let whole = |laid: &Laid, planned: &Planned| {
            let count = FragmentGeometry::cut_fragments(laid.cut, u64::from(planned.body.1));
            laid.parts.len() as u64 >= count
        };
        if !self.roomy() {
            return false;
        }
        let open = (self.laid.back()).is_some_and(|laid| !whole(laid, &phase.send(laid.send)));
        if !open {
            if self.laid.len() >= LAID {
                return false;
            }
            while self.laying < phase.len()
                && !(phase.send(self.laying).op == Op::Fill
                    && mine(self.laying)
                    && !phase.left_out(self.laying))
            {
                self.laying += 1;
            }
            if self.laying >= phase.len() {
                return false;
            }
            let planned = phase.send(self.laying);
            self.laid.push_back(Laid {
                send: self.laying,
                cut: self.cuts[usize::from(planned.class)],
                from: 0,
                parts: VecDeque::new(),
            });
            self.laying += 1;
        }
        let Some(mut laid) = self.laid.pop_back() else {
            return false;
        };
        let part = self.lay(&phase.send(laid.send), laid.cut, laid.parts.len() as u32);
        let made = part.is_some();
        laid.parts.extend(part);
        self.laid.push_back(laid);
        made
    }

    /// Queues each fill whose gap's wait ended by `now` to hand over its holes again.
    pub(super) fn gaps(&mut self, now: u64) {
        if now < self.gap {
            return;
        }
        self.gap = u64::MAX;
        for (slot, flight) in self.flights.iter_mut().enumerate() {
            if let Some(Flight {
                work: Work::Put(put),
                ..
            }) = flight
            {
                if put.gap_ends(now) {
                    self.data.push_back(slot as u16);
                }
                self.gap = self.gap.min(put.gap);
            }
        }
    }

    /// Asks each get again whose wait behind a refusal of a [`short`] owner ended by `now`, as a request of its own. The
    /// flight keeps the instants of its first frame and of its begin: the wait stands in the get's time, and the bound of
    /// [`Self::retry`] ends it where nothing comes free.
    pub(super) fn ask_again(&mut self, now: u64) {
        if now < self.asks {
            return;
        }
        self.asks = u64::MAX;
        for slot in 0..self.flights.len() {
            let Some(flight) = self.flights[slot].as_mut() else {
                continue;
            };
            if flight.asks > now {
                self.asks = self.asks.min(flight.asks);
                continue;
            }
            self.generation += 1;
            flight.generation = self.generation;
            flight.work = Work::Get(Get::new(self.window));
            flight.asks = u64::MAX;
            flight.asked_again += 1;
            self.owes(slot as u16);
        }
    }

    /// Ends each flight past its bound, `ONCE_NS` for an INVALIDATE and `WAIT_NS` for the others, and makes the frames
    /// due again that went unanswered. The frames of an INVALIDATE and of a GET with no DATA go once: the owner answers
    /// a GET that repeats one queued behind its peer's own ended GET with `RequestPressure`, and a get that a [`short`]
    /// owner refuses is asked again as a new request ([`Self::ask_again`]). A fill asks again as the product's upload does
    /// ([`Put::due_again`]).
    pub(super) fn retry(&mut self, now: u64) {
        for slot in 0..self.flights.len() {
            let Some(flight) = self.flights[slot].as_mut() else {
                continue;
            };
            let slot = slot as u16;
            let bound = match &flight.work {
                Work::Invalidate => ONCE_NS,
                Work::Get(_) | Work::Put(_) => WAIT_NS,
            };
            if now.saturating_sub(flight.begun) > bound {
                self.end(slot, End::Unanswered, 0);
                continue;
            }
            let waited = now.saturating_sub(flight.moved) > RETRY_NS << flight.retries.min(3);
            match &mut flight.work {
                Work::Put(put) => {
                    if !flight.due && put.due_again(now) {
                        if !put.again.is_empty() {
                            self.data.push_back(slot);
                        }
                        self.owes(slot);
                    }
                }
                Work::Get(get) if get.count != 0 && waited => {
                    flight.retries += 1;
                    flight.again += 1;
                    flight.moved = now;
                    self.owes(slot);
                }
                _ => {}
            }
        }
    }
}

pub(super) fn run(
    lanes: Vec<(usize, Port)>,
    wire: &Wire,
    (bodies, classes): (&[u8], &[Class]),
    (cpu, form, lines): (Option<usize>, Form, LaidLines),
    changes: bool,
    prepares: (Prepares, u32),
    shared: &Shared,
) -> Result<(), String> {
    seat(cpu)?;
    let clock = || loads::clock().ok_or("the load's clock gave no reading");
    let mut sessions = (lanes.into_iter())
        .map(|lane| Ahead::new(lane, wire, (bodies, classes), lines, prepares))
        .collect::<Result<Vec<_>, _>>()?;
    let count = sessions.len();
    let made_ns = (sessions.iter().map(Ahead::near).min()).unwrap_or(NEAR_NS);
    let (slots, bounds) = wire.bounds();
    let mut phase = None::<Phase>;
    let mut steps = 0_u64;
    while !shared.stopped() {
        let now = clock()?;
        steps += 1;
        if sessions.iter().any(Ahead::closed) {
            for session in &mut sessions {
                session.abandon();
                for (send, answer) in session.ended() {
                    phase
                        .iter_mut()
                        .for_each(|phase| phase.answer(send, answer));
                }
            }
            shared.leave(phase);
            return Ok(());
        }
        if shared.opening() {
            for session in &mut sessions {
                session.greet(now);
                session.receive()?;
            }
            if sessions.iter().all(Ahead::active) {
                shared.reach(READY);
            }
            continue;
        }
        for session in &mut sessions {
            session.gaps(now);
            session.ask_again(now);
        }
        if steps.is_multiple_of(1024) {
            sessions.iter_mut().for_each(|session| session.retry(now));
        }
        if phase.is_none() {
            phase = shared.offered();
            if let Some(here) = &phase {
                let changes = changes && !here.closed;
                for (at, session) in sessions.iter_mut().enumerate() {
                    session.begin(changes && at == 0);
                }
                #[cfg(test)]
                let () = sessions[0].early_ns = shared.planted();
            }
        }
        let Some(here) = phase.as_mut() else {
            for session in &mut sessions {
                session.receive()?;
                session.flush(now)?;
            }
            continue;
        };
        let ordered = here.ordered();
        for unit in 0..3 {
            let (now, begin) = (clock()?, here.begin);
            #[cfg(test)]
            let made_ns = made_ns.saturating_add(sessions[0].early_ns);
            let mut unflushed = Ok(());
            here.admit(
                (now, now.saturating_add(made_ns)),
                |planned| wire.kind(classes, planned),
                |send, planned, kind| {
                    if ordered && sessions.iter().any(Ahead::unsent) {
                        return false;
                    }
                    (0..count).any(|turn| {
                        let session = &mut sessions[(send + turn) % count];
                        let started = session.held.iter().sum::<u32>() < slots
                            && session.held[kind] < bounds[kind]
                            && session.start(
                                (send, planned),
                                kind,
                                (now, begin.saturating_add(planned.at)),
                            );
                        if started && ordered && unflushed.is_ok() {
                            unflushed = session.flush(now);
                        }
                        started
                    })
                },
            )?;
            unflushed?;
            for kind in [GETS, LARGE, SMALL] {
                shared.held(
                    kind,
                    sessions.iter().map(|session| session.held[kind]).sum(),
                );
            }
            let clear = here.closed || here.next_due() > now.saturating_add(CLEAR_NS);
            for (at, session) in sessions.iter_mut().enumerate() {
                session.look()?;
                session.flush(now)?;
                session.look()?;
                match unit {
                    0 => drop(session.data()?),
                    1 => drop(session.receive()?),
                    _ if clear
                        && session.data.is_empty()
                        && !session.seal_ahead()?
                        && form == Form::Laid =>
                    {
                        session.ahead(here, |send| send % count == at);
                    }
                    _ => {}
                }
                session.flush(now)?;
                for (send, answer) in session.ended() {
                    here.answer(send, answer);
                }
            }
        }
        if here.publish(shared) {
            phase.take().into_iter().for_each(|done| shared.keep(done));
        }
    }
    Ok(())
}
}
