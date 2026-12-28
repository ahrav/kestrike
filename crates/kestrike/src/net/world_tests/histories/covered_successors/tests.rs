use crate::net::observe::Failure;
use crate::oracle::Obligation;
use crate::sim::manifest::Manifest;
use crate::sim::trace::{Outcome, PAYLOAD, Terminal, load};

use super::super::super::bundle::{admit, failure_code, traced};
use super::super::super::replay::{Replayed, replay};
use super::super::tests::first_failure;
use super::super::{Expect, activated, cataloged};
use super::{COVERED_HIT, COVERED_SUCCESSORS, PROBED, SUCCESSOR_PUBLISHED, TENURE_BOUND};

/// The roots the seeded tests pin: a small one and two drawn from the
/// 64-bit range.
const ROOTS: [u64; 3] = [11, 2_771_403_958_216_640_719, 17_905_336_124_870_551_203];

fn manifest(name: &str) -> Manifest {
    let text = crate::sim::manifest_tests::sample(name, &"a".repeat(64), "x86_64-linux");
    Manifest::parse(&text).expect("a valid manifest")
}

/// History `name` recorded under `root`: its ending, its violation record
/// and whether the bundle replayed to an equal digest.
fn successor_ran_at(name: &str, root: u64) -> (Outcome, Option<[u8; PAYLOAD]>, bool) {
    let mut manifest = manifest(name);
    manifest.root = root;
    let closed = traced(admit(&manifest).expect("admitted"), Vec::new());
    let loaded = load(&closed.sink, manifest.capacity().records()).expect("a loadable bundle");
    let Terminal::Complete { outcome, .. } = loaded.terminal else {
        panic!("{name} at {root}: {:?}", loaded.terminal);
    };
    let reproduced = replay(&closed.sink).expect("a replay").0 == Replayed::Reproduced;
    (outcome, loaded.violation, reproduced)
}

/// The family declares a pass for these six histories and no other. Under
/// each pinned root each of them ends `Pass` with no violation record and
/// replays to an equal digest, so its ending holds under each interleaving
/// these roots select. A run a limit stops ends `Inconclusive` and fails
/// the comparison.
#[test]
fn every_passing_covered_successor_history_passes_and_replays_under_pinned_roots() {
    let passing: Vec<_> = COVERED_SUCCESSORS
        .iter()
        .filter(|h| h.expect == Expect::Pass)
        .collect();
    assert_eq!(
        passing.iter().map(|h| h.name).collect::<Vec<_>>(),
        [
            "cs1-successor-put-of-a-key-its-predecessor-invalidated",
            "cs1-successor-put-of-a-key-its-predecessor-left",
            "cs0-tenure-binding-of-a-key-its-invalidate-covered",
            "cs0-tenure-binding-of-a-key-its-invalidate-left",
            "cs2-tenure-put-of-the-highest-version-its-invalidate-covers",
            "cs2-tenure-put-of-the-first-version-above-its-invalidate",
        ]
    );
    for history in passing {
        for root in ROOTS {
            assert_eq!(
                successor_ran_at(history.name, root),
                (Outcome::Pass, None, true),
                "{} at {root}",
                history.name
            );
        }
    }
}

/// Each control ends through its family's rule under each pinned root and
/// replays: one fences a fresh store's pages in place of its predecessor's,
/// two hand a GET's judge a served read, and one runs the binding check on
/// a key its INVALIDATE left bound. Each declares its rule and a premise,
/// and the family holds no other history that expects a violation.
#[test]
fn every_covered_successor_control_fails_through_its_named_check() {
    let killed = [
        ("cs1-successor-fenced-other-pages", SUCCESSOR_PUBLISHED),
        ("cs1-successor-key-read-as-served", SUCCESSOR_PUBLISHED),
        ("cs0-tenure-key-read-as-served", TENURE_BOUND),
        ("cs0-tenure-key-left-judged-covered", TENURE_BOUND),
        ("cs2-tenure-key-read-as-served", COVERED_HIT),
    ];
    for (name, rule) in killed {
        let declared = COVERED_SUCCESSORS
            .iter()
            .find(|h| h.name == name)
            .expect(name);
        assert_eq!(
            declared.expect,
            Expect::Violation(Obligation::History, rule),
            "{name}"
        );
        assert!(!declared.premise.is_empty(), "{name} declares its premise");
        for root in ROOTS {
            assert_eq!(
                successor_ran_at(name, root),
                (
                    Outcome::Violation,
                    Some(failure_code(&Failure::Violation(
                        Obligation::History,
                        cataloged(rule)
                    ))),
                    true
                ),
                "{name} at {root}"
            );
        }
    }
    let controls = COVERED_SUCCESSORS
        .iter()
        .filter(|h| matches!(h.expect, Expect::Violation(..)))
        .count();
    assert_eq!(controls, killed.len());
}

/// With the storage's admission closed after the acknowledgment, no
/// registration can look the covered key up. The tenure history then
/// credits no removed binding: it ends unsuccessful under the premise that
/// the binding was read, at each pinned root.
#[test]
fn a_tenure_history_whose_binding_cannot_be_read_ends_unsuccessful() {
    ends_unsuccessful_under("cs0-tenure-binding-unread", PROBED);
}

#[test]
fn a_tenure_history_whose_get_is_cancelled_ends_unsuccessful() {
    ends_unsuccessful_under(
        "cs2-tenure-get-of-the-covered-key-cancelled",
        "fresh GET missed",
    );
}

fn ends_unsuccessful_under(name: &str, premise: &'static str) {
    let declared = COVERED_SUCCESSORS
        .iter()
        .find(|h| h.name == name)
        .expect(name);
    assert_eq!(declared.expect, Expect::Unsuccessful(premise));
    for root in ROOTS {
        assert_eq!(
            first_failure(name, root),
            Some(Failure::Unsuccessful(premise)),
            "{name} at {root}"
        );
        assert_eq!(
            successor_ran_at(name, root),
            (Outcome::Unsuccessful, None, true),
            "{name} at {root}"
        );
    }
}

/// Each passing successor history witnesses a check of every obligation it
/// declares.
#[test]
fn every_passing_covered_successor_history_activates_the_obligations_it_declares() {
    for history in COVERED_SUCCESSORS
        .iter()
        .filter(|h| h.expect == Expect::Pass)
    {
        let activated = activated(history.witnesses);
        for obligation in history.obligations {
            assert!(
                activated.contains(obligation),
                "{}: {obligation:?} has no witnessed check",
                history.name
            );
        }
    }
}
