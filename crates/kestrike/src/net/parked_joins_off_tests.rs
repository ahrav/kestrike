//! A GET whose lookup misses while joins are off.
//!
//! When joins are disabled, a lookup miss ends the GET immediately with Missing.
//!
//! The scenario: an owner started with `follow: FollowConfig::OFF`, and client 0's PUT of a key admitted
//! and prepared with one of its two fragments supplied, so the key's fill is in progress and nothing is
//! published. Client 1's GET of that key must end `Outcome::Missing` in the turns a GET of a key with no
//! fill takes, with no join and no saturation counted, nothing parked, and the owner's request census
//! as it was before the GET. The counterpart runs the same GET with no upload at all, and a third test shows
//! that the same upload is joinable when joins are on, so the first test's miss is the lookup's answer and
//! not a fill no GET could join.
//!
//! Each test decides what it saw into a value inside the scene and asserts after the scene's fixtures are
//! gone, so a failure ends in a result line.

use super::adapters::FRAGMENT;
use super::fetch::Outcome;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, key};
use super::parked::FollowConfig;
use super::parked_tests::{NAME as UNDER_UPLOAD, drive, open_upload};
use super::put_tests::{Scene, scene_with};
use super::requests::RequestCensus;

/// A key nobody uploads.
const NO_FILL: u8 = 9;
/// Each request's wait, far past every turn these tests take.
const WAIT_US: u64 = 30_000_000;
/// The most turns a GET is given to decide.
const TURNS: u64 = 2_000;
/// Turns after a GET's answer in which the owner lets go of what the GET held.
const SETTLE: u64 = 8;

/// What one GET showed.
#[derive(Debug, PartialEq, Eq)]
struct Get {
    outcome: Option<Outcome>,
    /// Bytes the client handed out.
    bytes: Vec<u8>,
    /// Turns from the GET's start to its outcome.
    turns: u64,
}

/// Client 1's GET of `name`, driven until it decides or [`TURNS`] pass.
fn get(scene: &mut Scene<'_, '_>, name: u8) -> Get {
    let now = scene.turn * 100;
    let id = scene.clients[1]
        .get(key(name), 0, 1 << 20, now, WAIT_US)
        .unwrap();
    let (mut bytes, mut turns) = (Vec::new(), 0);
    while turns < TURNS && scene.clients[1].outcome(id).is_none() {
        drive(scene, 1);
        turns += 1;
        while let Some(fragment) = scene.clients[1].take(id) {
            bytes.extend_from_slice(fragment.bytes());
        }
    }
    let outcome = scene.clients[1].outcome(id);
    if outcome.is_some() {
        assert!(scene.clients[1].retire(id), "a decided GET retires");
    }
    Get {
        outcome,
        bytes,
        turns,
    }
}

/// The owner's counts a GET may move.
#[derive(Debug, PartialEq, Eq)]
struct Counts {
    joined: u64,
    /// GETs refused at the total, the peer's and the fill's cap.
    saturated: [u64; 3],
    /// GETs parked now.
    parked: u32,
    census: RequestCensus,
}

fn counts(scene: &Scene<'_, '_>) -> Counts {
    let report = scene.owner.report().parked;
    Counts {
        joined: report.joined,
        saturated: [
            report.total_saturated,
            report.peer_saturated,
            report.fill_saturated,
        ],
        parked: scene.owner.parked_view().count,
        census: scene.owner.census(),
    }
}

fn joins_off() -> OwnerConfig {
    OwnerConfig {
        follow: FollowConfig::OFF,
        ..OWNER
    }
}

/// What the run of the key under upload showed.
struct UnderUpload {
    /// Whether the upload was undecided before the GETs and after them.
    open: [bool; 2],
    visible: bool,
    before: Counts,
    /// The GET of a key with no fill, in the same scene: the turns a lookup's miss takes.
    baseline: Get,
    get: Get,
    after: Counts,
}

fn under_upload(config: OwnerConfig) -> UnderUpload {
    let mut seen = None;
    scene_with(config, &PRINCIPALS, |mut scene| {
        let (put, _object) = open_upload(&mut scene);
        let opened = scene.clients[0].put_outcome(put).is_none();
        let before = counts(&scene);
        let baseline = get(&mut scene, NO_FILL);
        drive(&mut scene, SETTLE);
        let get = get(&mut scene, UNDER_UPLOAD);
        drive(&mut scene, SETTLE);
        seen = Some(UnderUpload {
            open: [opened, scene.clients[0].put_outcome(put).is_none()],
            visible: scene.visible(UNDER_UPLOAD),
            before,
            baseline,
            get,
            after: counts(&scene),
        });
    });
    seen.expect("the scene ran")
}

/// With joins off, a GET of a key whose upload is in progress ends `Missing` at its lookup.
#[test]
fn joins_off_a_get_of_a_key_under_upload_ends_missing_at_the_lookup() {
    let seen = under_upload(joins_off());
    // The premises: the upload is in progress the whole time, nothing is published, and the owner was
    // idle of GETs before.
    assert_eq!(
        seen.open,
        [true, true],
        "premise: the upload stays undecided"
    );
    assert!(!seen.visible, "premise: nothing is published under the key");
    assert_eq!(
        (
            seen.before.joined,
            seen.before.saturated,
            seen.before.parked
        ),
        (0, [0; 3], 0),
        "premise: no GET before"
    );
    assert_eq!(
        seen.baseline.outcome,
        Some(Outcome::Missing),
        "premise: a key with no fill is missing"
    );
    // The miss ends the GET with Missing.
    assert_eq!(
        seen.get.outcome,
        Some(Outcome::Missing),
        "with joins off the lookup's miss ends the GET Missing"
    );
    assert!(seen.get.bytes.is_empty(), "a missing GET hands out no byte");
    // Immediately: in the turns the lookup of a key with no fill takes, with no join attempted.
    assert_eq!(
        seen.get.turns, seen.baseline.turns,
        "the GET ends in the turns its lookup takes"
    );
    assert_eq!(seen.after.joined, 0, "no GET joined the fill");
    assert_eq!(
        seen.after.saturated, [0; 3],
        "the miss ends at the lookup, so no join met a cap"
    );
    assert_eq!(seen.after.parked, 0, "no GET is parked");
    assert_eq!(
        seen.after.census, seen.before.census,
        "the answered GETs left no request active or draining"
    );
}

/// The counterpart: the same owner and the same GET with no upload at all end `Missing` the same way.
#[test]
fn joins_off_a_get_of_a_key_with_no_fill_ends_missing() {
    let mut seen = None;
    scene_with(joins_off(), &PRINCIPALS, |mut scene| {
        let before = counts(&scene);
        let get = get(&mut scene, UNDER_UPLOAD);
        drive(&mut scene, SETTLE);
        seen = Some((before, get, counts(&scene)));
    });
    let (before, get, after) = seen.expect("the scene ran");
    assert_eq!(get.outcome, Some(Outcome::Missing));
    assert!(get.bytes.is_empty());
    assert_eq!(
        (after.joined, after.saturated, after.parked),
        (0, [0; 3], 0)
    );
    assert_eq!(after.census, before.census);
    assert_eq!(before.census.live(), 0, "the owner held no request");
}

/// The control: with joins on, the same GET of the same upload joins the fill and parks, so the miss
/// of the first test is what joins off decide and not a fill that takes no follower. The upload then
/// finishes and the parked GET reads the published object.
#[test]
fn joins_on_the_same_get_joins_the_upload_and_reads_its_object() {
    let mut seen = None;
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        let (put, object) = open_upload(&mut scene);
        let now = scene.turn * 100;
        let id = scene.clients[1]
            .get(key(UNDER_UPLOAD), 0, 1 << 20, now, WAIT_US)
            .unwrap();
        drive(&mut scene, 10);
        let parked = (counts(&scene), scene.clients[1].outcome(id));
        scene.clients[0]
            .supply(put, 1, &object[FRAGMENT..])
            .unwrap();
        let (mut bytes, mut turns) = (Vec::new(), 0);
        while turns < TURNS && scene.clients[1].outcome(id).is_none() {
            drive(&mut scene, 1);
            turns += 1;
            while let Some(fragment) = scene.clients[1].take(id) {
                bytes.extend_from_slice(fragment.bytes());
            }
        }
        let read = (scene.clients[1].outcome(id), bytes == object);
        drive(&mut scene, SETTLE);
        seen = Some((parked, read, counts(&scene)));
    });
    let ((parked, undecided), read, after) = seen.expect("the scene ran");
    assert_eq!(
        (parked.joined, parked.parked),
        (1, 1),
        "the GET joined and parked"
    );
    assert_eq!(undecided, None, "a parked GET is undecided");
    assert_eq!(
        read,
        (Some(Outcome::Complete), true),
        "the follower read the upload's object"
    );
    assert_eq!((after.saturated, after.parked), ([0; 3], 0));
}
