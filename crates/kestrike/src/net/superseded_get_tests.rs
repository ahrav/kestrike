//! Even at a full share, the owner admits a later-generation GET or PUT BEGIN after superseding the GET awaiting a final ACK on the same wire slot. An active PUT retains its slot and refuses both.

use super::datagram::PeerId;
use super::frame::{Header, Kind, Status};
use super::owner_tests::PRINCIPALS;
use super::put_tests::{Scene, request, scene};

fn fragments(sent: &[Header], request: u64) -> Vec<u32> {
    (sent.iter())
        .filter(|header| header.kind == Kind::Data && header.request == request)
        .map(|header| header.index)
        .collect()
}

fn errors(sent: &[Header], request: u64) -> Vec<Status> {
    (sent.iter())
        .filter(|header| header.kind == Kind::Error && header.request == request)
        .filter_map(|header| Status::from_wire(header.status))
        .collect()
}

/// Each generation-1 GET retains its slot on peer 0 after sending its only fragment because the test withholds the final ACK.
fn unacknowledged(scene: &mut Scene<'_, '_>, slots: &[u16]) {
    for &slot in slots {
        let get = scene.get(0, request(slot, 1), 1);
        scene.inject(0, &get);
        scene.polls(2);
    }
    scene.turns(8);
    let sent = scene.sent(0);
    for &slot in slots {
        assert_eq!(fragments(&sent, request(slot, 1)), [0]);
    }
    let serve = scene.owner.serve_report();
    assert_eq!(
        (scene.owner.live_gets() as usize, serve.completed),
        (slots.len(), 0),
        "premise: each hit sent its fragment and holds its place with no final ACK"
    );
}

fn slot(scene: &Scene<'_, '_>, slot: u16) -> (Option<u64>, bool, Option<u64>) {
    let row = (scene.owner.request_slot(PeerId(0), slot)).expect("a wire slot of the session");
    (row.watermark, row.active.is_some(), row.refused)
}

#[test]
fn a_get_and_then_a_put_on_the_slot_of_a_lost_final_ack_are_admitted_at_a_full_share() {
    scene(&PRINCIPALS, |mut scene| {
        unacknowledged(&mut scene, &[0, 1]);

        let next = scene.get(0, request(0, 2), 1);
        scene.inject(0, &next);
        scene.turns(8);
        let sent = scene.sent(0);
        let serve = scene.owner.serve_report();
        assert_eq!(errors(&sent, next.request), []);
        assert_eq!(fragments(&sent, next.request), [0]);
        assert_eq!(
            (
                serve.superseded,
                serve.completed,
                serve.refused_of(Status::RequestPressure),
                scene.owner.live_gets()
            ),
            (1, 0, 0, 2),
            "the GET ended the hit its client left, which is no completed hit, and took its place"
        );

        let late = scene.get(0, request(0, 1), 1);
        scene.inject(0, &late);
        scene.polls(2);
        let sent = scene.sent(0);
        assert_eq!(
            (
                sent.iter()
                    .filter(|header| header.request == late.request)
                    .count(),
                scene.owner.serve_report().superseded,
                scene.owner.live_gets(),
                slot(&scene, 0)
            ),
            (0, 1, 2, (Some(2), true, None)),
            "a late GET of the older generation is dropped and leaves the slot's GET bound"
        );

        let begin = scene.frame(0, Kind::PutBegin, request(0, 3), 7, |_| {});
        scene.inject(0, &begin);
        scene.polls(2);
        let answers: Vec<Kind> = (scene.sent(0).iter())
            .filter(|header| header.request == begin.request)
            .map(|header| header.kind)
            .collect();
        assert_eq!(
            answers,
            [Kind::PutAuthority],
            "the BEGIN is answered with its authority alone"
        );
        assert_eq!(
            (
                scene.owner.serve_report().superseded,
                scene.owner.put_occupancy().live,
                slot(&scene, 0)
            ),
            (2, 1, (Some(3), true, None)),
            "the BEGIN ended the second hit and its PUT binds the slot"
        );
    });
}

#[test]
fn a_get_on_a_put_s_slot_is_refused_busy_and_a_late_get_of_an_older_generation_is_dropped() {
    scene(&PRINCIPALS, |mut scene| {
        scene.begin(0, request(0, 3), 7);
        let before = scene.owner.serve_report();

        let busy = scene.get(0, request(0, 4), 1);
        scene.inject(0, &busy);
        scene.polls(2);
        let sent = scene.sent(0);
        let serve = scene.owner.serve_report();
        assert_eq!(errors(&sent, busy.request), [Status::RequestPressure]);
        assert_eq!(
            (
                serve.refused_pressure.busy - before.refused_pressure.busy,
                serve.superseded,
                scene.owner.put_occupancy().live,
                slot(&scene, 0)
            ),
            (1, 0, 1, (Some(3), true, Some(4))),
            "the PUT keeps its slot and the slot records the refused generation"
        );

        let again = scene.get(0, request(0, 4), 1);
        scene.inject(0, &again);
        scene.polls(2);
        assert_eq!(
            errors(&scene.sent(0), busy.request),
            [Status::RequestPressure]
        );
        let serve = scene.owner.serve_report();
        assert_eq!(
            serve.refused_pressure.busy - before.refused_pressure.busy,
            2,
            "a repeat of the refused GET counts once more while the PUT holds the slot"
        );

        let late = scene.get(0, request(0, 2), 1);
        scene.inject(0, &late);
        scene.polls(2);
        let after = scene.owner.serve_report();
        assert_eq!(scene.sent(0), []);
        assert_eq!(
            (
                after.requests,
                after.refused_by_status,
                after.superseded,
                scene.owner.put_occupancy().live,
                slot(&scene, 0)
            ),
            (
                serve.requests,
                serve.refused_by_status,
                0,
                1,
                (Some(3), true, Some(4))
            ),
            "the older generation is dropped with no answer and changes nothing"
        );
    });
}

#[test]
fn a_cancel_of_a_later_generation_ends_the_hit_its_client_left_and_its_get_is_dropped() {
    scene(&PRINCIPALS, |mut scene| {
        unacknowledged(&mut scene, &[1]);
        let before = scene.owner.serve_report();

        let cancel = Header {
            kind: Kind::Cancel,
            status: Status::Cancelled as u16,
            metadata_len: 0,
            body_len: 0,
            grant: 0,
            remaining_ms: 0,
            ..scene.get(0, request(1, 2), 1)
        };
        let cancelled = scene.get(0, request(1, 2), 1);
        scene.inject(0, &cancel);
        scene.polls(2);
        assert_eq!(
            (
                scene.owner.serve_report().superseded,
                scene.owner.census().active,
                slot(&scene, 1).1
            ),
            (1, 0, false),
            "the CANCEL alone ends the hit its client left and frees the slot's binding"
        );
        scene.sent(0);
        scene.inject(0, &cancelled);
        scene.turns(8);
        let after = scene.owner.serve_report();
        assert_eq!(scene.sent(0), []);
        assert_eq!(
            (
                after.superseded,
                after.requests,
                after.refused_by_status,
                scene.owner.live_gets(),
                slot(&scene, 1)
            ),
            (
                1,
                before.requests,
                before.refused_by_status,
                0,
                (Some(2), false, None)
            ),
            "the cancelled GET is admitted nowhere, draws no answer, and the hit is sent no more"
        );
    });
}

#[test]
fn a_get_on_the_slot_of_a_miss_whose_error_is_pending_frees_the_slot_and_counts_no_supersession() {
    scene(&PRINCIPALS, |mut scene| {
        let miss = scene.get(0, request(1, 1), 9);
        let next = scene.get(0, request(1, 2), 1);
        scene.inject(0, &miss);
        scene.inject(0, &next);
        scene.turns(8);
        let sent = scene.sent(0);
        let serve = scene.owner.serve_report();
        assert_eq!(
            (
                errors(&sent, miss.request),
                fragments(&sent, next.request),
                serve.superseded,
                serve.requests
            ),
            (vec![], vec![0], 0, 2),
            "the miss ended by itself, its pending ERROR left with its slot, and the next GET was served"
        );
    });
}
