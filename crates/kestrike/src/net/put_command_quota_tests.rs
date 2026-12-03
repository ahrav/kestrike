//! The owner's quota of write commands a turn.
//!
//! With two commands per turn, the owner's write commands rise by two on that turn and no consume
//! pass waits for one. With one per turn, they rise by at most one per turn, a consume pass waits on the
//! turn the first command is spent, and the upload still publishes with every fragment receipted.
//!
//! Both runs use the owner scene of net/put_tests.rs and differ only in `PutConfig::commands`. Peer 1
//! prepares a six-fragment upload of key 5. Fragments 0 and 1 arrive first and the owner receipts them; they
//! fill the record's first segment, which stays staged until the payload is complete, so nothing is submitted
//! and the window opens to fragment 5. Fragments 2 to 5 then arrive before one owner poll, the burst turn.
//! Fragment 3 fills the second segment and fragments 4 and 5 complete the object, so that poll has four
//! segment writes ready: three later segments and the first. The scene's audit reads
//! `PutReport::write_commands` and `PutReport::command_waits` after every owner poll.
//!
//! - The scenario runs with one command a turn. No poll may submit more than one write command, the burst
//!   turn must submit one and count one command wait, and the upload must publish once with every fragment
//!   receipted and exact bytes.
//! - The counterpart runs the same steps with two commands a turn. The burst turn must submit two, and no poll
//!   may count a command wait. It shows that the volume's write room and the peer's share admit the second
//!   write, so the turn's quota alone holds it back in the scenario. The two writes left after the burst turn
//!   count no wait, since `command_waits` rises only while a received fragment is unconsumed.
//!
//! Not run: the uploading peer's own GET. Peer 1's upload frames are scripted through `Scene::fragment` and
//! injected past its client, so the read comes from client 0 (`Scene::read`).
//!
//! Each run computes what it saw into plain values inside the scene, lets the scene go, and the test
//! asserts last.

use std::cell::RefCell;
use std::rc::Rc;

use super::fetch::Outcome;
use super::frame::Kind;
use super::geometry::FRAGMENT_LEN;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::put::PutConfig;
use super::put_tests::{Scene, ready_upload, scene_with};

/// The key `ready_upload` names.
const NAME: u8 = 5;

/// Fragments of the upload: three 16 KiB segments of payload, four segment writes with the record's header.
const FRAGMENTS: u32 = 6;

/// Fragments that arrive before the burst.
const LEAD_IN: u32 = 2;

/// What one run saw.
#[derive(Debug)]
struct Seen {
    /// The receipt base the owner acknowledged for the lead-in fragments.
    lead_in_base: Option<u32>,
    /// The rise of (`write_commands`, `command_waits`) over each owner poll from the first lead-in fragment on.
    rises: Vec<(u64, u64)>,
    /// The index in `rises` of the burst turn.
    burst: usize,
    /// The highest receipt base the owner acknowledged.
    receipted: Option<u32>,
    /// RESULT frames the owner sent.
    results: usize,
    /// How the other client's GET of the key ended.
    outcome: Option<Outcome>,
    /// Whether that GET read the uploaded bytes.
    exact: bool,
}

/// Takes the owner's PUT replies to peer 1 and returns the highest receipt base and the RESULT count among them.
fn receipts(scene: &mut Scene<'_, '_>) -> (Option<u32>, usize) {
    let replies = scene.replies(1);
    let base = replies
        .iter()
        .filter(|reply| reply.kind == Kind::PutAck)
        .map(|reply| reply.index)
        .max();
    let results = replies
        .iter()
        .filter(|reply| reply.kind == Kind::PutResult)
        .count();
    (base, results)
}

/// The upload under `commands` write commands a turn.
fn run(commands: usize) -> Seen {
    let config = OwnerConfig {
        put: PutConfig {
            commands,
            ..OWNER.put
        },
        ..OWNER
    };
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut seen = None;
    scene_with(config, &PRINCIPALS, |mut scene| {
        let object = payload((FRAGMENTS * FRAGMENT_LEN) as usize, 77);
        let (at, serial) = ready_upload(&mut scene, &object);
        let start = scene.owner.put_report();
        trace
            .borrow_mut()
            .push((start.write_commands, start.command_waits));
        let log = Rc::clone(&trace);
        scene.audit = Some(Box::new(move |owner| {
            let report = owner.put_report();
            log.borrow_mut()
                .push((report.write_commands, report.command_waits));
        }));
        for index in 0..LEAD_IN {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.turns(6);
        let (lead_in_base, early) = receipts(&mut scene);
        let burst = trace.borrow().len() - 1;
        for index in LEAD_IN..FRAGMENTS {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.turns(30);
        let (receipted, late) = receipts(&mut scene);
        let (outcome, bytes) = scene.read(0, NAME, 0);
        seen = Some(Seen {
            lead_in_base,
            rises: Vec::new(),
            burst,
            receipted: receipted.max(lead_in_base),
            results: early + late,
            outcome,
            exact: bytes == object,
        });
    });
    let mut seen = seen.expect("the scene ran its body");
    seen.rises = trace
        .borrow()
        .windows(2)
        .map(|pair| (pair[1].0 - pair[0].0, pair[1].1 - pair[0].1))
        .collect();
    seen
}

/// Whether the run's upload published once with every fragment receipted and the other client read it exactly.
fn published(seen: &Seen) -> bool {
    seen.results == 1
        && seen.receipted == Some(FRAGMENTS)
        && seen.outcome == Some(Outcome::Complete)
        && seen.exact
}

#[test]
fn one_command_a_turn_submits_at_most_one_and_a_consume_pass_waits() {
    let seen = run(1);
    assert_eq!(
        seen.lead_in_base,
        Some(LEAD_IN),
        "premise: the owner receipted the lead-in fragments before the burst: {seen:?}"
    );
    assert!(
        seen.rises[..seen.burst].iter().all(|rise| *rise == (0, 0)),
        "premise: the lead-in fragments fill the staged first segment and submit nothing: {seen:?}"
    );
    assert!(
        seen.rises.iter().all(|rise| rise.0 <= 1),
        "with one command a turn, write commands rise by at most one per turn: {seen:?}"
    );
    assert_eq!(
        seen.rises.get(seen.burst),
        Some(&(1, 1)),
        "a consume pass waits on the turn the first command is spent: {seen:?}"
    );
    assert!(
        published(&seen),
        "the upload still publishes with every fragment receipted and exact bytes: {seen:?}"
    );
}

#[test]
fn two_commands_a_turn_submit_two_and_nothing_waits() {
    let seen = run(2);
    assert_eq!(
        seen.lead_in_base,
        Some(LEAD_IN),
        "premise: the owner receipted the lead-in fragments before the burst: {seen:?}"
    );
    assert!(
        seen.rises[..seen.burst].iter().all(|rise| *rise == (0, 0)),
        "premise: the lead-in fragments fill the staged first segment and submit nothing: {seen:?}"
    );
    assert_eq!(
        seen.rises.get(seen.burst),
        Some(&(2, 0)),
        "with two commands a turn, write commands rise by two on the burst turn: {seen:?}"
    );
    assert!(
        seen.rises.iter().all(|rise| rise.1 == 0),
        "with two commands a turn, no consume pass waits for one: {seen:?}"
    );
    assert!(
        published(&seen),
        "the upload publishes with every fragment receipted and exact bytes: {seen:?}"
    );
}
