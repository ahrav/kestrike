//! One session of the measuring cell's peer that lays each fill's body, digest and checksum before the fill's planned instant.
//!
//! The product's `Sessions`, `KeyRing` and frame encoders make every frame.

use std::collections::VecDeque;

use super::loads::{self, Answer, End, Planned};
use super::memory::{Inside, Port, Posted};
use super::ops::{Class, Compare, Op};
use super::peer::{Form, GETS, LARGE, NEAR_NS, Phase, READY, SMALL, Shared, Wire, seat};
use crate::net::{
    Bootstrap, Caps, Direction, FRAGMENT_LEN, FragmentGeometry, HEADER_LEN, HEADER_TAG_LEN, Header,
    KeyEntry, KeyRing, Kind, MAX_DATAGRAM, MAX_PACKED_GETS, PeerId, Role, Sessions, Status, encode,
    encode_with_body_crc, frame_header, mac_input_for, parse, parse_apart, put_offset, put_pad,
    seal,
};
use crate::storage::{Crc32c, EngineBudget};

const OWNER: PeerId = PeerId(0);
const GROUP: usize = 4;
const TAKES: usize = 4;
const RETRY_NS: u64 = 3_000_000;
const WAIT_NS: u64 = 10_000_000_000;
/// The wait for the answer of an INVALIDATE, which is sent once.
const ONCE_NS: u64 = 1_000_000_000;
const TTL_MS: u32 = 3_600_000;
/// A piece of work ahead of its need begins only while the next send is at least this far away.
const CLEAR_NS: u64 = 2_500;
/// Posted buffers that laying ahead leaves for the frames of gets and of control.
const KEPT: usize = 48;
const LAID: usize = 24;
static ZEROS: [u8; MAX_DATAGRAM] = [0; MAX_DATAGRAM];

struct Part {
    posted: Posted,
    crc: u32,
    digest: [u8; 16],
}

/// The fragments of one body from index `from` on, in posted buffers of the owner's pool.
struct Laid {
    send: usize,
    cut: u32,
    from: u32,
    parts: VecDeque<Part>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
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

struct Put {
    step: Step,
    serial: u64,
    cut: u32,
    grant: u32,
    base: u32,
    sent: u32,
    laid: Option<Laid>,
    copied: bool,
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
    retries: u32,
    moved: u64,
    begun: u64,
    /// The planned instant, which the first frame leaves at or behind.
    instant: u64,
    sent: u64,
    first_data: u64,
    ready: u64,
    own: u64,
    ended: u64,
}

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
    generation: u64,
    spare: Vec<Posted>,
    laid: VecDeque<Laid>,
    laying: usize,
    greeted: u64,
    pub(super) held: [u32; 3],
    ended: Vec<(usize, Answer)>,
}

fn status_end(status: u16) -> End {
    match Status::from_wire(status) {
        Some(Status::Missing | Status::Expired) => End::Miss,
        Some(Status::TimedOut) => End::Unanswered,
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
    ) -> Result<Self, String> {
        let (principal, key) = &wire.peers[lane];
        let entry = [KeyEntry {
            principal: *principal,
            key,
        }];
        let mut budget = EngineBudget::new(usize::MAX);
        let ring = KeyRing::load(&[*principal], &entry, wire.epoch, &mut budget)
            .map_err(|refused| format!("the peer's key: {refused:?}"))?;
        let slots = wire.config.caps.slots.min(wire.config.peer_requests).max(1);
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
            generation: 0,
            spare: Vec::new(),
            laid: VecDeque::new(),
            laying: 0,
            greeted: 0,
            held: [0; 3],
            ended: Vec::new(),
        })
    }

    pub(super) fn active(&self) -> bool {
        self.sessions.active(OWNER).is_some()
    }

    pub(super) fn closed(&self) -> bool {
        self.port.closed()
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
        if self.active() || now.saturating_sub(self.greeted) < 5_000_000 {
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
        Some(Header {
            principal: self.principal,
            key_epoch: self.ring.epoch(),
            owner_nonce,
            client_nonce,
            sequence: self.sessions.next_sequence(OWNER).ok()?,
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
            Work::Put(Put {
                step: Step::Begin, ..
            }) => Header {
                remaining_ms,
                ..frame_header(Kind::PutBegin, request, planned.key)
            },
            Work::Put(put) => Header {
                allocation: put.serial,
                remaining_ms: TTL_MS,
                ..shaped(Kind::PutPrepare)
            },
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
            let Ok(mut inside) = self.port.enter() else {
                return Ok(());
            };
            let mut to = posted(&mut self.spare, &mut inside).ok_or("a posted buffer")?;
            let bytes = heads[..made].as_flattened();
            inside.write(&mut to, 0, bytes);
            while loads::clock().is_some_and(|now| now < instant) {
                std::hint::spin_loop();
            }
            inside.hand(to, bytes.len());
            drop(inside);
            let at = loads::clock().unwrap_or(now);
            for &slot in &slots[..count] {
                if let Some(flight) = self.flights[usize::from(slot)].as_mut() {
                    flight.due = false;
                    flight.moved = at;
                    if flight.sent == 0 {
                        flight.sent = at;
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
            }
        }
        Ok(())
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
        let work = match planned.op {
            Op::Get => Work::Get(Get {
                count: 0,
                allocation: 0,
                base: 0,
                seen: 0,
                acked: 0,
                burst: 0,
                advertised: self.window,
                got: 0,
                like: true,
                bits: 0,
            }),
            Op::Fill => {
                let here = self.laid.iter().position(|laid| laid.send == send);
                self.laying = self.laying.max(send + 1);
                Work::Put(Put {
                    step: Step::Begin,
                    serial: 0,
                    cut: FRAGMENT_LEN,
                    grant: 0,
                    base: 0,
                    sent: 0,
                    laid: here.and_then(|at| self.laid.remove(at)),
                    copied: false,
                })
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
            retries: 0,
            moved: now,
            begun: now,
            instant,
            sent: 0,
            first_data: 0,
            ready: 0,
            own: 0,
            ended: 0,
        });
        self.owes(slot);
        true
    }

    fn end(&mut self, slot: u16, end_kind: End, end: u64) {
        let Some(flight) = self.flights[usize::from(slot)].take() else {
            return;
        };
        let mut copied = false;
        if let Work::Put(put) = flight.work {
            copied = put.copied;
            let parts = put.laid.into_iter().flat_map(|laid| laid.parts);
            self.spare.extend(parts.map(|part| part.posted));
        }
        self.held[flight.kind] -= 1;
        self.free.push(slot);
        self.ended.push((
            flight.send,
            Answer {
                sent: flight.sent,
                first_data: flight.first_data,
                end,
                own: flight.own,
                copied,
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

    /// Takes the datagrams that stood in the ring at one reading of the clock, `TAKES` at the most.
    pub(super) fn receive(&mut self) -> Result<bool, String> {
        let mut control = [0; 1024];
        let mut waiting = None;
        let mut taken = 0;
        let mut touched = [None; TAKES];
        while taken < TAKES {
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
            let (left, took) = match waiting {
                Some(waiting) => waiting,
                None => {
                    let left = inside.waiting();
                    let took = loads::clock().ok_or("the load's clock gave no reading")?;
                    *waiting.insert((left, took))
                }
            };
            if taken >= left {
                break;
            }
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
                let _ = self.sessions.on_ready(&verified);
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
            (Work::Get(_), Kind::Error) => self.end(slot, status_end(header.status), took),
            (Work::Invalidate, Kind::Invalidated) => self.end(slot, End::Stored, took),
            (Work::Put(put), Kind::PutAuthority) if put.step == Step::Begin => {
                put.serial = header.allocation;
                put.step = Step::Prepare;
                self.owes(slot);
            }
            (Work::Put(put), Kind::PutReady) => {
                if put.step == Step::Prepare {
                    put.step = Step::Ready;
                    put.cut = FRAGMENT_LEN - header.offset as u32;
                    flight.ready = took;
                    self.cuts[class] = put.cut;
                }
                put.grant = put.grant.max(header.grant);
                self.data.push_back(slot);
            }
            (Work::Put(put), Kind::PutAck) if put.step == Step::Ready => {
                put.grant = put.grant.max(header.grant);
                put.base = put.base.max(header.index);
                if header.offset != 0 && put.sent > put.base {
                    put.sent = put.base;
                }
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
        drop(inside);
        let endpoint = self.wire.endpoint;
        let digest = (self.ring).data_digest(OWNER, endpoint, nonces, [bytes, &[]])?;
        Some(Part {
            posted: to,
            crc: self.crc.checksum(bytes),
            digest,
        })
    }

    /// Sends up to `GROUP` fragments of the oldest fill whose grant admits one.
    pub(super) fn data(&mut self) -> Result<bool, String> {
        let Some(&slot) = self.data.front() else {
            return Ok(false);
        };
        let ready = (self.flights[usize::from(slot)].as_mut()).and_then(|flight| {
            let (planned, generation) = (flight.planned, flight.generation);
            match &mut flight.work {
                Work::Put(put) if put.step == Step::Ready && put.sent < put.grant => {
                    let (cut, sent) = (put.cut, put.sent);
                    let laid = put.laid.take();
                    Some((planned, generation, cut, sent, put.grant, put.serial, laid))
                }
                _ => None,
            }
        });
        let Some((planned, generation, cut, first, grant, serial, laid)) = ready else {
            self.data.pop_front();
            return Ok(false);
        };
        let mut copied = false;
        let mut laid = match laid {
            Some(laid) if laid.cut == cut && laid.from == first => laid,
            other => {
                let parts = other.into_iter().flat_map(|laid| laid.parts);
                self.spare.extend(parts.map(|part| part.posted));
                copied = true;
                Laid {
                    send: 0,
                    cut,
                    from: first,
                    parts: VecDeque::new(),
                }
            }
        };
        let class = self.classes[usize::from(planned.class)];
        let body = Self::body(self.bodies, &planned);
        let total = body.len() as u64;
        let count = FragmentGeometry::cut_fragments(cut, total) as u32;
        let mut heads = [[0; HEADER_LEN]; GROUP];
        let mut parts: [Option<(Part, [usize; 2])>; GROUP] = [const { None }; GROUP];
        let mut made = 0;
        while made < GROUP && first + (made as u32) < grant.min(count) {
            let index = first + made as u32;
            let part = match laid.parts.pop_front() {
                Some(part) => part,
                None => {
                    copied = true;
                    match self.lay(&planned, cut, index) {
                        Some(part) => part,
                        None => break,
                    }
                }
            };
            let range = FragmentGeometry::cut_fragment(cut, index, total);
            let bytes = &body[range.start as usize..range.end as usize];
            let offset = put_offset(range.start, cut);
            let header = Header {
                allocation: serial,
                total,
                metadata_len: class.metadata as u32,
                body_len: class.body as u32,
                count,
                index,
                offset,
                datagram_len: bytes.len() as u32,
                ..frame_header(Kind::PutData, Self::wire_id(slot, generation), planned.key)
            };
            let header = self.stamped(header).ok_or("the session made no frame")?;
            encode_with_body_crc(self.crc, &header, [bytes, &[]], part.crc, &mut heads[made])
                .map_err(|refused| format!("a fragment's frame: {refused:?}"))?;
            parts[made] = Some((part, [put_pad(offset, count), bytes.len()]));
            made += 1;
        }
        laid.from += made as u32;
        self.tagged(&mut heads[..made], &mut parts)?;
        let at = loads::clock().ok_or("the load's clock gave no reading")?;
        if let Some(flight) = self.flights[usize::from(slot)].as_mut()
            && let Work::Put(put) = &mut flight.work
        {
            put.sent += made as u32;
            put.copied |= copied;
            put.laid = (!laid.parts.is_empty()).then_some(laid);
            if made > 0 && flight.first_data == 0 {
                flight.first_data = at;
            }
            if put.sent >= put.grant.min(count) {
                if flight.own == 0 {
                    flight.own = at - flight.ready;
                }
                self.data.pop_front();
            }
        }
        Ok(made > 0)
    }

    fn tagged(
        &mut self,
        heads: &mut [[u8; HEADER_LEN]],
        parts: &mut [Option<(Part, [usize; 2])>],
    ) -> Result<(), String> {
        let unmade = "a fragment's tag was not made";
        let mut tags = [[0; 16]; GROUP];
        let travels = (self.wire.endpoint, Direction::ClientToOwner);
        for (at, head) in heads.iter_mut().enumerate() {
            let (part, [_, body]) = parts[at].as_ref().ok_or(unmade)?;
            let input = self
                .ring
                .mac_input_digested(head, *body, travels, &part.digest);
            let tag = input.and_then(|input| self.ring.tag(OWNER, &input));
            seal(head, tag.ok_or(unmade)?);
        }
        let tags = &mut tags[..heads.len()];
        (self
            .ring
            .header_tags(OWNER, self.wire.endpoint, heads, tags))
        .ok_or(unmade)?;
        let Ok(mut inside) = self.port.enter() else {
            return Ok(());
        };
        for ((head, tag), part) in heads.iter().zip(tags).zip(parts) {
            if let Some((mut part, [pad, body])) = part.take() {
                inside.write(&mut part.posted, 0, head);
                inside.write(&mut part.posted, HEADER_LEN, tag);
                inside.hand(part.posted, HEADER_LEN + HEADER_TAG_LEN + pad + body);
            }
        }
        Ok(())
    }

    pub(super) fn begin(&mut self) {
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
        let posted = self.port.enter().map_or(0, |inside| inside.posted());
        if posted + self.spare.len() <= KEPT {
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

    /// Offers the last control frame of a request again that has heard nothing for its retry's wait, and ends one past its bound.
    pub(super) fn retry(&mut self, now: u64) {
        for slot in 0..self.flights.len() {
            let Some(flight) = self.flights[slot].as_mut() else {
                continue;
            };
            let slot = slot as u16;
            let once = matches!(flight.work, Work::Invalidate);
            let bound = if once { ONCE_NS } else { WAIT_NS };
            if now.saturating_sub(flight.begun) > bound {
                self.end(slot, End::Unanswered, 0);
            } else if !once && now.saturating_sub(flight.moved) > RETRY_NS << flight.retries.min(3)
            {
                flight.retries += 1;
                flight.moved = now;
                self.owes(slot);
            }
        }
    }
}

pub(super) fn run(
    lanes: Vec<(usize, Port)>,
    wire: &Wire,
    (bodies, classes): (&[u8], &[Class]),
    (cpu, form): (Option<usize>, Form),
    shared: &Shared,
) -> Result<(), String> {
    seat(cpu)?;
    let clock = || loads::clock().ok_or("the load's clock gave no reading");
    let mut sessions = (lanes.into_iter())
        .map(|lane| Ahead::new(lane, wire, (bodies, classes)))
        .collect::<Result<Vec<_>, _>>()?;
    let count = sessions.len();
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
        if steps.is_multiple_of(1024) {
            sessions.iter_mut().for_each(|session| session.retry(now));
        }
        if phase.is_none() {
            phase = shared.offered();
            if phase.is_some() {
                sessions.iter_mut().for_each(Ahead::begin);
            }
        }
        let Some(here) = phase.as_mut() else {
            for session in &mut sessions {
                session.receive()?;
                session.flush(now)?;
            }
            continue;
        };
        for unit in 0..3 {
            let (now, begin) = (clock()?, here.begin);
            here.admit(
                now.saturating_add(NEAR_NS),
                |planned| wire.kind(classes, planned),
                |send, planned, kind| {
                    (0..count).any(|turn| {
                        let session = &mut sessions[(send + turn) % count];
                        session.held.iter().sum::<u32>() < slots
                            && session.held[kind] < bounds[kind]
                            && session.start(
                                (send, planned),
                                kind,
                                (now, begin.saturating_add(planned.at)),
                            )
                    })
                },
            )?;
            for kind in [GETS, LARGE, SMALL] {
                shared.held(
                    kind,
                    sessions.iter().map(|session| session.held[kind]).sum(),
                );
            }
            let clear = here.closed || here.next_due() > now.saturating_add(CLEAR_NS);
            for (at, session) in sessions.iter_mut().enumerate() {
                session.flush(now)?;
                match unit {
                    0 => drop(session.data()?),
                    1 => drop(session.receive()?),
                    _ if clear && form == Form::Laid => {
                        let _ = session.ahead(here, |send| send % count == at);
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
            phase = None;
        }
    }
    Ok(())
}
