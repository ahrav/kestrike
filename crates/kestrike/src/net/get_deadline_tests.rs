//! The owner returns `RequestPressure` before starting the device read of a GET whose wire-byte bound its shaped egress cannot send by the GET's deadline.
//!
//! One peer sends [`GETS`] GETs for the same [`OBJECT`]-byte extent, all with the same wait.
//!
//! The object uses 31 DATA frames (261,206 wire bytes). The owner budgets for [`RECORD`] bytes, including sector rounding: 32 frames (261,952 wire bytes). A GET's header states the client's wait rounded up to a whole millisecond, and the admission counts 1.6 ms less than the header states. At [`Shaper::FLOOR`], the 18.4 ms counted of 20 fit 35 GETs under either calculation; the 98.4 counted of 100 fit all [`GETS`].

use std::cell::RefCell;
use std::rc::Rc;

use crate::sim::round::{Act, Actor, round};
use crate::storage::owner_fixture::{
    Device, SimControl, SimDisk, TestPlatform, publish, storage_of_extents,
};
use crate::storage::volume_fixture::{attach_shaped, maintenance_len, pools_on};
use crate::storage::{AttachShape, EngineBudget, PoolKind};

use super::client::{Client, ClientConfig, ClientMemory, SessionState};
use super::datagram::{FRAME_OVERHEAD, HEADER_LEN, PeerId};
use super::fetch::{FetchConfig, Outcome, Releases};
use super::frame::{Header, Kind, Status};
use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{Mux, OWNER, PRINCIPALS, client_config, entries, key, payload};
use super::pace::Shaper;
use super::packet::PacketPool;
use super::parked_tests::{NAME, drive, open_upload};
use super::put_tests::Scene;
use super::requests::{RequestId, RequestTable};
use super::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use super::serve::{GetOutcome, Manifest, ReadEnd, ServeConfig};
use super::serve_tests::{CONFIG, Core, get, payload as serve_bytes, session};
use super::served::Request;
use super::session::{Admitted, Caps};
use super::short_request_pass_tests::{Counted, Wire};
use super::upload_tests::four_slot_scene;

const GETS: u32 = 128;
const OBJECT: usize = 253_952;
const RECORD: u64 = 254_464;
const STEP_US: u64 = 10;
const FRAME: u64 = (FRAME_OVERHEAD + HEADER_LEN) as u64;

/// The wire bytes of the DATA frames that carry `payload` bytes.
const fn wire(payload: u64) -> u64 {
    payload + payload.div_ceil(FRAGMENT_LEN as u64) * FRAME
}

/// `fit` counts whole GETs at [`Shaper::FLOOR`] in 1.6 ms less than `wait_us`, using the owner's record-size wire bound.
const fn fit(wait_us: u64) -> u64 {
    Shaper::FLOOR * (wait_us - 1_600) / 1_000_000 / wire(RECORD)
}

const _: () = assert!(wire(OBJECT as u64) == 261_206 && wire(RECORD) == 261_952);
const _: () = assert!(fit(20_000) == 35 && fit(100_000) >= GETS as u64);

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The owner's egress rate in bytes per second when the GETs were sent.
    rate: u64,
    /// `complete` stores the zero-based submission index of each GET for which the client received the entire object.
    complete: Vec<u32>,
    /// `pressure` stores the zero-based submission index of each GET with client outcome `Outcome::Pressure(Status::RequestPressure)`.
    pressure: Vec<u32>,
    other: u32,
    /// `reads` counts GETs for which the volume began a read.
    reads: u64,
    /// The most GET records that were active at the end of a turn.
    active: u32,
    refused: u64,
    late: u32,
}

fn owner_config(maintain_work: usize, window: u32) -> OwnerConfig {
    OwnerConfig {
        caps: Caps {
            slots: GETS,
            window,
        },
        serve: ServeConfig {
            slots: GETS,
            replies: GETS,
            ..OWNER.serve
        },
        request_slots: GETS + OWNER.put.puts,
        peer_requests: GETS + OWNER.put.peer_puts,
        maintain_work,
        ..OWNER
    }
}

type Served<'s, 'a, 'm> = Owner<'s, 'a, 'm, TestPlatform, SimDisk, Counted<'a>>;

fn turn_at<'m>(
    turn: u64,
    client: &mut Client<'m, LinkEnd<'m>>,
    owner: &mut Served<'_, '_, '_>,
    control: &SimControl,
    net: &RefCell<Net<'_>>,
) {
    let now = turn * STEP_US;
    let mut advance = || net.borrow_mut().advance(turn);
    let mut poll = || {
        let _ = client.poll(now);
    };
    let mut tick = || {
        control.advance_to(turn);
        control.tick(4 * GETS);
    };
    let mut serve = || owner.poll(now);
    round(&mut [
        Act::new(Actor::Link(0), &mut advance),
        Act::new(Actor::Client(0), &mut poll),
        Act::new(Actor::Disk(0), &mut tick),
        Act::new(Actor::Owner(0), &mut serve),
    ]);
}

fn began(owner: &Served<'_, '_, '_>) -> u64 {
    let volume = owner.volume_report();
    volume.reads_submitted + volume.reads_waited
}

#[derive(Clone, Copy)]
struct Load {
    shaped: bool,
    object: usize,
    wait_us: u64,
    window: u32,
    /// The time each datagram spends on the link, in each direction.
    link_us: u64,
}

const FLOOR: Load = Load {
    shaped: true,
    object: OBJECT,
    wait_us: 20_000,
    window: 4,
    link_us: 0,
};

fn load(load: Load) -> Seen {
    let Load {
        shaped,
        object,
        wait_us,
        window,
        link_us,
    } = load;
    let shape = AttachShape {
        read_ops: GETS,
        read_commands: GETS,
        ..AttachShape::EBS
    };
    let storage = storage_of_extents(shape);
    let config = owner_config(storage.maintain_minimum(), window);
    let fills: usize = storage
        .index_geometry()
        .map_or(0, |index| index.fills().iter().sum());
    let receive_buffers = (2 * storage.fill_capacity()).max(fills + 1).max(4) as u32;
    let buffers = pools_on(
        TestPlatform::heap(4096),
        (2 * config.request_slots, shape.buffer_bytes),
        (receive_buffers, shape.buffer_bytes),
        maintenance_len(),
    );
    let (volume, control) =
        attach_shaped(&storage, &buffers, 4 * GETS as u16, shape.buffer_bytes).unwrap();
    let mut device = Device { volume, control };
    publish(&storage, &mut device, &key(1), 0, &payload(object, 11));
    let Device { volume, control } = device;

    let client_config = ClientConfig {
        caps: config.caps,
        fetch: FetchConfig {
            window,
            boxes: window * GETS,
            ..client_config(0).fetch
        },
        ..client_config(0)
    };
    let packets = super::packet::test_arena(window * GETS + 64, 16384);
    let fragments = PacketPool::new(&packets, PoolKind::PacketReceive, 8).unwrap();
    let releases = Releases::new(GETS, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(256, 8384, 40, [Faults::default(); 2]);
    let delay = Rule::new(Selector::Any, Effect::Delay(link_us / STEP_US));
    let delay = Chain::new(vec![delay], &[], &MANIFEST).expect("one rule");
    net.borrow_mut().set_rules(delay);
    let memory = ClientMemory {
        receive: &fragments,
        releases: &releases,
        requests: RequestTable::new(GETS, 1, GETS),
        sources: Box::default(),
        routes: super::client_tests::routes(),
    };
    let entries = entries();
    let mut client = Client::initialize_with_nonce(
        client_config,
        memory,
        client_end,
        &entries[..1],
        1,
        &mut EngineBudget::new(1 << 24),
        super::auth::os_entropy,
    )
    .unwrap();

    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let wire = Rc::new(Wire::default());
    let transport = Counted {
        mux: Mux::new(vec![owner_end]),
        wire: Rc::clone(&wire),
    };
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries[..1],
        epoch: 1,
        put: &[],
    };
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let receive = super::owner_tests::pool();
    let mut owner = Owner::start(
        config,
        bundle,
        keys,
        transport,
        &receive,
        &mut EngineBudget::new(1 << 28),
    )
    .map_err(|refused| refused.error)
    .unwrap();

    client.session(0);
    let idle = 3 * Shaper::CONTROL_US / STEP_US;
    for turn in 0..idle {
        if shaped {
            wire.exceeded
                .set(match turn * STEP_US / (Shaper::CONTROL_US / 2) {
                    0..=2 => Some(0),
                    3 | 4 => Some(1),
                    _ => None,
                });
        }
        turn_at(turn, &mut client, &mut owner, &control, &net);
    }
    assert_eq!(client.state(), SessionState::Active);
    wire.exceeded.set(None);

    let mut seen = Seen {
        rate: owner.serve_report().shaped_bytes_per_s,
        complete: Vec::new(),
        pressure: Vec::new(),
        other: 0,
        reads: began(&owner),
        active: 0,
        refused: 0,
        late: 0,
    };
    let taken = owner.serve_report().requests;
    let now = idle * STEP_US;
    let mut open: Vec<(u32, RequestId)> = (0..GETS)
        .map(|at| (at, client.get(key(1), 0, 1 << 20, now, wait_us).unwrap()))
        .collect();
    let turns = 2 * wait_us / STEP_US;
    for turn in idle..idle + turns {
        turn_at(turn, &mut client, &mut owner, &control, &net);
        seen.active = seen.active.max(owner.census().active);
        let report = owner.serve_report();
        let judged = began(&owner) - seen.reads + report.refused_deadline;
        seen.late += u32::from(report.requests - taken != judged);
        open.retain(|&(at, id)| {
            while client.take(id).is_some() {}
            match client.outcome(id) {
                None => return true,
                Some(Outcome::Complete) => seen.complete.push(at),
                Some(Outcome::Pressure(Status::RequestPressure)) => seen.pressure.push(at),
                Some(_) => seen.other += 1,
            }
            assert!(client.retire(id) || client.outcome(id).is_some());
            false
        });
    }
    seen.complete.sort_unstable();
    seen.pressure.sort_unstable();
    seen.other += open.len() as u32;
    seen.reads = began(&owner) - seen.reads;
    seen.refused = owner.serve_report().refused_deadline;
    seen
}

/// What a floor-shaped owner shows where it admits the GETs of `complete` and each of them ends with its body.
fn served(complete: Vec<u32>) -> Seen {
    let admitted = complete.len() as u32;
    Seen {
        rate: Shaper::FLOOR,
        pressure: (0..GETS).filter(|at| !complete.contains(at)).collect(),
        complete,
        other: 0,
        reads: u64::from(admitted),
        active: admitted,
        refused: u64::from(GETS - admitted),
        late: 0,
    }
}

/// The 35 GETs that fit 18.4 ms are asked in the first 50 us. For a 36th, 204,162 of their bytes have to leave first, the burst's 131,072 and 146 us of the rate, and the last GETs are asked at 150 us, 130 us behind the first fragment.
fn twenty_milliseconds() -> Vec<u32> {
    (0..fit(20_000) as u32).collect()
}

#[test]
fn a_floor_shaped_owner_refuses_the_gets_whose_bytes_cannot_leave_in_twenty_milliseconds() {
    assert_eq!(load(FLOOR), served(twenty_milliseconds()));
}

/// Each wait leaves its client as 20 ms in the first 40 GETs, sent within 50 us. At 19,160 us over the slow link the rounding, both ways and the turns of both ends take 1,570 us.
#[test]
fn every_get_a_floor_shaped_owner_admits_ends_with_its_body_over_a_rounded_wait_or_a_slow_link() {
    let rows = [(19_050, 0), (20_000, 250), (19_160, 250)];
    let seen = rows.map(|(wait_us, link_us)| {
        [4, 32].map(|window| {
            load(Load {
                wait_us,
                window,
                link_us,
                ..FLOOR
            })
        })
    });
    let ended = || served(twenty_milliseconds());
    assert_eq!(seen, rows.map(|_| [ended(), ended()]));
}

/// 128 frames of 1,234 bytes are 157,952 of the 200,000 that the 400 us counted of 2 ms carry.
#[test]
fn a_floor_shaped_owner_serves_a_burst_of_small_hits_of_two_milliseconds_over_a_slow_link() {
    let seen = load(Load {
        object: 1_000,
        wait_us: 2_000,
        link_us: 250,
        ..FLOOR
    });
    let active = seen.active;
    let every = served((0..GETS).collect());
    assert_eq!(seen, Seen { active, ..every });
}

#[test]
fn a_floor_shaped_owner_refuses_a_get_of_one_millisecond_by_name_with_no_read() {
    assert_eq!(
        load(Load {
            wait_us: 1_000,
            ..FLOOR
        }),
        served(Vec::new())
    );
}

#[test]
fn a_floor_shaped_owner_serves_every_get_whose_bytes_leave_in_a_hundred_milliseconds() {
    assert_eq!(
        load(Load {
            wait_us: 100_000,
            ..FLOOR
        }),
        served((0..GETS).collect())
    );
}

#[test]
fn an_unshaped_owner_refuses_no_get_for_its_deadline() {
    assert_eq!(
        load(Load {
            shaped: false,
            ..FLOOR
        }),
        Seen {
            rate: Shaper::UNSHAPED,
            complete: (0..GETS).collect(),
            pressure: Vec::new(),
            other: 0,
            reads: u64::from(GETS),
            active: GETS,
            refused: 0,
            late: 0,
        }
    );
}

type Chunk = Box<[u8]>;

const AT: u64 = Shaper::CONTROL_US;

/// At [`Shaper::FLOOR`], the 2 ms wire budget is 1,000,000 bytes.
fn floor_core() -> Core<Chunk> {
    floor_core_of(8)
}

fn floor_core_of(slots: u32) -> Core<Chunk> {
    let config = ServeConfig {
        slots,
        replies: slots,
        ..CONFIG
    };
    let table = RequestTable::<Request<Chunk>>::new(2 * slots, 2, slots);
    let mut core = Core::new(config, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 26)).unwrap();
    core.control(0, Some(0));
    core.control(AT, Some(1));
    assert_eq!(core.report().shaped_bytes_per_s, Shaper::FLOOR);
    core
}

/// A `false` result means the core accepted the GET but refused the read with `Status::RequestPressure`.
fn asked(core: &mut Core<Chunk>, at: (u16, u16), ask: (u64, u32)) -> (RequestId, Header, bool) {
    asked_within(core, at, ask, (1 << 10, 1 << 20))
}

/// The header states 2 ms more than `counted_ms`, and the admission is asked 400 us behind the GET's arrival, so `counted_ms` is what it counts behind the 1.6 ms it reserves.
fn asked_within(
    core: &mut Core<Chunk>,
    (peer, slot): (u16, u16),
    (payload, counted_ms): (u64, u32),
    (metadata_len, body_len): (u32, u32),
) -> (RequestId, Header, bool) {
    let header = Header {
        remaining_ms: counted_ms + 2,
        metadata_len,
        body_len,
        ..get(slot, 1, 4)
    };
    let admitted = Admitted {
        peer: PeerId(peer),
        caps: Caps {
            slots: 256,
            window: 4,
        },
        ..session(4)
    };
    let GetOutcome::Read { id, .. } = core.get(admitted, &header, AT) else {
        panic!("a fresh GET");
    };
    let fits = core
        .serve
        .admit_bytes(&mut core.requests, id, |_| payload, AT + 400);
    if !fits {
        core.read_refused(id, Status::RequestPressure, AT);
    }
    (id, header, fits)
}

/// Each 64-fragment read costs 539,264 wire bytes, so the 2 ms budget at `Shaper::FLOOR` holds exactly one.
const HALF: u64 = 64 * FRAGMENT_LEN as u64;

fn bound(core: &mut Core<Chunk>, id: RequestId) {
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: HALF as u32,
    };
    core.read_started(id);
    let bytes = serve_bytes(HALF as usize).into();
    assert!(core.chunk(id, manifest, 0..HALF, bytes, &[], AT));
}

#[test]
fn a_get_that_ends_by_cancel_lost_session_or_device_error_leaves_room_for_the_next() {
    let mut core = floor_core();
    let (_, first, fits) = asked(&mut core, (0, 0), (HALF, 2));
    assert!(fits, "one read fits");
    assert!(!asked(&mut core, (0, 1), (HALF, 2)).2, "a second does not");
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
        ..first
    };
    core.cancel(session(4), &cancel, AT);

    let (second, _, fits) = asked(&mut core, (0, 2), (HALF, 2));
    assert!(fits, "the cancelled read's bound left the sum");
    bound(&mut core, second);
    // 58 fragments are 488,708 wire bytes: 1,027,972 with the read's 64 and 994,268 with 60 of them.
    let rest = 58 * u64::from(FRAGMENT_LEN);
    assert!(!asked(&mut core, (0, 3), (rest, 2)).2, "64 fragments stay");
    let mut fragments = 0;
    core.poll(AT, 128, |frames| {
        frames
            .inspect(|out| fragments += u32::from(out.header.kind == Kind::Data))
            .count()
    });
    assert_eq!(fragments, 4, "the grant's four of 64 fragments left");
    assert!(
        asked(&mut core, (0, 4), (rest, 2)).2,
        "the four sent fragments left the sum"
    );
    core.retire_peer(PeerId(0), AT);

    let (third, _, fits) = asked(&mut core, (1, 0), (HALF, 2));
    assert!(fits, "the retired session's unsent fragments left the sum");
    bound(&mut core, third);
    assert!(!asked(&mut core, (1, 1), (HALF, 2)).2, "a bound read stays");
    core.read_done(third, ReadEnd::Failed(Status::DeviceError), AT);

    assert!(
        asked(&mut core, (1, 2), (HALF, 2)).2,
        "the failed read's fragments left the sum"
    );
    assert_eq!(core.report().refused_deadline, 3, "one for each refusal");
    core.check_indexes();
}

#[test]
fn a_small_get_with_a_long_deadline_is_admitted_behind_large_ones_that_fill_a_short_one() {
    let mut core = floor_core();
    // Two reads of 59 fragments are 994,268 wire bytes, which leaves 5,732 of the 1,000,000 that 2 ms carry.
    let large = 59 * u64::from(FRAGMENT_LEN);
    assert!(asked(&mut core, (0, 0), (large, 2)).2);
    assert!(asked(&mut core, (0, 1), (large, 2)).2);
    let small = 2 * u64::from(FRAGMENT_LEN);
    let (_, refused, fits) = asked(&mut core, (0, 2), (small, 2));
    assert!(!fits, "two fragments' 16,852 bytes do not fit 2 ms");
    let again = core.get(session(4), &refused, AT);
    assert!(
        !matches!(again, GetOutcome::Read { .. }),
        "a duplicate of the refused GET starts no read: {again:?}"
    );
    assert!(
        asked(&mut core, (0, 3), (small, 100)).2,
        "the same two fragments fit 100 ms"
    );
    let report = core.report();
    assert_eq!(
        (report.requests, report.refused_deadline),
        (4, 1),
        "the one failed check counts once, beside the four GETs admitted"
    );
    core.check_indexes();
}

#[test]
fn a_get_that_states_one_millisecond_is_refused_whatever_its_bytes_and_a_small_one_of_two_is_admitted()
 {
    let mut core = floor_core();
    let mut ask = |slot, stated_ms, caps: (u32, u32), payload| {
        let header = Header {
            remaining_ms: stated_ms,
            metadata_len: caps.0,
            body_len: caps.1,
            ..get(slot, 1, 4)
        };
        let GetOutcome::Read { id, .. } = core.get(session(4), &header, AT) else {
            panic!("a fresh GET");
        };
        let fits = (core.serve).admit_bytes(&mut core.requests, id, |_| payload, AT);
        (fits, core.report().refused_deadline)
    };
    assert_eq!(
        ask(0, 1, (0, 1_000), 1_000),
        (false, 1),
        "1.6 ms are more than the header's one"
    );
    assert_eq!(
        ask(1, 1, (0, 0), 1_000),
        (false, 2),
        "a GET whose caps are zero asks for no byte and has no time either"
    );
    assert_eq!(
        ask(2, 2, (0, 1 << 20), 200_000),
        (false, 3),
        "200,000 bytes in 25 frames are 205,850 of the 200,000 that 400 us carry"
    );
    assert_eq!(
        ask(3, 2, (0, 1_000), 1_000),
        (true, 3),
        "one frame of 1,234 bytes fits them"
    );
    core.check_indexes();
}

#[test]
fn a_read_is_judged_by_its_get_s_caps_where_they_lie_below_its_bound() {
    let mut core = floor_core();
    let extents = 2 * 253_952;
    assert!(
        !asked(&mut core, (0, 0), (extents, 1)).2,
        "two extents' 507,904 bytes are 522,412 on the wire, past the 500,000 of 1 ms"
    );
    assert!(
        asked_within(&mut core, (0, 1), (extents, 1), (8_192, 245_761)).2,
        "caps of 8,192 and 245,761 bytes are 253,953, or 261,441 on the wire, which fit 1 ms"
    );
    let fragment = u64::from(FRAGMENT_LEN);
    assert!(
        !asked(&mut core, (0, 2), (29 * fragment, 1)).2,
        "29 fragments' 244,354 bytes pass the 238,559 the capped read left"
    );
    assert!(
        asked(&mut core, (0, 3), (28 * fragment, 1)).2,
        "28 fragments' 235,928 bytes fit them"
    );
    core.check_indexes();
}

fn sent(core: &mut Core<Chunk>, now_us: u64) -> Vec<(u16, Kind, u32)> {
    batch(core, now_us, 128)
}

fn batch(core: &mut Core<Chunk>, now_us: u64, most: usize) -> Vec<(u16, Kind, u32)> {
    let mut frames = Vec::new();
    core.poll(now_us, most, |out| {
        frames.extend(out.map(|frame| (frame.peer.0, frame.header.kind, frame.header.index)));
        frames.len()
    });
    frames
}

#[test]
fn a_get_of_one_fragment_is_admitted_and_sent_ahead_of_longer_reads_that_pass_its_deadline() {
    let mut core = floor_core_of(256);
    let longer: Vec<RequestId> = (0..GETS as u16)
        .map(|slot| {
            let (id, _, fits) = asked(&mut core, (0, slot), (OBJECT as u64, 100));
            assert!(fits, "128 reads' 33,434,368 bytes leave in 66.9 ms");
            id
        })
        .collect();
    let (small, _, fits) = asked(&mut core, (1, 0), (1_000, 50));
    assert!(
        fits,
        "1,234 bytes behind one frame of 8,426 are 9,660; the whole sum's 33,435,602 pass the 25,000,000 of 50 ms"
    );
    let object = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: OBJECT as u32,
    };
    for id in &longer[..4] {
        core.read_started(*id);
        let bytes = serve_bytes(OBJECT).into();
        assert!(core.chunk(*id, object, 0..OBJECT as u64, bytes, &[], AT));
    }
    let first = sent(&mut core, AT);
    assert_eq!(
        (
            first.len(),
            first.iter().filter(|frame| frame.0 == 0).count()
        ),
        (15, 15),
        "15 granted fragments are 126,390 of the bucket's 131,072 bytes, and a 16th makes 134,816"
    );
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 1_000,
    };
    core.read_started(small);
    let bytes = serve_bytes(1_000).into();
    assert!(core.chunk(small, manifest, 0..1_000, bytes, &[], AT));
    core.read_done(small, ReadEnd::Complete(manifest), AT);
    assert_eq!(
        sent(&mut core, AT),
        [(1, Kind::Data, 0)],
        "the short read's frame leaves in the poll its read ends, ahead of the 16th fragment"
    );
    core.check_indexes();
}

/// The floor replenishes 67,500 bytes in 135 microseconds, enough for eight full frames (67,408 bytes).
#[test]
fn a_get_of_one_fragment_leads_the_batch_behind_its_read_where_the_shaper_admits_every_batch() {
    let mut core = floor_core_of(256);
    let longer: Vec<RequestId> = (0..GETS as u16)
        .map(|slot| {
            let (id, _, fits) = asked(&mut core, (0, slot), (OBJECT as u64, 100));
            assert!(fits, "128 reads' 33,434,368 bytes leave in 66.9 ms");
            id
        })
        .collect();
    let (small, _, fits) = asked(&mut core, (1, 0), (1_000, 1));
    assert!(
        fits,
        "1,234 bytes behind one frame of 8,426 are 9,660 of the 500,000 that 1 ms carries"
    );
    let object = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: OBJECT as u32,
    };
    for id in &longer[..16] {
        core.read_started(*id);
        let bytes = serve_bytes(OBJECT).into();
        assert!(core.chunk(*id, object, 0..OBJECT as u64, bytes, &[], AT));
    }
    let first = batch(&mut core, AT, 8);
    assert_eq!(
        (
            first.len(),
            first.iter().filter(|frame| frame.0 == 0).count()
        ),
        (8, 8),
        "eight fragments are 67,408 of the bucket's 131,072 bytes"
    );
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 1_000,
    };
    core.read_started(small);
    let bytes = serve_bytes(1_000).into();
    assert!(core.chunk(small, manifest, 0..1_000, bytes, &[], AT));
    core.read_done(small, ReadEnd::Complete(manifest), AT);
    let mut second = vec![(1, Kind::Data, 0)];
    second.extend((0..4).chain(0..3).map(|index| (0, Kind::Data, index)));
    assert_eq!(
        batch(&mut core, AT + 135, 8),
        second,
        "the short read's frame leads the batch, the third longer read's four follow, and the fourth's take the last three places"
    );
    core.check_indexes();
}

/// Each 200-microsecond interval replenishes 100,000 bytes, more than any of the first five batches spends. The final 127,624-byte batch therefore starts with the full 131,072-byte budget.
#[test]
fn eight_short_reads_frames_stand_behind_each_frame_of_a_longer_read_to_the_batch_s_end() {
    let mut core = floor_core_of(256);
    let object = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: OBJECT as u32,
    };
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 1_000,
    };
    for slot in 0..36 {
        let (id, _, fits) = asked(&mut core, (0, slot), (OBJECT as u64, 100));
        assert!(fits, "36 reads' 9,403,416 bytes leave in 18.8 ms");
        core.read_started(id);
        let bytes = serve_bytes(OBJECT).into();
        assert!(core.chunk(id, object, 0..OBJECT as u64, bytes, &[], AT));
    }
    for slot in 0..72 {
        let (id, _, fits) = asked(&mut core, (1, slot), (1_000, 2));
        assert!(
            fits,
            "72 frames of 1,234 bytes behind nine of 8,426 are 164,682 of the 1,000,000 that 2 ms carry"
        );
        core.read_started(id);
        let bytes = serve_bytes(1_000).into();
        assert!(core.chunk(id, manifest, 0..1_000, bytes, &[], AT));
        core.read_done(id, ReadEnd::Complete(manifest), AT);
    }
    let peers = |frames: Vec<(u16, Kind, u32)>| -> Vec<u16> {
        frames.iter().map(|frame| frame.0).collect()
    };
    let (short, longer) = (|count: usize| vec![1u16; count], vec![0u16]);
    let batches = [
        [longer.clone(), short(8), longer.clone(), short(6)].concat(),
        [short(2), longer.clone(), short(8), longer.clone(), short(4)].concat(),
        [short(4), longer.clone(), short(8), longer.clone(), short(2)].concat(),
        [short(6), longer.clone(), short(8), longer.clone()].concat(),
        [short(8), longer.clone(), short(7)].concat(),
        [short(1), vec![0; 15]].concat(),
    ];
    for (poll, expected) in batches.iter().enumerate() {
        assert_eq!(
            &peers(batch(&mut core, AT + 200 * poll as u64, 16)),
            expected,
            "batch {poll}: one frame of a longer read, then eight short reads' fragments, to the batch's sixteenth frame"
        );
    }
    core.check_indexes();
}

/// The first batch leaves 4,682 bytes in the bucket, and each 10-microsecond interval replenishes 5,000. Eight 1,234-byte frames and one 8,426-byte frame are 18,298 bytes, 36.6 microseconds at the floor.
#[test]
fn every_short_get_admitted_behind_longer_reads_leaves_inside_its_millisecond() {
    let mut core = floor_core_of(256);
    let object = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: OBJECT as u32,
    };
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 1_000,
    };
    for slot in 0..36 {
        let (id, _, fits) = asked(&mut core, (0, slot), (OBJECT as u64, 100));
        assert!(fits, "36 reads' 9,403,416 bytes leave in 18.8 ms");
        core.read_started(id);
        let bytes = serve_bytes(OBJECT).into();
        assert!(core.chunk(id, object, 0..OBJECT as u64, bytes, &[], AT));
    }
    assert_eq!(
        batch(&mut core, AT, 16).len(),
        15,
        "15 fragments are 126,390 of the bucket's 131,072 bytes"
    );
    let mut admitted = 0;
    for slot in 0..250 {
        let (id, _, fits) = asked(&mut core, (1, slot), (1_000, 1));
        if fits {
            admitted += 1;
            core.read_started(id);
            let bytes = serve_bytes(1_000).into();
            assert!(core.chunk(id, manifest, 0..1_000, bytes, &[], AT));
            core.read_done(id, ReadEnd::Complete(manifest), AT);
        }
    }
    let mut left: Vec<(u64, u16)> = Vec::new();
    for poll in 1..=150 {
        let at = STEP_US * poll;
        let frames = batch(&mut core, AT + at, 16);
        let data = frames.iter().filter(|frame| frame.1 == Kind::Data);
        left.extend(data.map(|frame| (at, frame.0)));
    }
    let last = (left.iter().rposition(|frame| frame.1 == 1)).expect("a short read sent its frame");
    let short: Vec<u64> = (left.iter().filter(|frame| frame.1 == 1))
        .map(|frame| frame.0)
        .collect();
    let late = short.iter().filter(|at| **at > 1_000).count();
    assert_eq!(
        (short.len(), late),
        (admitted, 0),
        "each admitted short GET's fragment leaves inside its millisecond; the last left at {:?}",
        short.last()
    );
    assert_eq!(
        (admitted, core.report().refused_deadline),
        (216, 34),
        "the 216th's 266,544 bytes of short frames stand behind 27 longer frames' 227,502, 494,046 of the 500,000 that 1 ms carries; the 217th's 267,778 behind 28 frames' 235,928 pass it"
    );
    let runs = left[..=last].split(|frame| frame.1 == 0);
    assert_eq!(
        (runs.clone().count() - 1, runs.map(<[_]>::len).max()),
        (26, Some(8)),
        "a longer read's frame left behind each eight of the 216 short reads' frames but the last eight"
    );
    core.check_indexes();
}

#[test]
fn short_gets_are_refused_once_their_own_frames_pass_their_deadline() {
    let mut core = floor_core_of(256);
    let fragment = u64::from(FRAGMENT_LEN);
    let asks: Vec<(RequestId, Header, bool)> = (0..200)
        .map(|slot| asked(&mut core, (0, slot), (fragment, 1)))
        .collect();
    assert!(
        asks[..59].iter().all(|ask| ask.2),
        "59 frames of 8,426 bytes are 497,134 of the 500,000 that 1 ms carries"
    );
    assert!(
        asks[59..].iter().all(|ask| !ask.2),
        "a 60th frame makes 505,560"
    );
    assert_eq!(core.report().refused_deadline, 141);
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
        ..asks[0].1
    };
    core.cancel(session(4), &cancel, AT);
    assert!(
        asked(&mut core, (1, 0), (fragment, 1)).2,
        "the cancelled read's frame left the short sum"
    );
    assert!(!asked(&mut core, (1, 1), (fragment, 1)).2);
    core.check_indexes();
}

/// An object with no bytes takes one frame of 234 bytes, all headers, and the frame counts from the GET's admission to its first send: at the bound the read was admitted with, behind the manifest and behind a send that left the frame. A frame that left gives its place back, and its repeat takes none.
#[test]
fn a_hit_with_no_bytes_counts_its_frame_s_headers_until_their_first_send() {
    let mut core = floor_core_of(256);
    for slot in 0..59 {
        assert!(asked(&mut core, (0, slot), (u64::from(FRAGMENT_LEN), 1)).2);
    }
    let mut slots = 0..;
    let mut ask = |core: &mut Core<Chunk>| asked(core, (1, slots.next().unwrap()), (0, 1));
    let empty: Vec<RequestId> = (0..12)
        .map(|_| ask(&mut core))
        .map(|(id, _, fits)| {
            assert!(
                fits,
                "59 frames are 497,134 bytes and 12 more are 499,942 of 500,000"
            );
            id
        })
        .collect();
    assert!(!ask(&mut core).2, "a 13th makes 500,176");
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 0,
    };
    for id in empty {
        core.read_started(id);
        core.read_done(id, ReadEnd::Complete(manifest), AT);
    }
    core.check_indexes();
    assert!(!ask(&mut core).2, "behind the manifests");
    core.poll(AT, 128, |_| 0);
    core.check_indexes();
    assert!(!ask(&mut core).2, "behind a send that took no frame");
    let first = |core: &mut Core<Chunk>, now_us| {
        let mut left = 0;
        core.poll(now_us, 128, |frames| {
            left = frames
                .take_while(|out| out.header.kind != Kind::Data)
                .count();
            left + 1
        });
    };
    first(&mut core, AT);
    core.check_indexes();
    assert!(ask(&mut core).2, "the frame that left gave its place back");
    assert!(!ask(&mut core).2);
    let repeat = AT + CONFIG.retry_us;
    core.tick(repeat);
    first(&mut core, repeat);
    core.check_indexes();
}

#[test]
fn a_longer_get_is_asked_against_every_unsent_byte_and_a_short_one_against_the_short_ones() {
    let mut core = floor_core_of(64);
    let fragment = u64::from(FRAGMENT_LEN);
    for slot in 0..50 {
        assert!(
            asked(&mut core, (0, slot), (fragment, 2)).2,
            "50 frames are 421,300 of the 1,000,000 bytes that 2 ms carry"
        );
    }
    assert!(
        !asked(&mut core, (1, 0), (69 * fragment, 2)).2,
        "69 fragments' 581,394 bytes pass the 578,700 the short reads left"
    );
    assert!(
        asked(&mut core, (1, 1), (68 * fragment, 2)).2,
        "68 fragments' 572,968 bytes fit them and leave 5,732"
    );
    assert!(
        asked(&mut core, (1, 2), (fragment, 2)).2,
        "a 51st short read stands behind 421,300 bytes and seven longer frames: 488,708 with its own"
    );
    assert!(
        !asked(&mut core, (1, 3), (2 * fragment, 2)).2,
        "two fragments' 16,852 bytes pass what the whole sum left"
    );
    assert_eq!(core.report().refused_deadline, 2);
    core.check_indexes();
}

#[test]
fn a_bound_of_two_fragments_whose_manifest_counts_one_enters_the_short_sum_at_its_bind() {
    let mut core = floor_core_of(64);
    let fragment = u64::from(FRAGMENT_LEN);
    assert!(
        asked(&mut core, (1, 0), (57 * fragment, 1)).2,
        "57 fragments are 480,282 of the 500,000 bytes that 1 ms carries"
    );
    let (two, _, fits) = asked(&mut core, (1, 1), (2 * fragment, 1));
    assert!(fits, "16,852 more make 497,134");
    let one = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: FRAGMENT_LEN,
    };
    core.read_started(two);
    let bytes = serve_bytes(FRAGMENT_LEN as usize).into();
    assert!(core.chunk(two, one, 0..fragment, bytes, &[], AT));
    core.check_indexes();
    let fits: Vec<bool> = (0..58)
        .map(|slot| asked(&mut core, (0, slot), (fragment, 1)).2)
        .collect();
    assert!(
        fits[..51].iter().all(|fits| *fits),
        "the 51st stands behind the bound read's frame, 50 short frames and seven longer frames: 497,134 with its own"
    );
    assert!(
        fits[51..].iter().all(|fits| !*fits),
        "the 52nd stands behind 52 short frames and seven longer frames: 505,560 with its own"
    );
    let (short, _, fits) = asked(&mut core, (1, 2), (1_000, 100));
    assert!(fits);
    let two = Manifest {
        body_len: 2 * FRAGMENT_LEN,
        ..one
    };
    core.read_started(short);
    let bytes = serve_bytes(2 * FRAGMENT_LEN as usize).into();
    assert!(core.chunk(short, two, 0..2 * fragment, bytes, &[], AT));
    core.check_indexes();
}

/// What the wake of GETs parked behind one upload showed.
#[derive(Debug, PartialEq, Eq)]
struct Woken {
    /// Each GET's outcome at its client, in the order asked.
    outcomes: Vec<Option<Outcome>>,
    /// Read commands the volume took for them, submitted or waiting.
    commands: bool,
    /// Reads the volume completed for them.
    complete: u64,
    refused: u64,
}

/// One round at the instant `now_us`: both clients poll, each link advances one turn, the disk ticks and the owner polls.
pub(super) fn instant(scene: &mut Scene<'_, '_>, now_us: u64) {
    let turn = scene.turn;
    let [uploader, reader] = &mut scene.clients;
    let [up, down] = &scene.nets;
    let (control, owner) = (&scene.control, &mut scene.owner);
    let mut upload = || {
        let _ = uploader.poll(now_us);
    };
    let mut fetch = || {
        let _ = reader.poll(now_us);
    };
    let mut first = || up.borrow_mut().advance(turn);
    let mut second = || down.borrow_mut().advance(turn);
    let mut tick = || control.tick(64);
    let mut serve = || owner.poll(now_us);
    round(&mut [
        Act::new(Actor::Client(0), &mut upload),
        Act::new(Actor::Client(1), &mut fetch),
        Act::new(Actor::Link(0), &mut first),
        Act::new(Actor::Link(1), &mut second),
        Act::new(Actor::Disk(0), &mut tick),
        Act::new(Actor::Owner(0), &mut serve),
    ]);
    scene.turn += 1;
}

/// `gets` GETs with 2 ms to their deadline park behind an upload of two fragments at a floor-shaped owner, all in one owner turn. The upload then ends, and the owner wakes them with `left_us` to count, 1.6 ms and `left_us` ahead of their deadline.
///
/// The object's record ends at 16,896 bytes, three DATA frames of 17,598 wire bytes, and the floor carries 500 bytes each microsecond.
fn woken(gets: usize, left_us: u64) -> Woken {
    let mut seen = None;
    four_slot_scene(|mut scene| {
        for exceeded in [0, 1] {
            scene.owner.transport_mut().exceeded = Some(exceeded);
            drive(&mut scene, Shaper::CONTROL_US / 100 + 1);
        }
        scene.owner.transport_mut().exceeded = None;
        let rate = scene.owner.serve_report().shaped_bytes_per_s;
        assert_eq!(rate, Shaper::FLOOR);
        let (put, object) = open_upload(&mut scene);
        let asked_us = scene.turn * 100;
        let ids: Vec<RequestId> = (0..gets)
            .map(|_| {
                let reader = &mut scene.clients[1];
                reader.get(key(NAME), 0, 1 << 20, asked_us, 2_000).unwrap()
            })
            .collect();
        for _ in 0..400 {
            if scene.owner.parked_count() > 0 {
                break;
            }
            instant(&mut scene, asked_us);
        }
        assert_eq!(scene.owner.parked_count() as usize, gets, "one turn parks");
        let before = scene.owner.volume_report();
        let rest = &object[FRAGMENT_LEN as usize..];
        scene.clients[0].supply(put, 1, rest).unwrap();
        let mut outcomes = vec![None; gets];
        for _ in 0..2_000 {
            if outcomes.iter().all(Option::is_some) {
                break;
            }
            instant(&mut scene, asked_us + 400 - left_us);
            for (id, outcome) in ids.iter().zip(&mut outcomes) {
                while scene.clients[1].take(*id).is_some() {}
                *outcome = scene.clients[1].outcome(*id);
            }
        }
        let volume = scene.owner.volume_report();
        let taken =
            |report: crate::storage::VolumeReport| report.reads_submitted + report.reads_waited;
        seen = Some(Woken {
            outcomes,
            commands: taken(volume) > taken(before),
            complete: volume.complete - before.complete,
            refused: scene.owner.serve_report().refused_deadline,
        });
    });
    seen.unwrap()
}

#[test]
fn a_woken_get_whose_bytes_cannot_leave_by_its_deadline_is_refused_with_no_read() {
    let pressure = Outcome::Pressure(Status::RequestPressure);
    assert_eq!(
        woken(1, 30),
        Woken {
            outcomes: vec![Some(pressure)],
            commands: false,
            complete: 0,
            refused: 1,
        },
        "30 us carry 15,000 bytes"
    );
    assert_eq!(
        woken(1, 40),
        Woken {
            outcomes: vec![Some(Outcome::Complete)],
            commands: true,
            complete: 1,
            refused: 0,
        },
        "40 us carry 20,000 bytes"
    );
}

#[test]
fn a_woken_get_s_bytes_count_against_the_get_woken_behind_it() {
    let pressure = Outcome::Pressure(Status::RequestPressure);
    assert_eq!(
        woken(2, 50),
        Woken {
            outcomes: vec![Some(Outcome::Complete), Some(pressure)],
            commands: true,
            complete: 1,
            refused: 1,
        },
        "50 us carry 25,000 bytes: one GET's 17,598 and not two GETs' 35,196"
    );
}

#[test]
fn an_unshaped_core_charges_a_read_s_bound_with_no_look_and_a_shaped_one_looks() {
    let table = RequestTable::<Request<Chunk>>::new(16, 2, 8);
    let mut core = Core::new(CONFIG, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut looks = Vec::new();
    let mut ask = |core: &mut Core<Chunk>, slot| {
        let header = Header {
            remaining_ms: 3,
            metadata_len: 1 << 10,
            body_len: 1 << 20,
            ..get(slot, 1, 4)
        };
        let GetOutcome::Read { id, .. } = core.get(session(4), &header, AT) else {
            panic!("a fresh GET");
        };
        let bound = |look| {
            looks.push(look);
            HALF
        };
        core.serve.admit_bytes(&mut core.requests, id, bound, AT)
    };
    assert!(ask(&mut core, 0), "an unshaped core admits every read");
    core.control(0, Some(0));
    core.control(AT, Some(1));
    assert_eq!(core.report().shaped_bytes_per_s, Shaper::FLOOR);
    assert!(
        !ask(&mut core, 1),
        "the unshaped read's 539,264 bytes stand in the sum, so a second read's pass the 700,000 that 1.4 ms carry"
    );
    assert_eq!(looks, [false, true]);
    core.check_indexes();
}

#[test]
fn a_get_that_ends_at_its_deadline_under_a_rewrite_that_never_ends_leaves_no_later_get_waiting() {
    use super::owner_tests::{client, open, pool, start_on};
    use crate::bind::DeviceKind;
    use crate::storage::device::Operation;
    use crate::storage::owner_fixture::{arena, storage};
    use crate::storage::volume_fixture::OfKind;
    const WAIT_US: u64 = 5_000;
    const BEHIND: u64 = 10;
    let storage = storage(8);
    let buffers = arena(8);
    let _kind = OfKind::hold(|facts| {
        let shape = AttachShape::facts(DeviceKind::Nvme);
        (facts.kind, facts.read_share) = (DeviceKind::Nvme, shape.read_share);
    });
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 43, [Faults::default(); 2]);
    let (metadata, body) = (10, 9_000);
    let object = payload(metadata + body, 44);
    let mut device = Device::new(&storage, &buffers);
    let on = (device.volume).rewrite_in_place(true, &mut EngineBudget::new(1 << 20));
    assert_eq!(on, Ok(true));
    publish(&storage, &mut device, &key(1), metadata, &object);
    let (mut owner, control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let mut turn = open(&mut client, &mut owner, &control, &nets, 0);
    let laid = control.accepted(Operation::Write);
    let mut held_write = None;
    let mut ask = |held_write: &mut Option<_>| {
        let id = client
            .get(key(1), metadata as u32, body as u32, turn * 100, WAIT_US)
            .unwrap();
        let mut ended = None;
        loop {
            turn += 1;
            nets[0].borrow_mut().advance(turn);
            let _ = client.poll(turn * 100);
            while client.take(id).is_some() {}
            owner.poll(turn * 100);
            if held_write.is_none() && control.accepted(Operation::Write) > laid {
                let token = control.held()[0].token;
                control.hold(token);
                *held_write = Some(token);
            }
            control.tick(64);
            if ended.is_none()
                && let Some(outcome) = client.outcome(id)
            {
                assert!(client.retire(id), "an ended GET's record goes back");
                ended = Some((outcome, turn + BEHIND));
            }
            if let Some((outcome, until)) = ended
                && (outcome == Outcome::Complete || turn == until)
            {
                return (outcome, owner.read_count().expect("nvme counts"));
            }
        }
    };
    let ended = (0..200).find_map(|_| {
        let (outcome, count) = ask(&mut held_write);
        (outcome != Outcome::Complete).then_some((outcome, count.rewrites_abandoned))
    });
    assert_eq!(
        ended,
        Some((Outcome::Failed(Status::TimedOut), 1)),
        "the GET that asked for the rewrite ends at its deadline, and the write is given up there"
    );
    for later in 0..3 {
        assert_eq!(
            ask(&mut held_write).0,
            Outcome::Missing,
            "GET {later} behind the write that never ends"
        );
    }
}
