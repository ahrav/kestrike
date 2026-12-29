//! The served case on the serving gate's shape: an owner that [`HostGate::serving`] started on an `ebs` composition
//! serves a PUT and then a GET of one whole extent through `serve`, for a client that holds source slots on a link
//! the case keeps. The cases read how that transfer runs on the shape: one command for the extent each way, one
//! response buffer from the read's admission through the turn in which its last fragment leaves, which the owner
//! keeps until the client's final acknowledgement, the extent's verification inside one turn's budget or across
//! turns, and the client's grant as the pace of the fragments.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    EBS, acquired, arena, attachment, brought_up, device, refused_before_the_attach, shaped,
    stopped,
};
use crate::host::HostGate;
use crate::host::fencer_tests::{Driving, shared_table};
use crate::host::serve::loop_tests::{CLIENT_END, OWNER_END, ROUND_US};
use crate::host::serve::tests::{Wire, endpoint_on};
use crate::host::serve::{Attachment, serve};
use crate::net::link::{Faults, LinkEnd, Net, network};
use crate::net::owner_tests::{OWNER, collect, payload, sourced_client};
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::net::{
    Client, FRAGMENT_LEN, FragmentGeometry, Header, Kind, Outcome as Fetched, PrepareRefused,
    Releases, RequestId, SessionState, UploadOutcome,
};
use crate::storage::device::sim::SimControl;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, DEPTH, TICK};
use crate::storage::warm_sim::{object_key, storage, storage_sized};
use crate::storage::{
    AttachShape, CacheVersion, Crc32c, EXTENT_PAYLOAD, EngineBudget, Operation, PoolKind,
    ShapeMember, ShapeRefusal, Storage, TickConfig,
};

/// The fragments of one whole extent's payload.
const FRAGMENTS: u32 = (EXTENT_PAYLOAD / FRAGMENT_LEN as u64) as u32;
const _: () = assert!(FRAGMENTS == 31 && EXTENT_PAYLOAD == 31 * FRAGMENT_LEN as u64);

const UNITS: usize = 6 * (EXTENT_PAYLOAD as usize).div_ceil(crate::storage::IO_UNIT);

/// [`storage_of`](super::storage_of) whose caps admit one whole extent's payload as a body and no metadata, so
/// its largest object is one extent.
fn storage_holding_an_extent(shape: AttachShape) -> Storage<TestPlatform> {
    storage_sized(UNITS, |config| {
        shaped(config, shape);
        config.body_cap = EXTENT_PAYLOAD as usize;
        config.metadata_cap = Some(0);
    })
}

/// The world outside the served owner: each round advances the link, polls the client and ticks the device.
struct Outside<'w> {
    client: RefCell<Client<'w, LinkEnd<'w>>>,
    net: Rc<RefCell<Net<'w>>>,
    control: SimControl,
    turn: Cell<u64>,
    /// The highest cumulative grant a GET or an ACK of the client carried so far.
    granted: Cell<u32>,
}

impl Outside<'_> {
    fn now(&self) -> u64 {
        self.turn.get() * ROUND_US
    }

    /// Runs one round and returns its time, the owner's next poll time.
    fn round(&self) -> u64 {
        let turn = self.turn.get();
        assert!(turn < 4_000, "the tenure never ended");
        let now = self.now();
        self.net.borrow_mut().advance(turn);
        self.client.borrow_mut().poll(now);
        // A frame of this poll stays in flight until the owner's next poll, so this reading misses no grant.
        let grants = (self.in_flight(OWNER_END).into_iter())
            .filter(|header| matches!(header.kind, Kind::Get | Kind::Ack))
            .map(|header| header.grant);
        self.granted.set(grants.fold(self.granted.get(), u32::max));
        self.control.tick(64);
        self.turn.set(turn + 1);
        now
    }

    /// The header of each frame in flight toward end `toward`.
    fn in_flight(&self, toward: usize) -> Vec<Header> {
        let mut headers = Vec::new();
        self.net.borrow_mut().retain(toward, |bytes| {
            let frame = crate::net::parse(Crc32c::detect(), bytes, false);
            headers.extend(frame.map(|frame| frame.header()));
            true
        });
        headers
    }
}

/// The client's side of the case: a PUT of `object` under key 1, then a GET of that key.
struct Transfer<'o> {
    object: &'o [u8],
    put: Option<RequestId>,
    prepared: bool,
    /// The fragments of `object` the upload took.
    supplied: usize,
    get: Option<RequestId>,
    /// The bytes the GET surfaced, in order.
    bytes: Vec<u8>,
}

impl Transfer<'_> {
    /// Advances the requests at `now`: starts the PUT under an active session, prepares it and supplies its
    /// fragments as the owner admits them, starts the GET once the PUT published, and takes the GET's fragments.
    /// Returns the GET's outcome once the client has it.
    fn step<'m>(&mut self, client: &mut Client<'m, LinkEnd<'m>>, now: u64) -> Option<Fetched> {
        let key = object_key(1);
        let Some(put) = self.put else {
            if client.state() == SessionState::Active {
                let begun = client.put(key, CacheVersion(0), now, 30_000_000);
                self.put = Some(begun.expect("an admitted PUT"));
            }
            return None;
        };
        if let Some(get) = self.get {
            collect(client, get, &mut self.bytes);
            return client.outcome(get);
        }
        if !self.prepared {
            let prepared = client.prepare(put, 0, self.object.len() as u32, 60_000);
            assert!(
                matches!(prepared, Ok(()) | Err(PrepareRefused::Phase)),
                "{prepared:?}"
            );
            self.prepared = prepared.is_ok();
        }
        let total = self.object.len() as u64;
        while let Some(first) = client.put_first(put).filter(|_| self.prepared) {
            let next = self.supplied as u32;
            if u64::from(next) >= FragmentGeometry::cut_fragments(first, total) {
                break;
            }
            let range = FragmentGeometry::cut_fragment(first, next, total);
            let piece = &self.object[range.start as usize..range.end as usize];
            if client.supply(put, next, piece).is_err() {
                break;
            }
            self.supplied += 1;
        }
        match client.put_outcome(put) {
            None => {}
            Some(UploadOutcome::Published) => {
                let got = client.get(key, 0, EXTENT_PAYLOAD as u32, now, 30_000_000);
                self.get = Some(got.expect("an admitted GET"));
            }
            Some(outcome) => panic!("the PUT ended {outcome:?}"),
        }
        None
    }
}

/// One serving turn of the GET, read behind the owner's poll.
struct Turn {
    /// The volume's payload commands so far: reads submitted, writes submitted.
    commands: (u64, u64),
    /// The volume's reads that ended `Complete`.
    complete: u64,
    /// The bytes of arrived reads the volume verified.
    verified: u64,
    /// The read-response buffers out of the owner's arena.
    held: u32,
    /// Of those, the buffers behind a live handle. A buffer whose handle dropped while a device reads it is out and
    /// is none of these.
    retained: u32,
    /// The references the case's two devices hold to the arena's buffers: the read commands the disk holds, each
    /// of which names a read buffer, and the transmit references the link holds, for the datagrams in flight and
    /// for the delivered ones.
    referred: (usize, usize),
    /// The kind and index of each frame in flight toward the owner behind its poll, which the link kept from that
    /// poll. An ACK's index is the client's receipt base: the fragments it holds in order from the first.
    kept: Vec<(Kind, u32)>,
    /// The index of each DATA fragment in flight toward the client.
    data: Vec<u32>,
    /// [`Outside::granted`] at the owner's poll.
    granted: u32,
}

/// A PUT and then a GET of `object`, served by an owner that [`HostGate::serving`] started on an `ebs` composition
/// whose volume ticks under `tick`: the GET's bytes and each of its serving turns.
fn served(object: &[u8], tick: TickConfig) -> (Vec<u8>, Vec<Turn>) {
    served_over(object, tick, Vec::new())
}

/// [`served`] over a link that runs `rules` at each send.
fn served_over(object: &[u8], tick: TickConfig, rules: Vec<Rule>) -> (Vec<u8>, Vec<Turn>) {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
    let arena = arena(EBS.buffer_bytes, EBS.buffer_bytes);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let storage = storage_holding_an_extent(EBS);

    let (wire, client_wire) = (Wire::new(), Wire::new());
    let (receive, client_pool) = (wire.pool(), client_wire.pool());
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let sourcing = crate::storage::owner_fixture::arena(4);
    let sources = crate::net::sources(&sourcing, 4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8400, 21, [Faults::default(); 2]);
    let rules = Chain::new(rules, &[], &MANIFEST).expect("rules inside the link's bounds");
    net.borrow_mut().set_rules(rules);
    let nonce = |nonce: &mut [u8; 16]| {
        nonce[0] = 2;
        Ok(())
    };
    let client = sourced_client(0, &client_pool, &releases, client_end, sources, nonce);
    let outside = Outside {
        client: RefCell::new(client),
        net,
        control,
        turn: Cell::new(0),
        granted: Cell::new(0),
    };
    let endpoint = endpoint_on(&wire, &receive, owner_end);
    let attached = Attachment {
        tick,
        ..attachment(&storage, EBS.table_depth)
    };
    let owner = brought_up(&gate, tenure, attached, endpoint, || outside.round());
    outside.client.borrow_mut().session(outside.now());

    let transfer = RefCell::new(Transfer {
        object,
        put: None,
        prepared: false,
        supplied: 0,
        get: None,
        bytes: Vec::new(),
    });
    let mut turns = Vec::new();
    let stop = AtomicBool::new(false);
    let left = Cell::new(None::<u64>);
    let served = serve(
        &gate,
        owner,
        &stop,
        || {
            match left.get() {
                None => {
                    let fetched = (transfer.borrow_mut())
                        .step(&mut outside.client.borrow_mut(), outside.now());
                    if let Some(outcome) = fetched {
                        assert_eq!(outcome, Fetched::Complete);
                        left.set(Some(crate::net::owner_tests::RECEIPT_TURNS));
                    }
                }
                Some(0) => stop.store(true, Ordering::Release),
                Some(rounds) => left.set(Some(rounds - 1)),
            }
            outside.round()
        },
        |owner, _| {
            if transfer.borrow().get.is_some() {
                let report = owner.volume_report();
                let responses = arena.report(PoolKind::ReadResponse);
                let data = (outside.in_flight(CLIENT_END).into_iter())
                    .filter(|header| header.kind == Kind::Data)
                    .map(|header| header.index);
                let reads = (outside.control.held().into_iter())
                    .filter(|command| command.operation == Operation::Read);
                let kept = (outside.in_flight(OWNER_END).into_iter())
                    .map(|header| (header.kind, header.index));
                turns.push(Turn {
                    commands: (report.reads_submitted, report.writes_submitted),
                    complete: report.complete,
                    verified: report.validated_bytes,
                    held: responses.count - responses.free,
                    retained: responses.application,
                    referred: (reads.count(), outside.net.borrow().nic_held()),
                    kept: kept.collect(),
                    data: data.collect(),
                    granted: outside.granted.get(),
                });
            }
            None
        },
        &mut std::io::sink(),
        u64::MAX,
    );
    stopped(served);
    (transfer.into_inner().bytes, turns)
}

/// The bytes each serving turn added to the volume's verified bytes, for the turns that added some. The read's
/// bytes arrive behind the first turn, which admits it.
fn verification(turns: &[Turn]) -> Vec<u64> {
    let steps = (turns.windows(2)).map(|pair| pair[1].verified - pair[0].verified);
    steps.filter(|&step| step > 0).collect()
}

/// The index of each fragment in flight toward the client in one of `turns`, in order and once each.
fn fragments(turns: &[Turn]) -> Vec<u32> {
    let mut sent: Vec<u32> = turns.iter().flat_map(|turn| turn.data.clone()).collect();
    sent.sort_unstable();
    sent.dedup();
    sent
}

/// A PUT of one whole extent's payload, 31 fragments, publishes through an owner the serving gate started on the
/// `ebs` composition, and a GET then returns its bytes. On the shape that transfer runs so: the extent takes one
/// write command and one read command; one turn verifies the read's bytes and the read ends `Complete` in the
/// turn its first fragments leave, so the volume's one hand-off holds all 31; the read's one response buffer is
/// out from the GET's admission through the turn in which its last fragment leaves, and back by the last turn;
/// and the turn of that hand-off sends the fragments below the client's grant and no more, as every later turn
/// does, so the client's window paces the fragments of the one chunk.
#[test]
fn a_put_and_then_a_get_of_one_whole_extent_are_served_on_the_ebs_composition() {
    let object = payload(EXTENT_PAYLOAD as usize, 0x5e2d);
    let (bytes, turns) = served(&object, TICK);
    assert!(bytes == object, "the GET's bytes are the PUT's");

    let sends = |turn: &Turn| !turn.data.is_empty();
    let first = turns.iter().position(sends).expect("a fragment left");
    let last = turns.iter().rposition(sends).expect("a fragment left");
    assert!(turns.iter().all(|turn| turn.commands == (1, 1)));
    let complete: Vec<u64> = turns.iter().map(|turn| turn.complete).collect();
    assert_eq!(complete[..first], vec![0; first]);
    assert_eq!(complete[first..], vec![1; turns.len() - first]);
    assert_eq!(
        verification(&turns).len(),
        1,
        "one turn verified the extent"
    );

    assert_eq!(fragments(&turns), (0..FRAGMENTS).collect::<Vec<_>>());
    assert!(turns[..=last].iter().all(|turn| turn.held == 1));
    assert_eq!(turns.last().map(|turn| turn.held), Some(0));

    let granted = turns[first].granted;
    assert!(
        granted < FRAGMENTS,
        "premise: the first grant ends inside the extent"
    );
    assert_eq!(turns[first].data, (0..granted).collect::<Vec<_>>());
    for turn in &turns {
        assert!(
            turn.data.iter().all(|&index| index < turn.granted),
            "fragments {:?} left under a grant of {}",
            turn.data,
            turn.granted
        );
    }
}

/// The polls of the owner from which the link of the case below keeps the client's final acknowledgement. They
/// pass in less than the retry time behind which the owner sends an unacknowledged fragment again.
const WITHHELD: u64 = 3;
const _: () = assert!(WITHHELD * ROUND_US < OWNER.serve.retry_us);

/// The owner keeps the read's one response buffer until the client's final acknowledgement, and the poll that
/// takes the acknowledgement returns the buffer to the arena. The served case reads the buffer out through the
/// turn in which its last fragment leaves, where the link's reference to a fragment in flight keeps it out
/// whether or not the owner holds it. This case's link delivers each ACK whose receipt base is the extent's 31
/// fragments [`WITHHELD`] turns late, so the client holds every fragment while that many polls of the owner
/// cannot take its final acknowledgement. At each of those polls the buffer is out behind a live handle while
/// the disk holds no read command and the link no transmit reference, so the owner's retained chunk alone keeps
/// it out. The next poll takes the acknowledgement, and the buffer is back behind it. An owner that released
/// the buffer once its last fragment had left would have it back at the first of those polls.
#[test]
fn the_owner_keeps_the_response_buffer_until_the_final_acknowledgement_and_returns_it_behind_it() {
    let final_acks = Selector::All(vec![
        Selector::Toward(OWNER_END),
        Selector::Kind(Kind::Ack),
        Selector::Fragments {
            first: FRAGMENTS,
            last: FRAGMENTS,
        },
    ]);
    let late = Rule::new(final_acks, Effect::Delay(WITHHELD));
    let object = payload(EXTENT_PAYLOAD as usize, 0x5e2d);
    let (bytes, turns) = served_over(&object, TICK, vec![late]);
    assert!(bytes == object, "the GET's bytes are the PUT's");

    let first = turns.iter().position(|turn| !turn.kept.is_empty());
    let first = first.expect("the link kept a frame from a poll of the owner");
    assert_eq!(
        fragments(&turns[..first]),
        (0..FRAGMENTS).collect::<Vec<_>>(),
        "premise: every fragment left ahead of the withheld polls"
    );
    let (waiting, behind) = (turns[first..].split_at_checked(WITHHELD as usize))
        .expect("the owner polls on while the acknowledgement is withheld");
    for turn in waiting {
        assert_eq!(
            turn.kept,
            [(Kind::Ack, FRAGMENTS)],
            "premise: the link keeps the one ACK that says the client holds every fragment, and no other frame"
        );
        assert_eq!(turn.referred, (0, 0), "no device refers to a buffer");
        assert_eq!(
            (turn.held, turn.retained),
            (1, 1),
            "the owner's handle keeps the response buffer out"
        );
    }
    let taken = behind.first().expect("a poll behind the withheld ones");
    assert!(taken.kept.is_empty(), "that poll takes the acknowledgement");
    assert!(
        behind.iter().all(|turn| turn.held == 0),
        "the buffer is back behind the acknowledgement"
    );
}

/// Under a turn budget of 32,768 verified bytes the extent's one read command verifies across eight turns or more,
/// each inside the budget, and hands nothing off until the last: no fragment leaves before the verification
/// ends, and the GET returns the PUT's bytes.
#[test]
fn a_whole_extent_s_verification_spans_turns_under_a_smaller_budget_and_hands_off_at_its_end() {
    let budget = 32_768;
    let tick = TickConfig {
        validate_bytes: budget as usize,
        ..TICK
    };
    let object = payload(EXTENT_PAYLOAD as usize, 0x5e2d);
    let (bytes, turns) = served(&object, tick);
    assert!(bytes == object, "the GET's bytes are the PUT's");

    assert!(turns.iter().all(|turn| turn.commands == (1, 1)));
    let steps = verification(&turns);
    assert!(steps.iter().all(|&step| step <= budget), "{steps:?}");
    assert!(
        steps.len() as u64 >= EXTENT_PAYLOAD.div_ceil(budget),
        "{steps:?}"
    );
    assert!(steps.iter().sum::<u64>() >= EXTENT_PAYLOAD, "{steps:?}");
    let ended = turns.last().map(|turn| turn.verified);
    for turn in turns.iter().filter(|turn| !turn.data.is_empty()) {
        assert_eq!((Some(turn.verified), turn.complete), (ended, 1));
    }
}

/// The served case's control: the fixture's composition, on the served case's device and under its gate, ends the
/// start-up with the shape's refusal ahead of the volume's attach, and the fixture's gate starts it over a device
/// of its own depth and buffer.
#[test]
fn the_fixture_s_composition_ends_the_served_case_s_start_up_with_the_shape_s_refusal() {
    let refusal = ShapeRefusal::Departs {
        member: ShapeMember::ReadOps,
        held: 4,
        shape: 8,
    };
    let fixture = (&storage(1), &arena(BUFFER, BUFFER), DEPTH);
    let granting = (u32::from(EBS.table_depth), EBS.buffer_bytes);
    refused_before_the_attach(fixture, granting, refusal, &HostGate::qualified());
}
