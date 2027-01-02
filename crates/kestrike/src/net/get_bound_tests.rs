//! The GET bound: an owner whose request table holds more slots than its reads back admits a GET only while the live GET records stand below the read-backed count, and refuses the next one `RequestPressure` while slots stand free for PUTs.

use super::datagram::PeerId;
use super::frame::{Header, Kind, Status};
use super::owner::{MAINTAIN_REST_US, OwnerConfig};
use super::owner_tests::{MEASURED_OWNER, OWNER, PRINCIPALS};
use super::put_tests::{Scene, request, scene_over, scene_with};
use super::requests::PeerCensus;
use super::serve::{PressureRefusals, STATUSES};
use super::session::Caps;

/// Six request slots over the fixture's four read operation records: the PUT cap of two leaves four slots, the read-backed count, and two slots that only a PUT's record holds while four GETs are live. Each peer's share of three keeps both reserves of one. The session slot cap is that share, as a start that held the cap to the share would ask, so a peer's wire slots are 0 to 2.
const WIDER: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 3,
        ..OWNER.caps
    },
    request_slots: 6,
    peer_requests: 3,
    ..OWNER
};

/// What the scene of [`past_the_bound`] read at the owner.
#[derive(Debug)]
struct Seen {
    /// The reads the volume accepted while the four admitted GETs were live, with no device tick behind any of them: the first commands it submitted and the reads that wait for a command of the fixture's three, each on a read operation record of its own.
    accepted: u64,
    /// The statuses of the ERROR frames the owner sent for the fifth GET.
    fifth: Vec<Status>,
    /// After the GET on the PUT-bound slot, `pressure` pairs the cumulative refusal counts by cause with the total `RequestPressure` count.
    pressure: (PressureRefusals, u64),
    /// `live` records the live record and PUT counts after the fifth GET and before PUT BEGIN.
    live: (u32, u32),
    /// Whether a PUT BEGIN behind the two refusals, offered with no device tick behind the first GET, was answered with its authority, under its own request, key and epoch, and with no other frame.
    put_admitted: bool,
    /// Behind that BEGIN's two polls: the live GET records, the live PUTs, and the read commands the volume had seen return since the first GET.
    beside: (u32, u32, u64),
    /// The requests whose fragment 0 the owner sent each peer once the device ran.
    started: [Vec<u64>; 2],
    /// GETs refused `ReadOpsPressure` and GETs ended with it.
    read_ops_pressure: u64,
}

/// The statuses of the ERROR frames among `sent` that answer `offered`, by its request and its key.
fn errors(sent: &[Header], offered: &Header) -> Vec<Status> {
    (sent.iter())
        .filter(|header| header.kind == Kind::Error)
        .filter(|header| (header.request, header.key) == (offered.request, offered.key))
        .filter_map(|header| Status::from_wire(header.status))
        .collect()
}

fn refused_at_its_repeat(scene: &mut Scene<'_, '_>, peer: usize, wire: u64) -> Vec<Status> {
    let waited = scene.owner.serve_report().waited;
    let get = scene.get(peer, wire, 1);
    scene.inject(peer, &get);
    scene.polls(2);
    if scene.owner.serve_report().waited == waited + 1 {
        let repeat = scene.get(peer, wire, 1);
        scene.inject(peer, &repeat);
        scene.polls(2);
    }
    errors(&scene.sent(peer), &get)
}

fn starts(sent: &[Header]) -> Vec<u64> {
    let mut starts: Vec<u64> = (sent.iter())
        .filter(|header| header.kind == Kind::Data && header.index == 0)
        .map(|header| header.request)
        .collect();
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// Brings four GETs of the published key live under [`WIDER`], three from peer 0 and one from peer 1, each behind two polls of the owner. No poll ticks the device, so their reads stay in flight.
fn four_live(scene: &mut Scene<'_, '_>) {
    for (peer, slot) in [(0, 0), (0, 1), (0, 2), (1, 0)] {
        let get = scene.get(peer, request(slot, 1), 1);
        scene.inject(peer, &get);
        scene.polls(2);
    }
}

/// Offers GETs of the published key under [`WIDER`]: three from peer 0 and one from peer 1, which stay live with their reads in flight since no turn ticks the device, then a fifth from peer 1. A PUT BEGIN follows with no device tick behind the first GET, while the volume has seen no read's command return, then a GET from peer 1 under a later generation of the wire slot that PUT binds, and then the device runs. With `lifted` the owner's GET bound is lifted first.
fn past_the_bound(lifted: bool) -> Seen {
    let mut seen = None;
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        if lifted {
            scene.owner.lift_get_bound();
        }
        let accepted = |scene: &Scene<'_, '_>| {
            let volume = scene.owner.volume_report();
            volume.reads_submitted + volume.reads_waited
        };
        let returned = |scene: &Scene<'_, '_>| {
            let volume = scene.owner.volume_report();
            volume.reads_done + volume.reads_failed
        };
        let (reads, ended) = (accepted(&scene), returned(&scene));
        four_live(&mut scene);
        let accepted = accepted(&scene) - reads;
        assert_eq!((scene.live(), scene.owner.live_gets()), (4, 4));

        let fifth = refused_at_its_repeat(&mut scene, 1, request(1, 1));
        let live = (scene.live(), scene.owner.put_occupancy().live);

        let begin = scene.frame(1, Kind::PutBegin, request(2, 1), 7, |_| {});
        scene.inject(1, &begin);
        scene.polls(2);
        // Every frame the owner sent peer 1 since the fifth GET's answer was read: a stray frame beside the authority, or an authority no client of this BEGIN would take, is no admission.
        let put_admitted = matches!(
            scene.sent(1).as_slice(),
            [reply] if reply.kind == Kind::PutAuthority
                && (reply.request, reply.key, reply.epoch) == (begin.request, begin.key, begin.epoch)
        );
        let beside = (
            scene.owner.live_gets(),
            scene.owner.put_occupancy().live,
            returned(&scene) - ended,
        );
        let busy = scene.get(1, request(2, 2), 1);
        scene.inject(1, &busy);
        scene.polls(2);
        let serve = scene.owner.serve_report();
        let pressure = (
            serve.refused_pressure,
            serve.refused_of(Status::RequestPressure),
        );

        scene.turns(8);
        let started = [starts(&scene.sent(0)), starts(&scene.sent(1))];

        let serve = scene.owner.serve_report();
        let read_ops_pressure =
            serve.refused_of(Status::ReadOpsPressure) + serve.errors_of(Status::ReadOpsPressure);
        seen = Some(Seen {
            accepted,
            fifth,
            pressure,
            live,
            put_admitted,
            beside,
            started,
            read_ops_pressure,
        });
    });
    seen.expect("the scene ran")
}

/// The witness of the GET bound over what [`past_the_bound`] read.
fn the_fifth_get_meets_request_pressure_beside_four_backed_gets(seen: &Seen) {
    assert_eq!(
        seen.fifth,
        [Status::RequestPressure],
        "a GET past the read-backed count ends request pressure"
    );
    assert_eq!(
        seen.read_ops_pressure, 0,
        "no GET meets a volume out of read operation records"
    );
    assert_eq!(
        seen.accepted, 4,
        "each live GET's read holds a read operation record"
    );
}

#[test]
fn a_get_past_the_read_backed_count_ends_request_pressure_while_put_slots_stand_free() {
    let seen = past_the_bound(false);
    the_fifth_get_meets_request_pressure_beside_four_backed_gets(&seen);
    // The bound refused the fifth GET alone: the GET on a bound wire slot kept the binding's refusal, which the namespace gives ahead of the bound.
    let causes = PressureRefusals {
        busy: 1,
        peer: 0,
        table: 0,
        reads: 1,
    };
    assert_eq!(
        seen.pressure,
        (causes, 2),
        "each refusal counts once, under its own cause"
    );
    assert_eq!(
        seen.live,
        (4, 0),
        "two of the six slots stand free, and no PUT is live"
    );
    assert!(
        seen.put_admitted,
        "a PUT takes a slot the refused GET could not, with every read operation record held"
    );
    assert_eq!(
        seen.beside,
        (4, 1, 0),
        "the PUT is live beside four GETs whose reads the device has not returned"
    );
    let wire = |slot| request(slot, 1);
    assert_eq!(
        seen.started,
        [vec![wire(0), wire(1), wire(2)], vec![wire(0)]],
        "every admitted GET's read delivered its manifest"
    );
}

/// What one poll at the read-backed count left at the owner.
#[derive(Debug, PartialEq, Eq)]
struct Turn {
    /// The GETs the serve core admitted and its GET refusals by status, over the owner's life.
    gets: (u64, [u64; STATUSES]),
    /// The refusals for request pressure, by cause.
    causes: PressureRefusals,
    census: super::requests::RequestCensus,
    /// When maintenance rests until, behind the poll.
    rest: Option<u64>,
    /// The storage maintenance calls of that one poll: the ones the storage ran and the ones it refused.
    maintenance: (u64, u64),
    put: super::put::PutReport,
}

/// Brings the four GETs of [`past_the_bound`] live under [`WIDER`] with no device tick, polls until the next poll stands in the wanted phase of the maintenance rest, and then polls the owner once, at the same turn time in both runs of a phase. With `due` that poll comes at the rest's end, where a maintenance call is due; without it the poll comes inside a rest. With `offered` the fifth GET, from peer 1, is injected ahead of that poll, and nothing else is.
fn turn_at_the_bound(due: bool, offered: bool) -> Turn {
    let mut turn = None;
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        four_live(&mut scene);
        let resting = |scene: &Scene<'_, '_>| {
            let rest = scene.owner.maintain_rest_until_us();
            rest.is_some_and(|until| scene.turn * 100 < until)
        };
        // A rest lasts ten polls of 100 microseconds, so a bounded run of polls, none of which ticks the device, reaches either phase.
        for _ in 0..=MAINTAIN_REST_US / 100 {
            if resting(&scene) != due {
                break;
            }
            scene.polls(1);
        }
        let rest = scene.owner.maintain_rest_until_us();
        if due {
            assert_eq!(rest, Some(scene.turn * 100), "the poll at the rest's end");
        } else {
            assert!(resting(&scene), "the poll inside a rest: {rest:?}");
        }
        assert_eq!((scene.live(), scene.owner.live_gets()), (4, 4));
        let before = scene.owner.report();
        if offered {
            for _ in 0..2 {
                let fifth = scene.get(1, request(1, 1), 1);
                scene.inject(1, &fifth);
            }
        }
        scene.polls(1);
        let (serve, report) = (scene.owner.serve_report(), scene.owner.report());
        turn = Some(Turn {
            gets: (serve.requests, serve.refused_by_status),
            causes: serve.refused_pressure,
            census: scene.owner.census(),
            rest: scene.owner.maintain_rest_until_us(),
            maintenance: (
                report.maintained - before.maintained,
                report.maintenance_refused - before.maintenance_refused,
            ),
            put: scene.owner.put_report(),
        });
    });
    turn.expect("the scene ran")
}

/// A GET refused at the read-backed count counts once, under `RequestPressure` and under the cause `reads`, and leaves every other reading of [`Turn`] as the same poll without it. The refusal also settles the GET's wire identity and queues its ERROR, which this case does not read. The poll that takes the fifth GET is compared with the same poll without it, ahead of any GET on a bound wire slot, once inside a maintenance rest and once at the rest's end, where a maintenance call is due. The refusals by status differ in the one entry of request pressure, which reads 1 against 0, the causes in `reads` alone, and the admitted GETs, the census, the poll's maintenance calls, the rest behind it and the PUT report are equal. A refusal counted under `busy` in the place of `reads` reads the same totals once a GET on a bound wire slot follows, and reads `busy` here; a refusal that also raised another status's counter reads a second entry here; a refusal that held back a due maintenance call reads no call at the rest's end, and one that ended a rest reads a call inside it.
#[test]
fn a_get_refused_at_the_read_backed_count_moves_request_pressure_and_its_reads_cause_alone() {
    for due in [false, true] {
        let (quiet, refused) = (turn_at_the_bound(due, false), turn_at_the_bound(due, true));
        assert_eq!(
            (quiet.gets, quiet.causes),
            ((4, [0; STATUSES]), PressureRefusals::default()),
            "the turn without the fifth GET refuses nothing"
        );
        assert_eq!(
            quiet.maintenance,
            (u64::from(due), 0),
            "the poll calls maintenance at the rest's end and not inside the rest"
        );
        let mut by_status = [0; STATUSES];
        by_status[Status::RequestPressure as usize - 1] = 1;
        assert_eq!(
            refused.gets,
            (4, by_status),
            "the fifth GET is no admitted GET and moves the one status counter"
        );
        let reads = PressureRefusals {
            busy: 0,
            peer: 0,
            table: 0,
            reads: 1,
        };
        assert_eq!(
            refused.causes, reads,
            "the refusal counts under reads alone"
        );
        let expected = Turn {
            gets: (4, by_status),
            causes: reads,
            ..quiet
        };
        assert_eq!(
            refused, expected,
            "the refusal leaves the census, the poll's maintenance calls, the rest and the PUT report as the poll without it"
        );
    }
}

/// The control of the GET bound: with the bound lifted the namespace admits the fifth GET into a free slot, its read finds every read operation record taken, and it ends `ReadOpsPressure`, which the witness refuses at its first assertion.
#[test]
#[should_panic(expected = "a GET past the read-backed count ends request pressure")]
fn negative_control_a_lifted_get_bound_admits_a_fifth_get_that_ends_read_ops_pressure() {
    let seen = past_the_bound(true);
    assert_eq!(
        seen.fifth,
        [Status::ReadOpsPressure],
        "the plant took: the fifth GET met the volume's refusal"
    );
    the_fifth_get_meets_request_pressure_beside_four_backed_gets(&seen);
}

/// A cancelled GET's record counts toward the bound until its release. With four reads in flight on a device no turn ticks, a CANCEL ends one GET; its record stands while the device holds its command, so the next GET ends request pressure. Once the device ran, the record is released: the refused GET offered again under its own generation replays its refusal, since the refusal settled its identity, and a GET under the next generation is admitted. A count lowered where a GET ends would admit that next GET over the cancelled read's operation record, and a refusal at the bound that left its identity unsettled would admit the resent GET.
#[test]
fn a_cancelled_get_counts_toward_the_bound_until_its_record_is_released() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        four_live(&mut scene);
        let cancel = Header {
            kind: Kind::Cancel,
            status: Status::Cancelled as u16,
            metadata_len: 0,
            body_len: 0,
            grant: 0,
            remaining_ms: 0,
            ..scene.get(0, request(1, 1), 1)
        };
        scene.inject(0, &cancel);
        scene.polls(2);
        assert_eq!(
            (scene.live(), scene.owner.live_gets()),
            (4, 4),
            "the cancelled GET's record stands while the device holds its read"
        );
        let next = refused_at_its_repeat(&mut scene, 1, request(2, 1));
        assert_eq!(next, [Status::RequestPressure]);
        let serve = scene.owner.serve_report();
        assert_eq!(serve.refused_pressure.reads, 1);
        assert_eq!(serve.refused_of(Status::ReadOpsPressure), 0);
        assert_eq!(serve.errors_of(Status::ReadOpsPressure), 0);

        scene.turns(8);
        assert_eq!(
            (scene.live(), scene.owner.live_gets()),
            (3, 3),
            "the record is released once its read drained"
        );
        let resent = scene.get(1, request(2, 1), 1);
        scene.inject(1, &resent);
        scene.polls(2);
        assert_eq!(
            errors(&scene.sent(1), &resent),
            [Status::RequestPressure],
            "the refused identity replays its refusal with a record's room under the bound"
        );
        assert_eq!(
            (scene.live(), scene.owner.live_gets()),
            (3, 3),
            "the replay admits no record"
        );
        assert_eq!(
            scene.owner.serve_report().refused_pressure.reads,
            1,
            "the replay counts no second refusal at the bound"
        );
        let again = scene.get(1, request(2, 2), 1);
        scene.inject(1, &again);
        scene.polls(2);
        assert_eq!(
            (scene.live(), scene.owner.live_gets()),
            (4, 4),
            "a GET is admitted again behind the released record"
        );
    });
}

/// A GET whose read is drained counts toward the bound until its release. Four GETs of one chunk each are admitted and the device runs while no client acknowledges: the four reads complete and are drained, so no read operation record is held, and the four GET records stay live. A fresh GET on a free wire slot of peer 1, inside its peer's share with two slots free, then ends request pressure under the cause `reads`, and the volume accepts no read for it. A bound that counted the read operation records held, in the place of the live GETs, would admit it.
#[test]
fn a_get_whose_read_is_drained_counts_toward_the_bound_while_it_waits_for_its_acknowledgement() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        let reads = |scene: &Scene<'_, '_>| {
            let volume = scene.owner.volume_report();
            (volume.reads_submitted, volume.reads_waited, volume.complete)
        };
        let before = reads(&scene);
        four_live(&mut scene);
        scene.turns(8);
        let after = reads(&scene);
        assert_eq!(
            (after.0 - before.0, after.2 - before.2),
            (4, 4),
            "each of the four reads took one command and completed"
        );
        assert_eq!(
            (
                scene.owner.read_live(),
                scene.owner.live_gets(),
                scene.live()
            ),
            (0, 4, 4),
            "no read operation record is held beside four live GETs, which no client acknowledged"
        );
        let fifth = refused_at_its_repeat(&mut scene, 1, request(1, 1));
        assert_eq!(fifth, [Status::RequestPressure]);
        let causes = PressureRefusals {
            busy: 0,
            peer: 0,
            table: 0,
            reads: 1,
        };
        assert_eq!(scene.owner.serve_report().refused_pressure, causes);
        assert_eq!(
            (scene.owner.live_gets(), scene.live(), reads(&scene)),
            (4, 4, after),
            "the refusal admits no record and starts no read"
        );
    });
}

/// The bound reads the response buffers where they back fewer GETs than the read operation records. A volume that reads six commands ahead takes eight buffers a read, so the scene's sixteen back two GETs over its four read operation records. With one GET of each peer live, a third, inside its peer's share with two slots free, ends request pressure. A bound of the read operation records alone would admit it.
#[test]
fn the_bound_counts_the_response_buffers_where_they_back_fewer_gets_than_the_read_operations() {
    let storage = crate::storage::owner_fixture::storage_reading_ahead_by(8, 6);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        for peer in [0, 1] {
            let get = scene.get(peer, request(0, 1), 1);
            scene.inject(peer, &get);
            scene.polls(2);
        }
        assert_eq!((scene.live(), scene.owner.live_gets()), (2, 2));
        let third = refused_at_its_repeat(&mut scene, 0, request(1, 1));
        assert_eq!(third, [Status::RequestPressure]);
        let causes = PressureRefusals {
            busy: 0,
            peer: 0,
            table: 0,
            reads: 1,
        };
        assert_eq!(scene.owner.serve_report().refused_pressure, causes);
        assert_eq!(scene.live(), 2, "two of the four slots stand free");
    });
}

/// Under the standard owner, whose every request slot a read backs, the bound changes no answer. With the table full of GETs the count stands at the bound, and a GET past its peer's share keeps the share's refusal. An `admissible` that left the table's room unasked would count it under `reads`.
///
/// Peer 0's two GETs fill its share. After a CANCEL of one of those GETs, the draining GET still counts against the peer's share and the table limit while the device holds its read.
#[test]
fn a_table_whose_every_slot_a_read_backs_refuses_at_the_bound_as_it_does_without_it() {
    scene_with(OWNER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        for (peer, slot) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let get = scene.get(peer, request(slot, 1), 1);
            scene.inject(peer, &get);
            scene.polls(2);
        }
        assert_eq!((scene.live(), scene.owner.live_gets()), (4, 4));
        let cancel = super::window_tests::cancel_frame(&mut scene, 0, request(1, 1));
        scene.inject(0, &cancel);
        scene.polls(2);
        assert_eq!(
            (scene.live(), scene.owner.live_gets()),
            (4, 4),
            "the cancelled GET's record stands while the device holds its read"
        );
        let past = refused_at_its_repeat(&mut scene, 0, request(1, 2));
        assert_eq!(past, [Status::RequestPressure]);
        assert_eq!(scene.owner.serve_report().waited, 1);
        let causes = PressureRefusals {
            busy: 0,
            peer: 1,
            table: 0,
            reads: 0,
        };
        assert_eq!(scene.owner.serve_report().refused_pressure, causes);
    });
}

/// Under the standard owner's table in a session of four wire slots ([`MEASURED_OWNER`]), the four GETs that fill the table are all active: two of each peer, each with its read at the device, and no record drains. A GET of peer 0 on a third wire slot, which no request binds, keeps the share's refusal and counts under `peer`, not under `table` or `reads`.
#[test]
fn a_get_past_a_share_of_active_gets_on_a_free_wire_slot_keeps_the_share_s_refusal() {
    scene_with(MEASURED_OWNER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        for (peer, slot) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let get = scene.get(peer, request(slot, 1), 1);
            scene.inject(peer, &get);
            scene.polls(2);
        }
        assert_eq!((scene.live(), scene.owner.live_gets()), (4, 4));
        let active = PeerCensus {
            active: 2,
            draining: 0,
        };
        assert_eq!(scene.owner.peer_census(PeerId(0)), active);
        let past = refused_at_its_repeat(&mut scene, 0, request(2, 1));
        assert_eq!(past, [Status::RequestPressure]);
        assert_eq!(
            scene.owner.peer_census(PeerId(0)),
            active,
            "the refusal stands beside two active records and none that drains"
        );
        let causes = PressureRefusals {
            busy: 0,
            peer: 1,
            table: 0,
            reads: 0,
        };
        assert_eq!(scene.owner.serve_report().refused_pressure, causes);
    });
}

/// At the bound a refusal of the namespace's that is no pressure answers as it does below it. A GET under the last generation of a free wire slot ends `CounterExhausted` with no GET live and again with four live, each counted under that status and under no pressure cause. An admission that took every refusal the namespace gives at the bound for its own would end the second `RequestPressure` under `reads`.
#[test]
fn a_get_under_the_last_generation_ends_counter_exhausted_at_the_bound_as_below_it() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        let last = super::requests::GENERATION_LIMIT;
        let below = scene.get(1, request(1, last), 1);
        scene.inject(1, &below);
        scene.polls(2);
        assert_eq!(
            errors(&scene.sent(1), &below),
            [Status::CounterExhausted],
            "below the bound"
        );
        four_live(&mut scene);
        assert_eq!((scene.live(), scene.owner.live_gets()), (4, 4));
        let at = scene.get(1, request(2, last), 1);
        scene.inject(1, &at);
        scene.polls(2);
        assert_eq!(
            errors(&scene.sent(1), &at),
            [Status::CounterExhausted],
            "at the bound"
        );
        let serve = scene.owner.serve_report();
        assert_eq!(serve.refused_pressure, PressureRefusals::default());
        assert_eq!(
            (
                serve.refused_of(Status::CounterExhausted),
                serve.refused_of(Status::RequestPressure)
            ),
            (2, 0)
        );
    });
}

fn fragments(sent: &[Header], request: u64) -> Vec<u32> {
    (sent.iter())
        .filter(|header| header.kind == Kind::Data && header.request == request)
        .map(|header| header.index)
        .collect()
}

#[test]
fn a_final_ack_and_the_next_get_of_one_receive_batch_are_both_served_at_a_full_share() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        for slot in 0..3 {
            let get = scene.get(0, request(slot, 1), 1);
            scene.inject(0, &get);
            scene.polls(2);
        }
        scene.turns(8);
        let sent = scene.sent(0);
        let named = (sent.iter())
            .find(|header| header.kind == Kind::Data && header.request == request(0, 1))
            .copied()
            .expect("the first request's fragment");
        let every: Vec<u32> = (0..named.count).collect();
        assert_eq!(fragments(&sent, request(0, 1)), every);
        assert_eq!(scene.owner.live_gets(), 3, "peer 0 holds its three places");

        let ack = Header {
            kind: Kind::Ack,
            allocation: named.allocation,
            total: named.total,
            metadata_len: named.metadata_len,
            body_len: named.body_len,
            index: named.count,
            count: named.count,
            remaining_ms: 0,
            ..scene.get(0, request(0, 1), 1)
        };
        let next = scene.get(0, request(0, 2), 1);
        scene.inject(0, &ack);
        scene.inject(0, &next);
        scene.polls(1);
        let serve = scene.owner.serve_report();
        assert_eq!(serve.completed, 1, "the ACK ended the first request");
        assert_eq!(
            (
                serve.refused_of(Status::RequestPressure),
                serve.refused_draining
            ),
            (0, 0),
            "the GET of the same batch met a released place"
        );
        assert_eq!(scene.owner.live_gets(), 3);
        scene.turns(8);
        let sent = scene.sent(0);
        assert_eq!(errors(&sent, &next), []);
        assert_eq!(fragments(&sent, request(0, 2)), every);
    });
}
