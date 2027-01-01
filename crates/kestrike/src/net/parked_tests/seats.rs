//! A GET that joined a fill and finds every read seat taken at the fill's end: it waits for a seat with the
//! identity of the version it joined and holds no right on that version meanwhile. When the seat comes it reads
//! that version where the object its lookup of the key finds is still that version, and ends with a status
//! where it is not. A GET that joined no fill waits with no version and reads the object its key holds when its
//! seat comes.

use crate::net::adapters::{FRAGMENT, upload};
use crate::net::fetch::Outcome;
use crate::net::frame::Status;
use crate::net::get_deadline_tests::instant;
use crate::net::owner_tests::{PRINCIPALS, key, payload};
use crate::net::pace::Shaper;
use crate::net::put_tests::Scene;
use crate::net::requests::RequestId;
use crate::net::upload::UploadOutcome;
use crate::sim::round::Actor;
use crate::storage::{AllocationId, CommandToken, WorkBudget};

use super::reads::pending_reads;
use super::{
    NAME, collect, drive, errors_in, finish_upload, fragment, get, open_upload, parked, scene,
    uploaded,
};

/// The scene's seeded object of 1,000 bytes, whose read stands at the device.
const STANDING: u8 = 1;

/// A GET that waits for the one read seat, and the standing read that holds the seat.
struct Waiting {
    /// Client 1's GET of [`NAME`]: it joined the first upload's fill, or found that upload's object by its lookup.
    id: RequestId,
    /// The bytes the first upload published.
    joined: Vec<u8>,
    /// Client 0's GET of the seeded object.
    standing: RequestId,
    /// The standing read's command, held at the device.
    held: Vec<CommandToken>,
}

/// Client 0's GET of the seeded object, driven until its read's command is pending at the device and held there.
fn standing_read(scene: &mut Scene<'_, '_>) -> (RequestId, Vec<CommandToken>) {
    let now = scene.turn * 100;
    let id = scene.clients[0]
        .get(key(STANDING), 0, 1 << 20, now, 30_000_000)
        .unwrap();
    let mut held = Vec::new();
    for _ in 0..400 {
        scene.turn_then(
            &mut [(Actor::Client(0), &mut |clients, _, now| {
                let _ = clients[0].poll(now);
            })],
            &mut |control, _| {
                for token in pending_reads(control) {
                    if control.try_hold(token).is_ok() {
                        held.push(token);
                    }
                }
            },
        );
        if !held.is_empty() {
            break;
        }
    }
    assert_eq!(
        held.len(),
        1,
        "premise: the standing GET's one read command is held"
    );
    (id, held)
}

/// The state a case starts from whose GET joined an upload's fill and came to the seat list behind the upload's
/// publication. Two cases build their own state: the case of a GET that joined no fill, whose GET finds the
/// published object by its lookup and parks behind nothing, and the case near its deadline, which shapes the
/// owner's egress first and holds time still ([`near_its_deadline`]). Here the owner counts its GETs by bytes
/// under a limit of one byte, so a read starts only while the drive holds no other read, and it holds the
/// standing read. Client 1's GET parks behind client 0's upload; the upload publishes; the woken GET's read of
/// the published version finds the seat taken, and the GET leaves the parked table for the seat list of the
/// large records, undecided.
fn waiting(scene: &mut Scene<'_, '_>) -> Waiting {
    scene.owner.bound_gets(Some(1));
    let (standing, held) = standing_read(scene);
    let (put, joined) = open_upload(scene);
    let id = get(scene, 1, 30_000_000);
    drive(scene, 10);
    assert_eq!(
        (parked(scene), scene.owner.get_waits()),
        (1, [0, 0]),
        "premise: the GET parked behind the upload's fill, and no GET waits for a seat"
    );
    finish_upload(scene, put, &joined);
    assert_eq!(uploaded(scene, put), Some(UploadOutcome::Published));
    for _ in 0..400 {
        if parked(scene) == 0 {
            break;
        }
        drive(scene, 1);
    }
    assert_eq!(
        (
            parked(scene),
            scene.owner.report().parked.woke,
            scene.owner.get_waits(),
            scene.clients[1].outcome(id),
        ),
        (0, 1, [1, 0], None),
        "premise: the fill ended and the woken GET, which found the seat taken, waits for it undecided"
    );
    assert!(scene.clients[0].retire(put), "premise: the upload retires");
    for _ in 0..400 {
        if scene.owner.put_occupancy().live == 0 {
            break;
        }
        drive(scene, 1);
    }
    Waiting {
        id,
        joined,
        standing,
        held,
    }
}

/// The device returns the standing read, whose bytes then leave the owner's count and free the seat; the
/// waiting GET's outcome and bytes, and then the standing GET's, which read its own object in every case.
fn seated(scene: &mut Scene<'_, '_>, waiting: &Waiting) -> (Option<Outcome>, Vec<u8>) {
    assert_eq!(
        (
            scene.owner.get_waits(),
            scene.clients[1].outcome(waiting.id)
        ),
        ([1, 0], None),
        "premise: the GET still waits for the seat"
    );
    for token in &waiting.held {
        scene.control.release(*token);
    }
    let answer = collect(scene, 1, waiting.id);
    assert_eq!(
        collect(scene, 0, waiting.standing),
        (Some(Outcome::Complete), payload(1000, 1)),
        "the standing GET read its own object"
    );
    answer
}

/// Which of the two uploads' bytes a GET's bytes are.
fn version(bytes: &[u8], joined: &[u8], replacement: &[u8]) -> &'static str {
    if bytes.is_empty() {
        "no bytes"
    } else if bytes == joined {
        "the version it joined"
    } else if bytes == replacement {
        "the replacement"
    } else {
        "neither version"
    }
}

/// Client 0's second upload of [`NAME`], an object of two fragments whose bytes differ from the first upload's,
/// driven until it published.
fn replaced(scene: &mut Scene<'_, '_>) -> Vec<u8> {
    let replacement = payload(2 * FRAGMENT, 62);
    let second = upload(scene, NAME, &replacement, 30_000_000);
    for index in 0..2 {
        let supplied = (0..400).any(|_| {
            let taken = (scene.clients[0])
                .supply(second, index, fragment(&replacement, index))
                .is_ok();
            if !taken {
                drive(scene, 1);
            }
            taken
        });
        assert!(supplied, "premise: the second upload took fragment {index}");
    }
    assert_eq!(
        uploaded(scene, second),
        Some(UploadOutcome::Published),
        "premise: a second PUT published under the key while the GET waited"
    );
    replacement
}

/// The allocation of the object a lookup of [`NAME`] finds, read on a registration of the scene's own.
fn object(scene: &Scene<'_, '_>) -> Option<AllocationId> {
    let mut reader = scene.storage.register().unwrap();
    let lease = reader
        .lookup(&key(NAME), 4, &mut WorkBudget::new(1 << 16))
        .ok()?;
    Some(lease.id())
}

/// A second PUT replaces the key while the GET waits for the seat. The GET joined the first upload's version,
/// which is the key's object no longer, so it ends `RequestPressure`, the status of a declined read, with no
/// byte handed out: its client's GET ends in pressure, and the caller may submit a fresh GET. An owner that
/// queued the woken GET by its request alone and read by key once the seat came free would answer it
/// `Complete` with the replacement's bytes.
#[test]
fn a_joined_get_whose_version_is_replaced_while_it_waits_for_a_read_seat_ends_request_pressure_with_no_bytes()
 {
    scene(&PRINCIPALS, |mut scene| {
        let waiting = waiting(&mut scene);
        let replacement = replaced(&mut scene);
        assert_ne!(replacement, waiting.joined);
        let (outcome, bytes) = seated(&mut scene, &waiting);
        assert_eq!(
            (outcome, version(&bytes, &waiting.joined, &replacement)),
            (Some(Outcome::Pressure(Status::RequestPressure)), "no bytes"),
            "the GET that joined the first upload's fill reads no byte of the upload that replaced it"
        );
    });
}

/// Nothing replaces or removes the key's object while the GET waits for the seat, so the GET reads the version
/// it joined once the seat comes, with no pressure status. An owner that ended every joined GET that found no
/// seat, or that held a waiting GET's version against the wrong identity, would end it `RequestPressure`.
#[test]
fn a_joined_get_that_waits_for_a_read_seat_reads_the_version_it_joined() {
    scene(&PRINCIPALS, |mut scene| {
        let waiting = waiting(&mut scene);
        let (outcome, bytes) = seated(&mut scene, &waiting);
        assert_eq!(
            (outcome, version(&bytes, &waiting.joined, &[])),
            (Some(Outcome::Complete), "the version it joined"),
            "the GET reads the version its fill published, behind the wait"
        );
    });
}

/// An INVALIDATE removes the key's object while the GET waits for the seat, and client 0 opens a new upload of
/// the key, whose fill a missed lookup could join. The GET ends when the seat comes, under the owner's status
/// `Missing`, and parks behind no later fill. The client's outcome reads `Missing` under the owner's `Missing`
/// and under its `Expired` alike, so the case reads the status off the owner's count of the ERROR frames it
/// sent: one of `Missing` and none of `Expired`. An owner that read the waiting GET by its key as it reads a GET
/// that never parked would park it a second time, behind another producer than the one it joined, and one that
/// ended every waiting GET whose lookup found no object as `Expired` would send that status.
#[test]
fn a_joined_get_whose_version_is_removed_while_it_waits_for_a_read_seat_ends_missing_and_parks_no_more()
 {
    scene(&PRINCIPALS, |mut scene| {
        let waiting = waiting(&mut scene);
        let mut budget = crate::storage::WorkBudget::new(1 << 12);
        scene.owner.invalidate(&key(NAME), 4, &mut budget).unwrap();
        let (later, _) = open_upload(&mut scene);
        let sent = |scene: &Scene<'_, '_>| {
            let report = scene.owner.serve_report();
            [Status::Missing, Status::Expired].map(|status| report.errors_of(status))
        };
        let before = sent(&scene);
        let (outcome, bytes) = seated(&mut scene, &waiting);
        assert_eq!(
            (outcome, bytes.len(), parked(&scene)),
            (Some(Outcome::Missing), 0, 0),
            "the GET whose version an INVALIDATE removed ends Missing and follows no later upload"
        );
        let after = sent(&scene);
        assert_eq!(
            [after[0] - before[0], after[1] - before[1]],
            [1, 0],
            "the owner ended the GET with its status Missing, and sent no Expired"
        );
        assert_eq!(
            scene.clients[0].put_outcome(later),
            None,
            "premise: the later upload was open when the GET ended"
        );
    });
}

/// The owner withholds its reads while the GET waits for the seat, behind the end of the fill it joined. When the seat
/// comes the read admission ends the GET ahead of its lookup: its client is sent an ERROR of status `Missing`, and the
/// answer stands out of the serve core's `missed` by its cause, the withhold, whatever object the key holds. The key's
/// object is still the version the GET joined, so the status comes from no lookup that missed. An owner that handed on
/// the admission's status alone at this start would count it as a miss of the cache.
#[test]
fn a_joined_get_that_a_withhold_ends_at_its_read_seat_answers_missing_and_stands_out_of_missed() {
    use crate::failover::serving::Event;
    use crate::failover::withhold::{M_US, W_US};
    struct Clock;
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(W_US + 1)
        }
    }
    scene(&PRINCIPALS, |mut scene| {
        scene.owner.set_serving_clock(Box::new(Clock));
        let waiting = waiting(&mut scene);
        let peer = Event::Peer {
            read_at: Some(M_US + 2),
        };
        for event in [
            Event::Refresh { at: 0 },
            Event::ReadFailed { sent_at: 1 },
            peer,
        ] {
            scene.owner.authority_event(event, scene.turn * 100);
        }
        assert!(
            scene.owner.authority_report().withheld && object(&scene).is_some(),
            "premise: the owner withholds its reads and holds the version the GET joined"
        );
        assert_eq!(
            (scene.owner.get_waits(), scene.sent(1).len()),
            ([1, 0], 0),
            "premise: the GET still waits for the seat, and no frame toward its client stands on the link"
        );
        let wire = scene.clients[1].get_wire(waiting.id).unwrap();
        let missed = scene.owner.serve_report().missed;
        for token in &waiting.held {
            scene.control.release(*token);
        }
        let mut errors: Vec<u16> = (errors_in(&mut scene, wire, 200).iter())
            .map(|(_, status)| *status)
            .collect();
        errors.dedup();
        assert_eq!(
            (errors, scene.owner.get_waits()),
            (vec![Status::Missing as u16], [0, 0]),
            "the withhold ends the GET when its seat comes"
        );
        assert_eq!(
            scene.owner.serve_report().missed,
            missed,
            "a withheld answer is no miss of the cache"
        );
    });
}

/// An INVALIDATE removes the joined version while the GET waits, and client 0's next upload of the key takes the
/// slot the version left, the lowest free one of the key's window, at a later incarnation. The lookup then finds
/// an object in the joined version's slot that is not that version, and the GET ends `RequestPressure` with no
/// byte of it. An owner that compared the waiting GET's identity by its slot alone would answer it `Complete`
/// with the later object's bytes.
#[test]
fn a_joined_get_reads_no_byte_of_a_later_object_in_the_slot_its_version_left() {
    scene(&PRINCIPALS, |mut scene| {
        let waiting = waiting(&mut scene);
        let joined = object(&scene).expect("premise: the joined version is the key's object");
        let mut budget = WorkBudget::new(1 << 12);
        scene.owner.invalidate(&key(NAME), 4, &mut budget).unwrap();
        assert_eq!(
            object(&scene),
            None,
            "premise: the INVALIDATE removed the joined version"
        );
        let replacement = replaced(&mut scene);
        assert_ne!(replacement, waiting.joined);
        let later = object(&scene).expect("premise: the later upload's object is the key's object");
        assert_eq!(
            (
                later.slot_index(),
                later.incarnation() > joined.incarnation()
            ),
            (joined.slot_index(), true),
            "premise: the later object stands in the joined version's slot at a later incarnation"
        );
        let (outcome, bytes) = seated(&mut scene, &waiting);
        assert_eq!(
            (outcome, version(&bytes, &waiting.joined, &replacement)),
            (Some(Outcome::Pressure(Status::RequestPressure)), "no bytes"),
            "the GET reads no byte of the object that took its version's slot"
        );
    });
}

/// A GET that joined no fill finds the key's object and no seat, and waits with no version. A second PUT
/// replaces the key meanwhile, and the GET reads the newer object when its seat comes, as a GET that arrived
/// then would. An owner whose seat list gave every waiter the identity of the object its first lookup found
/// would end this GET `RequestPressure`.
#[test]
fn a_get_that_joined_no_fill_and_waits_for_a_read_seat_reads_the_object_its_key_holds_when_the_seat_comes()
 {
    scene(&PRINCIPALS, |mut scene| {
        scene.owner.bound_gets(Some(1));
        let (standing, held) = standing_read(&mut scene);
        let (put, first) = open_upload(&mut scene);
        finish_upload(&mut scene, put, &first);
        assert_eq!(uploaded(&mut scene, put), Some(UploadOutcome::Published));
        assert!(scene.clients[0].retire(put), "premise: the upload retires");
        let id = get(&mut scene, 1, 30_000_000);
        for _ in 0..400 {
            if scene.owner.get_waits() != [0, 0] {
                break;
            }
            drive(&mut scene, 1);
        }
        assert_eq!(
            (
                scene.owner.get_waits(),
                scene.owner.report().parked.joined,
                scene.clients[1].outcome(id),
            ),
            ([1, 0], 0, None),
            "premise: the GET joined no fill, found the seat taken and waits for it undecided"
        );
        let waiting = Waiting {
            id,
            joined: first,
            standing,
            held,
        };
        let replacement = replaced(&mut scene);
        assert_ne!(replacement, waiting.joined);
        let (outcome, bytes) = seated(&mut scene, &waiting);
        assert_eq!(
            (outcome, version(&bytes, &waiting.joined, &replacement)),
            (Some(Outcome::Complete), "the replacement"),
            "the GET that joined no fill reads the object the key holds when its seat comes"
        );
    });
}

/// The wait, in microseconds, of the GET that [`near_its_deadline`] parks: two milliseconds, which the wire
/// carries exactly.
const WAIT_US: u64 = 2_000;

/// The time ahead of a GET's deadline by which an owner whose egress is shaped wants the GET's bytes gone, in
/// microseconds. It restates the owner's private margin, `DEADLINE_MARGIN_US` of `net/serve.rs`, which a case
/// cannot name: where that margin changes, the case below fails, and this constant is the place to bring
/// along.
const MARGIN_US: u64 = 1_600;

/// A joined GET whose seat comes `left_us` ahead of the instant its bytes are to be gone by, its deadline less
/// [`MARGIN_US`], on an owner whose egress is shaped at [`Shaper::FLOOR`], 500 bytes a microsecond: the GET's
/// outcome, which version its bytes are, and the owner's count of reads refused because their bytes could not
/// leave by that instant. Time stands still from the GET's admission, so its deadline is that instant and
/// [`WAIT_US`], and then steps once, to the instant the standing read returns at.
fn near_its_deadline(left_us: u64) -> (Option<Outcome>, &'static str, u64) {
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        for exceeded in [0, 1] {
            scene.owner.transport_mut().exceeded = Some(exceeded);
            drive(&mut scene, Shaper::CONTROL_US / 100 + 1);
        }
        scene.owner.transport_mut().exceeded = None;
        assert_eq!(
            scene.owner.serve_report().shaped_bytes_per_s,
            Shaper::FLOOR,
            "premise: the owner's egress is shaped at the floor"
        );
        scene.owner.bound_gets(Some(1));
        let (standing, held) = standing_read(&mut scene);
        let (put, joined) = open_upload(&mut scene);
        let asked_us = scene.turn * 100;
        let id = scene.clients[1]
            .get(key(NAME), 0, 1 << 20, asked_us, WAIT_US)
            .unwrap();
        for _ in 0..400 {
            if parked(&scene) == 1 {
                break;
            }
            instant(&mut scene, asked_us);
        }
        assert_eq!(parked(&scene), 1, "premise: the GET parked behind the fill");
        finish_upload(&mut scene, put, &joined);
        for _ in 0..400 {
            if parked(&scene) == 0 {
                break;
            }
            instant(&mut scene, asked_us);
        }
        assert_eq!(
            (
                parked(&scene),
                scene.owner.get_waits(),
                scene.clients[1].outcome(id),
                scene.owner.serve_report().refused_deadline,
            ),
            (0, [1, 0], None, 0),
            "premise: the woken GET waits for the seat undecided, and no read was refused for its deadline"
        );
        for token in &held {
            scene.control.release(*token);
        }
        let mut bytes = Vec::new();
        for _ in 0..2_000 {
            instant(&mut scene, asked_us + WAIT_US - MARGIN_US - left_us);
            while let Some(fragment) = scene.clients[1].take(id) {
                bytes.extend_from_slice(fragment.bytes());
            }
            while scene.clients[0].take(standing).is_some() {}
            if scene.clients[1].outcome(id).is_some() {
                break;
            }
        }
        seen = Some((
            scene.clients[1].outcome(id),
            version(&bytes, &joined, &[]),
            scene.owner.serve_report().refused_deadline,
        ));
    });
    seen.unwrap()
}

/// The joined version's record takes three DATA frames of 17,598 wire bytes, which the floor carries in 36
/// microseconds, and a shaped owner wants a GET's bytes gone 1.6 ms ahead of its deadline. A seat that comes 30
/// microseconds ahead of that instant starts no read: the GET's read passes the check of its version and its
/// seat and is then refused by the shaped egress, as any read is, so the GET ends `RequestPressure` with no
/// byte and the owner counts one deadline refusal. A seat that comes 300 microseconds ahead of that instant
/// reads the version. An owner whose versioned start left the egress admission out would start the first read
/// and count no refusal, and an owner that refused every read a seat starts would refuse the second.
#[test]
fn a_joined_get_whose_seat_comes_too_late_for_the_shaped_egress_ends_request_pressure_and_counts_a_deadline_refusal()
 {
    assert_eq!(
        near_its_deadline(30),
        (
            Some(Outcome::Pressure(Status::RequestPressure)),
            "no bytes",
            1
        ),
        "30 us carry 15,000 bytes"
    );
    assert_eq!(
        near_its_deadline(300),
        (Some(Outcome::Complete), "the version it joined", 0),
        "300 us carry 150,000 bytes"
    );
}

/// Turns that poll both clients until a read command that `seen` does not name is pending at the device, where
/// the turn that finds it holds it; the command's token.
fn next_read_held(scene: &mut Scene<'_, '_>, seen: &[CommandToken]) -> CommandToken {
    let mut found = None;
    for _ in 0..400 {
        scene.turn_then(
            &mut [
                (Actor::Client(0), &mut |clients, _, now| {
                    let _ = clients[0].poll(now);
                }),
                (Actor::Client(1), &mut |clients, _, now| {
                    let _ = clients[1].poll(now);
                }),
            ],
            &mut |control, _| {
                let fresh = (pending_reads(control).into_iter())
                    .find(|token| !seen.contains(token) && control.try_hold(*token).is_ok());
                found = found.or(fresh);
            },
        );
        if found.is_some() {
            break;
        }
    }
    found.expect("premise: a read command became pending at the device")
}

/// The joined GET stands first in the list of the large records, and client 0's GET of the same key, which
/// found the published version and no seat, waits behind it with no version. When the seat comes one of the
/// two starts its read, and the case holds that read's first command at the device, so the other still waits.
/// A second PUT then replaces the key. The read that started holds its right and reads the first upload's
/// version; the GET that still waits is read when the next seat comes. The joined GET reads the version it
/// joined, so it was the one that started, and the GET behind it reads the replacement, as a GET with no
/// version does. An owner whose retry asked for the seat as a GET that never waited (`Seats::asks` with `waited`
/// false) would find the list not empty, put the joined GET behind the second and start the second GET's read:
/// that GET would read the first upload's version, and the joined GET would end `RequestPressure`.
#[test]
fn a_joined_get_at_the_head_of_its_list_starts_its_read_ahead_of_the_get_that_waits_behind_it() {
    scene(&PRINCIPALS, |mut scene| {
        let waiting = waiting(&mut scene);
        let behind = get(&mut scene, 0, 30_000_000);
        for _ in 0..400 {
            if scene.owner.get_waits() == [2, 0] {
                break;
            }
            drive(&mut scene, 1);
        }
        assert_eq!(
            (
                scene.owner.get_waits(),
                scene.clients[1].outcome(waiting.id),
                scene.clients[0].outcome(behind),
            ),
            ([2, 0], None, None),
            "premise: the second GET waits behind the joined GET in one list, both undecided"
        );
        for token in &waiting.held {
            scene.control.release(*token);
        }
        let first = next_read_held(&mut scene, &waiting.held);
        assert_eq!(
            scene.owner.get_waits(),
            [1, 0],
            "premise: the seat came, one of the two GETs started its read, and the other still waits"
        );
        let replacement = replaced(&mut scene);
        assert_ne!(replacement, waiting.joined);
        assert_eq!(
            (
                scene.owner.get_waits(),
                scene.clients[1].outcome(waiting.id),
                scene.clients[0].outcome(behind),
            ),
            ([1, 0], None, None),
            "premise: the key was replaced while one read stood at the device and the other GET waited"
        );
        scene.control.release(first);
        let (mut read, mut read_behind, mut stood) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..2_000 {
            drive(&mut scene, 1);
            while let Some(fragment) = scene.clients[1].take(waiting.id) {
                read.extend_from_slice(fragment.bytes());
            }
            while let Some(fragment) = scene.clients[0].take(behind) {
                read_behind.extend_from_slice(fragment.bytes());
            }
            while let Some(fragment) = scene.clients[0].take(waiting.standing) {
                stood.extend_from_slice(fragment.bytes());
            }
            let decided = scene.clients[1].outcome(waiting.id).is_some()
                && scene.clients[0].outcome(behind).is_some()
                && scene.clients[0].outcome(waiting.standing).is_some();
            if decided {
                break;
            }
        }
        assert_eq!(
            (
                scene.clients[1].outcome(waiting.id),
                version(&read, &waiting.joined, &replacement),
                scene.clients[0].outcome(behind),
                version(&read_behind, &waiting.joined, &replacement),
            ),
            (
                Some(Outcome::Complete),
                "the version it joined",
                Some(Outcome::Complete),
                "the replacement"
            ),
            "the joined GET, first in its list, started its read first; the GET behind it read when its seat came"
        );
        assert_eq!(
            (scene.clients[0].outcome(waiting.standing), stood),
            (Some(Outcome::Complete), payload(1000, 1)),
            "the standing GET read its own object"
        );
    });
}
