//! An owner states each GET it refused `RequestPressure` under one of six causes, and beside them each GET that left its wait for a place with no place and no answer, and each GET whose time ran out in its read. Every scene drives its counts through received frames and reads zero under each of the others.

use super::datagram::PeerId;
use super::fetch::Outcome;
use super::frame::{Header, Kind, Status};
use super::owner::OwnerConfig;
use super::owner_entry_tests::entry;
use super::owner_tenure_tests::{observe, token};
use super::owner_tests::{FOUR_SLOTS, OWNER, PRINCIPALS};
use super::pace::Shaper;
use super::parked::FollowConfig;
use super::parked_tests::{self, NAME, open_upload};
use super::put_tests::{Scene, request, scene, scene_with};
use super::requests::{GENERATION_LIMIT, RequestId};
use super::serve::{GetOutcome, Manifest, ReadEnd};
use super::serve_tests::{self, Core, payload, session};
use super::session::Caps;
use super::window_tests::cancel_frame;
use crate::failover::report::{GetRefusals, Observed};
use crate::host::serve::refusal_line;

const HELD: u8 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Causes {
    busy: u32,
    peer: u32,
    table: u32,
    reads: u32,
    deadline: u32,
    followers: u32,
}

const THREE_PLACES: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 3,
        ..OWNER.caps
    },
    request_slots: 6,
    peer_requests: 3,
    ..OWNER
};

const TWO_GET_PLACES: OwnerConfig = OwnerConfig {
    peer_put_reserve: 1,
    ..THREE_PLACES
};

/// What an owner states of the GETs it did not serve: its line, its entry of the host report, and its count of refusals with the status `RequestPressure`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stated {
    line: Option<String>,
    entry: GetRefusals,
    by_status: u64,
}

fn states(scene: &mut Scene<'_, '_>) -> Stated {
    let exhid = token(scene).exhid;
    observe(scene, None, None, exhid);
    let entry = entry(scene, scene.turn * 100, &Observed::UNAVAILABLE);
    let report = scene.owner.serve_report();
    Stated {
        line: refusal_line(&scene.owner),
        entry: entry.get_refusals,
        by_status: report.refused_of(Status::RequestPressure),
    }
}

/// What the owner has to state where it answered the refusals of `causes`, `unserved` GETs left their wait for a place with no place and no answer, and the time of `late` GETs ran out in their read.
fn stating(scene: &Scene<'_, '_>, causes: Causes, unserved: u32, late: u32) -> Stated {
    let (generation, epoch) = scene.owner.authority_report().tenure;
    let Causes {
        busy,
        peer,
        table,
        reads,
        deadline,
        followers,
    } = causes;
    let line = format!(
        "get-refusals g {} a {} busy {busy} peer {peer} table {table} reads {reads} deadline {deadline} \
         followers {followers} volume {} unserved {unserved} late {late}",
        generation.get(),
        epoch.get(),
        scene.owner.tenure().active().as_str()
    );
    let counted = (causes, unserved, late) != (Causes::default(), 0, 0);
    let entry = GetRefusals {
        busy: Some(busy),
        peer: Some(peer),
        table: Some(table),
        reads: Some(reads),
        deadline: Some(deadline),
        followers: Some(followers),
    };
    Stated {
        line: counted.then_some(line),
        entry,
        // `deadline` and `followers` end a GET that the owner admitted, so their ERRORs are no refusals of `ServeCore::get`.
        by_status: u64::from(busy + peer + table + reads),
    }
}

#[track_caller]
fn stated(scene: &mut Scene<'_, '_>, causes: Causes) {
    stated_beside(scene, causes, 0);
}

#[track_caller]
fn stated_beside(scene: &mut Scene<'_, '_>, causes: Causes, unserved: u32) {
    let stating = stating(scene, causes, unserved, 0);
    assert_eq!(states(scene), stating);
}

fn answers(scene: &mut Scene<'_, '_>, peer: usize, get: &Header) -> Vec<Status> {
    scene.inject(peer, get);
    scene.polls(2);
    (scene.sent(peer).iter())
        .filter(|header| header.kind == Kind::Error && header.request == get.request)
        .filter_map(|header| Status::from_wire(header.status))
        .collect()
}

#[track_caller]
fn admitted(scene: &mut Scene<'_, '_>, peer: usize, slots: &[u16], name: u8) {
    for &slot in slots {
        let get = scene.get(peer, request(slot, 1), name);
        assert_eq!(answers(scene, peer, &get), []);
    }
}

#[track_caller]
fn refused(scene: &mut Scene<'_, '_>, peer: usize, get: &Header) {
    assert_eq!(answers(scene, peer, get), [Status::RequestPressure]);
}

#[track_caller]
fn refused_at_its_repeat(scene: &mut Scene<'_, '_>, peer: usize, get: &Header) {
    assert_eq!(answers(scene, peer, get), []);
    stated(scene, Causes::default());
    let again = scene.get(peer, get.request, HELD);
    refused(scene, peer, &again);
}

/// The frame of peer 1's GET `request` with 2 ms left.
fn short(scene: &mut Scene<'_, '_>, request: u64) -> Header {
    Header {
        remaining_ms: 2,
        ..scene.get(1, request, HELD)
    }
}

/// Two GETs hold peer 1's places, and its GET `request` waits behind them with 2 ms left.
fn waiting(scene: &mut Scene<'_, '_>, request: u64) -> Header {
    admitted(scene, 1, &[0, 1], HELD);
    let get = short(scene, request);
    scene.inject(1, &get);
    scene.polls(2);
    let waited = scene.owner.serve_report().waited;
    assert_eq!(waited, 1, "premise: the third GET waits");
    get
}

#[test]
fn a_get_on_a_wire_slot_a_put_holds_counts_as_busy() {
    scene(&PRINCIPALS, |mut scene| {
        stated(&mut scene, Causes::default());
        scene.begin(0, request(0, 3), 7);
        let get = scene.get(0, request(0, 4), HELD);
        refused(&mut scene, 0, &get);
        let causes = Causes {
            busy: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

#[test]
fn a_get_past_its_client_s_get_places_counts_as_peer() {
    scene_with(TWO_GET_PLACES, &PRINCIPALS, |mut scene| {
        admitted(&mut scene, 1, &[0, 1], HELD);
        let third = scene.get(1, request(2, 1), HELD);
        refused_at_its_repeat(&mut scene, 1, &third);
        let causes = Causes {
            peer: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

/// Each row's third GET leaves its wait with no place: by a CANCEL `TimedOut`, by the CANCEL of a caller that gave up, and by the deadline that the owner holds for it, where no CANCEL arrives. The scene then ends the two reads and runs on, so a reply to that GET at any later turn shows.
#[test]
fn a_get_that_left_its_wait_unserved_counts_under_no_cause_and_draws_no_reply() {
    let rows = [
        (Some(Status::TimedOut), 1),
        (Some(Status::Cancelled), 0),
        (None, 1),
    ];
    let ends = rows.map(|(cancel, unserved)| {
        let mut end = None;
        scene_with(TWO_GET_PLACES, &PRINCIPALS, |mut scene| {
            let third = waiting(&mut scene, request(2, 1));
            stated(&mut scene, Causes::default());
            if let Some(status) = cancel {
                let cancel = Header {
                    status: status as u16,
                    ..cancel_frame(&mut scene, 1, third.request)
                };
                scene.inject(1, &cancel);
                scene.polls(2);
            }
            scene.polls(20);
            let ended = states(&mut scene);
            scene.turns(40);
            let later = states(&mut scene);
            let replies: Vec<_> = (scene.sent(1).iter())
                .filter(|header| header.request == third.request)
                .map(|header| (header.kind, header.status))
                .collect();
            let report = scene.owner.serve_report();
            let stating = stating(&scene, Causes::default(), unserved, 0);
            end = Some((
                (ended, later, replies, report.woken),
                (stating.clone(), stating, Vec::new(), 0),
            ));
        });
        end.expect("the scene ran")
    });
    let (read, stating): (Vec<_>, Vec<_>) = ends.into_iter().unzip();
    assert_eq!(read, stating);
}

/// A client's BEGIN arrives behind the later GET that the client sent on the same wire slot, and takes the slot while that GET waits. The GET's repeat is refused as `busy`, and the deadline of the wait counts nothing more.
#[test]
fn a_get_refused_on_a_slot_that_an_older_put_took_from_its_wait_counts_as_busy_alone() {
    scene_with(TWO_GET_PLACES, &PRINCIPALS, |mut scene| {
        let third = waiting(&mut scene, request(2, 3));
        let begin = scene.frame(1, Kind::PutBegin, request(2, 2), 7, |_| {});
        scene.inject(1, &begin);
        scene.polls(2);
        let begun = scene.owner.put_report().begun;
        assert_eq!(begun, 1, "premise: the older PUT holds the slot");
        stated(&mut scene, Causes::default());
        let again = short(&mut scene, third.request);
        refused(&mut scene, 1, &again);
        let causes = Causes {
            busy: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
        scene.polls(20);
        stated(&mut scene, causes);
        scene.turns(40);
        stated(&mut scene, causes);
    });
}

/// A repeat refused ahead of the deadline that the owner holds takes the wait with it. One that the network delayed past that deadline finds the GET counted, so the refusal counts beside it and the count stays.
#[test]
fn a_get_refused_at_its_repeat_counts_as_unserved_only_where_its_deadline_had_passed() {
    for (polls, unserved) in [(1, 0), (20, 1)] {
        scene_with(TWO_GET_PLACES, &PRINCIPALS, |mut scene| {
            let third = waiting(&mut scene, request(2, 1));
            scene.polls(polls);
            stated_beside(&mut scene, Causes::default(), unserved);
            let again = short(&mut scene, third.request);
            refused(&mut scene, 1, &again);
            let causes = Causes {
                peer: 1,
                ..Causes::default()
            };
            stated_beside(&mut scene, causes, unserved);
            scene.polls(40);
            stated_beside(&mut scene, causes, unserved);
        });
    }
}

#[test]
fn a_get_that_finds_the_request_table_full_counts_as_table() {
    scene(&PRINCIPALS, |mut scene| {
        scene.owner.start_request_slot_at(0, GENERATION_LIMIT);
        assert_eq!(scene.read(0, HELD, 0).0, Some(Outcome::Complete));
        assert_eq!(
            scene.owner.census().retired,
            1,
            "premise: three of the four slots are left"
        );
        scene.refresh(0);
        admitted(&mut scene, 1, &[0, 1], HELD);
        let third = scene.get(0, request(0, 3), HELD);
        assert_eq!(answers(&mut scene, 0, &third), []);
        let past = scene.get(0, request(1, 3), HELD);
        refused_at_its_repeat(&mut scene, 0, &past);
        let causes = Causes {
            table: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

#[test]
fn a_get_past_the_gets_that_reads_back_counts_as_reads() {
    scene_with(THREE_PLACES, &PRINCIPALS, |mut scene| {
        admitted(&mut scene, 0, &[0, 1, 2], HELD);
        admitted(&mut scene, 1, &[0], HELD);
        let fifth = scene.get(1, request(1, 1), HELD);
        refused_at_its_repeat(&mut scene, 1, &fifth);
        let causes = Causes {
            reads: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

#[test]
fn a_get_whose_bytes_cannot_leave_in_time_counts_as_deadline() {
    scene(&PRINCIPALS, |mut scene| {
        for exceeded in [0, 1] {
            scene.owner.transport_mut().exceeded = Some(exceeded);
            scene.polls(Shaper::CONTROL_US / 100 + 1);
        }
        scene.owner.transport_mut().exceeded = None;
        let rate = scene.owner.serve_report().shaped_bytes_per_s;
        assert_eq!(rate, Shaper::FLOOR, "premise: the sender is held to a rate");
        let get = Header {
            remaining_ms: 1,
            ..scene.get(0, request(0, 3), HELD)
        };
        refused(&mut scene, 0, &get);
        let causes = Causes {
            deadline: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

#[test]
fn a_get_past_a_fill_s_followers_counts_as_followers() {
    let config = OwnerConfig {
        follow: FollowConfig {
            followers: 8,
            fill_followers: 2,
            peer_followers: 4,
            wake: 4,
        },
        ..FOUR_SLOTS
    };
    parked_tests::scene_with(config, &PRINCIPALS, |mut scene| {
        let _upload = open_upload(&mut scene);
        admitted(&mut scene, 1, &[1, 2], NAME);
        assert_eq!(scene.owner.parked_count(), 2, "premise: two GETs wait");
        stated(&mut scene, Causes::default());
        let third = scene.get(1, request(3, 1), NAME);
        refused(&mut scene, 1, &third);
        let causes = Causes {
            followers: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

/// The entry's counts of reads that served their bytes and of answers `Missing`.
fn served_and_missed(scene: &mut Scene<'_, '_>) -> (u64, u64) {
    let exhid = token(scene).exhid;
    observe(scene, None, None, exhid);
    let entry = entry(scene, scene.turn * 100, &Observed::UNAVAILABLE);
    (entry.served.unwrap(), entry.missed.unwrap())
}

/// A GET with 1 ms left arrives at the serve core at 0 us, and one event ends it: in the last microsecond ahead of its deadline, where a CANCEL `TimedOut` alone counts it as late, and at the deadline, where each of them does. A GET whose read had not started, and one whose read had finished, counts at neither time. What arrives for the ended GET changes nothing.
#[test]
fn a_get_counts_as_late_only_where_its_time_ran_out_ahead_of_its_read_s_end() {
    type Chunk = Box<[u8]>;
    type End = fn(&mut Core<Chunk>, RequestId, u64);
    fn cancel(core: &mut Core<Chunk>, status: Status, now_us: u64) {
        let cancel = Header {
            kind: Kind::Cancel,
            status: status as u16,
            ..serve_tests::get(1, 0, 2)
        };
        core.cancel(session(2), &cancel, now_us);
    }
    let rows: [(&str, End, u64); 6] = [
        (
            "a CANCEL TimedOut",
            |core, _, now_us| cancel(core, Status::TimedOut, now_us),
            1,
        ),
        (
            "a CANCEL Cancelled",
            |core, _, now_us| cancel(core, Status::Cancelled, now_us),
            0,
        ),
        (
            "a later GET",
            |core, _, now_us| {
                let later = RequestId::from_wire(serve_tests::get(1, 1, 2).request);
                let serve = &mut core.serve;
                assert!(serve.supersede(&mut core.requests, PeerId(0), later, now_us));
            },
            0,
        ),
        (
            "the session's end",
            |core, _, now_us| core.retire_peer(PeerId(0), now_us),
            0,
        ),
        (
            "a failed read",
            |core, id, now_us| core.read_done(id, ReadEnd::Failed(Status::DeviceError), now_us),
            0,
        ),
        (
            "a tick at the deadline",
            |core, _, now_us| core.tick(now_us.max(1_000)),
            1,
        ),
    ];
    let short = Header {
        remaining_ms: 1,
        ..serve_tests::get(1, 0, 2)
    };
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 100,
    };
    let mut read = Vec::new();
    let mut wanted = Vec::new();
    for (end, run, ahead) in rows {
        for (stage, now_us, late) in [
            ("no read", 999, 0),
            ("no read", 1_000, 0),
            ("reading", 999, ahead),
            ("reading", 1_000, 1),
            ("read", 999, 0),
            ("read", 1_000, 0),
        ] {
            let mut core = Core::reading_ahead(0);
            let asked = core.get(session(2), &short, 0);
            let GetOutcome::Read { id, .. } = asked else {
                panic!("premise: a place for the GET, not {asked:?}");
            };
            if stage != "no read" {
                core.read_started(id);
            }
            if stage == "read" {
                assert!(core.chunk(id, manifest, 0..100, payload(100).into(), &[], 1));
            }
            run(&mut core, id, now_us);
            let ended = core.report().late;
            cancel(&mut core, Status::TimedOut, 1_001);
            core.tick(2_000);
            read.push((end, stage, now_us, [ended, core.report().late]));
            wanted.push((end, stage, now_us, [late; 2]));
        }
    }
    assert_eq!(read, wanted);
}

/// The device holds its answer to a GET with 1 ms left for a row's turns of 100 us, and a CANCEL can arrive in a turn that the row names. The line first stands in the turn in which the GET's time ran out, and it reads the same at every later turn: behind a CANCEL `TimedOut` that arrives ahead of the owner's deadline, behind one that arrives past it, and behind the device's answer. The last row's answer comes in time, and its client acknowledges none of it, so that GET's deadline passes behind a whole read.
#[test]
fn a_get_whose_time_ran_out_in_its_read_counts_as_late_once() {
    let rows = [
        (20, None, 1, 0),
        (20, Some((4, Status::TimedOut)), 1, 0),
        (20, Some((14, Status::TimedOut)), 1, 0),
        (20, Some((4, Status::Cancelled)), 0, 0),
        (4, None, 0, 1),
    ];
    let ends = rows.map(|(held, cancel, late, served)| {
        let mut end = None;
        scene(&PRINCIPALS, |mut scene| {
            let (served_before, missed_before) = served_and_missed(&mut scene);
            let get = Header {
                remaining_ms: 1,
                ..scene.get(0, request(0, 3), HELD)
            };
            scene.inject(0, &get);
            let mut lines = vec![refusal_line(&scene.owner)];
            for turn in 0..held + 40 {
                if let Some((_, status)) = cancel.filter(|(at, _)| *at == turn) {
                    let cancel = Header {
                        status: status as u16,
                        ..cancel_frame(&mut scene, 0, get.request)
                    };
                    scene.inject(0, &cancel);
                }
                if turn < held {
                    scene.polls(1);
                } else {
                    scene.turns(1);
                }
                let line = refusal_line(&scene.owner);
                if lines.last() != Some(&line) {
                    lines.push(line);
                }
            }
            let (served_then, missed_then) = served_and_missed(&mut scene);
            let moved = (served_then - served_before, missed_then - missed_before);
            let stating = stating(&scene, Causes::default(), 0, late);
            let mut wanted = vec![None];
            wanted.extend(stating.line.clone().map(Some));
            end = Some((
                (lines, states(&mut scene), moved),
                (wanted, stating, (served, 0)),
            ));
        });
        end.expect("the scene ran")
    });
    let (read, stating): (Vec<_>, Vec<_>) = ends.into_iter().unzip();
    assert_eq!(read, stating);
}
