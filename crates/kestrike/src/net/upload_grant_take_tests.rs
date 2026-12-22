//! NIC takes of an upload's source slots against the owner's grant.
//!
//! The client sends a fragment, and the device takes its source slot, only
//! below the owner's grant (the oracle's rule "a NIC take of a source slot
//! exceeded the active grant"). The owner's PUT window is smaller than the upload's three
//! fragments, every fragment is supplied at once, and a rule delays every PUT
//! DATA while the link returns a device reference only at delivery, so each
//! sent fragment's source slot stays in device custody across turn boundaries
//! and the adapter records its NIC take. The shared oracle judges the rows.

use crate::oracle::{ActionKind, Custodian, Label, Obligation, Recorder, Verdict, check};

use super::adapters::{Attempt, FRAGMENT, LEN, tenures};
use super::frame::Kind;
use super::link::TxRelease;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS};
use super::put::PutConfig;
use super::put_tests::scene_with;
use super::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use super::upload::UploadOutcome;

/// Fragments of an object of [`LEN`] bytes.
const FRAGMENTS: u32 = LEN.div_ceil(FRAGMENT as u64) as u32;

/// Turns the rule delays every PUT DATA datagram.
const DELAY: u64 = 200;

/// The rule the oracle raises for a NIC take at or past the grant.
const RULE: &str = "a NIC take of a source slot exceeded the active grant";

/// What one recorded upload showed.
struct Observed {
    /// The grant the owner's READY carried.
    ready_grant: u32,
    /// PUT DATA datagrams the rule delayed on the upload's link.
    delayed: usize,
    /// Each NIC take of a source slot, in row order: its fragment and the
    /// highest grant a READY or ACK row before it carried.
    nic_takes: Vec<(u32, u32)>,
    /// The client's outcome at the end of the run.
    outcome: Option<UploadOutcome>,
    /// The shared oracle's verdict over every recorded row.
    verdict: Verdict,
}

/// Records one upload of key 6 through the attempt adapter on a scene whose
/// owner grants `window` fragments past its receipt base. A rule delays
/// every PUT DATA by [`DELAY`] turns and the link returns a datagram's
/// device reference at delivery. Every fragment is supplied before the first
/// turn that follows READY, each turn runs one client poll, and the adapter
/// observes after every turn.
fn recorded(window: u32) -> Observed {
    let config = OwnerConfig {
        put: PutConfig {
            window,
            ..OWNER.put
        },
        ..OWNER
    };
    let mut observed = None;
    scene_with(config, &PRINCIPALS, |mut scene| {
        let delay = Rule::new(Selector::Kind(Kind::PutData), Effect::Delay(DELAY));
        let rules =
            Chain::new(vec![delay], &[1], &MANIFEST).expect("a one-rule chain with its last tap");
        scene.nets[0].borrow_mut().set_rules(rules);
        scene.nets[0]
            .borrow_mut()
            .set_tx_release(TxRelease::AtDelivery);
        let mut rec = Recorder::new(1);
        let mut tenures = tenures(&scene);
        let mut attempt = Attempt::begin(&mut scene, &mut rec, (6, Label(1)), LEN, &mut tenures);
        let ready_grant = attempt.receipt.1;
        attempt.run(&mut scene, &mut rec, 6_000);
        let outcome = attempt.outcome;
        let delayed = {
            let net = scene.nets[0].borrow();
            let captures = net.rules().captures();
            let last = captures
                .iter()
                .map(|capture| capture.tap)
                .max()
                .unwrap_or(0);
            captures
                .iter()
                .filter(|capture| {
                    capture.tap == last
                        && capture.kind == Some(Kind::PutData)
                        && capture.decision.delay == Some(DELAY)
                })
                .count()
        };
        let mut granted = 0;
        let mut nic_takes = Vec::new();
        for row in rec.rows() {
            if matches!(row.kind, ActionKind::Ready | ActionKind::Ack) {
                granted = granted.max(row.grant.unwrap_or(0));
            }
            if row.kind == ActionKind::Take
                && row.custodian == Some(Custodian::Nic)
                && let Some(fragment) = row.fragment
            {
                nic_takes.push((fragment, granted));
            }
        }
        observed = Some(Observed {
            ready_grant,
            delayed,
            nic_takes,
            outcome,
            verdict: check(&rec.finish()),
        });
    });
    observed.expect("the scene ran its body")
}

/// The obligations a recorded upload activates; the scenario reads nothing back, so no row activates the bytes obligation.
const JUDGED: [Obligation; 2] = [Obligation::History, Obligation::Custody];

#[unit_fixture]
/// The premises every run of the scenario must form: READY granted `grant`
/// fragments, the rule delayed PUT DATA, and the adapter recorded a NIC take
/// of every fragment's source slot.
fn premises(seen: &Observed, grant: u32) {
    assert_eq!(
        seen.ready_grant, grant,
        "premise: the owner's READY grants its window"
    );
    assert!(
        seen.delayed > 0,
        "premise: the rule delayed PUT DATA, so the link held device references across turns"
    );
    let mut taken: Vec<u32> = seen
        .nic_takes
        .iter()
        .map(|&(fragment, _)| fragment)
        .collect();
    taken.sort_unstable();
    taken.dedup();
    assert_eq!(
        taken,
        (0..FRAGMENTS).collect::<Vec<_>>(),
        "premise: the adapter recorded a NIC take of every fragment's source slot"
    );
}

/// The judgments: the oracle passes the rows, so no NIC take names a fragment
/// at or past the grant the client held, and the upload publishes.
fn judged(seen: &Observed) {
    assert_ne!(
        seen.verdict.violated().map(|(_, rule)| rule),
        Some(RULE),
        "the oracle found a NIC take at or past the grant; takes as (fragment, grant): {:?}",
        seen.nic_takes
    );
    assert!(
        seen.verdict.satisfies(&JUDGED),
        "the oracle refuses the upload's rows: {:?}",
        seen.verdict
    );
    let past: Vec<_> = (seen.nic_takes.iter())
        .filter(|&&(fragment, granted)| fragment >= granted)
        .collect();
    assert!(
        past.is_empty(),
        "NIC takes at or past the grant, as (fragment, grant): {past:?}"
    );
    assert_eq!(seen.outcome, Some(UploadOutcome::Published));
}

/// A window of one fragment: READY grants fragment 0 alone while the client
/// holds all three, so fragments 1 and 2 wait for the ACKs that grant them.
#[test]
fn a_window_of_one_lets_the_device_take_each_fragment_only_once_granted() {
    let seen = recorded(1);
    const {
        assert!(
            1 < FRAGMENTS,
            "premise: the window is below the fragment count"
        )
    };
    premises(&seen, 1);
    judged(&seen);
}

/// A window of two fragments: READY grants fragments 0 and 1, and fragment 2
/// waits for the ACK that raises the grant.
#[test]
fn a_window_of_two_lets_the_device_take_the_last_fragment_only_once_granted() {
    let seen = recorded(2);
    const {
        assert!(
            2 < FRAGMENTS,
            "premise: the window is below the fragment count"
        )
    };
    premises(&seen, 2);
    judged(&seen);
}

/// The counterpart without the withheld grant: under the fixture's window of four
/// READY grants every fragment, the client sends all three at once, and the
/// oracle passes the same rows.
#[test]
fn a_window_that_covers_the_upload_lets_every_fragment_leave_at_once() {
    let seen = recorded(OWNER.put.window);
    const {
        assert!(
            OWNER.put.window >= FRAGMENTS,
            "premise: the window covers the upload"
        )
    };
    premises(&seen, FRAGMENTS);
    judged(&seen);
}
