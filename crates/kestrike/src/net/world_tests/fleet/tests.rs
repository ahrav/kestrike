//! The fleet profiles against the fleet scenario they run: the healthy profile's bundle counts, the control's
//! ends in the profile's violation, each replays to its recorded digest, and the judgment's mapping keeps a
//! premise that did not form apart from the violation.

use crate::sim::manifest::Manifest;
use crate::sim::trace::{Loaded, load};

use super::super::bundle::{admit, failure_code, traced};
use super::super::replay::{Replayed, replay_recording};
use super::*;

/// The sample manifest of `profile` at `root`.
fn manifest(profile: &str, root: u64) -> Manifest {
    let text = crate::sim::manifest_tests::sample(profile, &"a".repeat(64), "x86_64-linux");
    let mut manifest = Manifest::parse(&text).unwrap();
    manifest.root = root;
    manifest
}

/// Runs `manifest` into memory and loads the bundle it recorded.
fn ran(manifest: &Manifest) -> (Terminal, [u8; 32], Loaded) {
    let closed = traced(admit(manifest).unwrap(), Vec::new());
    let loaded = load(&closed.sink, manifest.capacity().records()).unwrap();
    assert_eq!(
        (loaded.digest, loaded.terminal, loaded.work),
        (closed.digest, closed.terminal, closed.work)
    );
    (closed.terminal, closed.digest, loaded)
}

/// The profile's rule is the text the fleet scenario's outcome fails under, so a report that fails it is the
/// profile's violation and no other failure is.
#[test]
fn the_profiles_rule_is_the_fleet_scenarios_witness_rule() {
    assert_eq!(DISPLACED_WITNESS, hosts::DISPLACED_WITNESS);
}

/// The healthy profile's run counts on roots 1 to 3: a complete pass with the Contain obligation fired, no
/// violation and one decision of the bundle's chooser, the fleet's root, its work the fleet's rounds; a second
/// run of the same manifest records the same digest, and another root another digest.
#[test]
fn the_fleet_profile_s_run_counts_and_records_one_digest_a_root() {
    let required = bit(Obligation::Contain);
    let mut digests = Vec::new();
    for root in 1..=3 {
        let manifest = manifest("fleet-standby-across-flip", root);
        let (terminal, digest, loaded) = ran(&manifest);
        let passed = Terminal::Complete {
            outcome: Outcome::Pass,
            fired: required,
            required,
        };
        assert_eq!(terminal, passed, "root {root}");
        assert!(terminal.counts(), "root {root}");
        assert_eq!(
            (loaded.violation, loaded.decisions, loaded.work.decisions),
            (None, 1, 1),
            "root {root}"
        );
        assert!(
            loaded.work.turns > 0 && loaded.work.virtual_us > 0,
            "root {root}"
        );
        assert_eq!(ran(&manifest).1, digest, "root {root}");
        digests.push(digest);
    }
    assert!(digests[0] != digests[1] && digests[1] != digests[2]);
}

/// The control's run ends in the profile's violation on roots 1 to 3: a complete violation of Contain whose
/// record is the code of [`DISPLACED_WITNESS`], with the obligation fired, since the flip formed.
#[test]
fn the_fleet_control_ends_in_the_displaced_witness_violation() {
    let required = bit(Obligation::Contain);
    for root in 1..=3 {
        let manifest = manifest("fleet-standby-across-flip-advanced", root);
        let (terminal, _, loaded) = ran(&manifest);
        let violated = Terminal::Complete {
            outcome: Outcome::Violation,
            fired: required,
            required,
        };
        assert_eq!(terminal, violated, "root {root}");
        let rule = "a standby's attach record returned its witness on a volume a flip displaced";
        let code = failure_code(&Failure::Violation(Obligation::Contain, rule));
        assert_eq!(loaded.violation, Some(code), "root {root}");
    }
}

/// The judgment by the run's failure: a violation is complete under its rule, an unsuccessful ending records no
/// violation, and a run with no failure passes; the obligation fires only where the flip formed, so a pass
/// without it does not count.
#[test]
fn the_fleet_judgment_keeps_an_unformed_premise_apart_from_the_violation() {
    let required = bit(Obligation::Contain);
    let ran = |failure: Option<Failure>, crossed: bool| Ran {
        report: Report {
            record: Vec::new(),
            turns: Vec::new(),
            turn_count: 0,
            end: End::Done,
            progress: 0,
            wall: std::time::Duration::ZERO,
            virtual_us: 0,
            skipped_us: 0,
        },
        draws: Rc::new(RefCell::new(Chooser::record(1, &[]))),
        failure,
        crossed,
    };
    let complete = |outcome, fired| Terminal::Complete {
        outcome,
        fired,
        required,
    };
    let violation = Failure::Violation(Obligation::Contain, DISPLACED_WITNESS);
    let violated = Some(Violated::Observed(violation.clone()));
    assert_eq!(
        judge(&ran(Some(violation), true)),
        (complete(Outcome::Violation, required), violated)
    );
    let unformed = Failure::Unsuccessful(hosts::FLIP_ACROSS);
    assert_eq!(
        judge(&ran(Some(unformed), false)),
        (complete(Outcome::Unsuccessful, 0), None)
    );
    let passed = judge(&ran(None, true));
    assert_eq!(passed, (complete(Outcome::Pass, required), None));
    assert!(passed.0.counts());
    let unfired = judge(&ran(None, false));
    assert_eq!(unfired, (complete(Outcome::Pass, 0), None));
    assert!(!unfired.0.counts());
}

/// Each profile's bundle replays from its tape: the replay feeds the fleet the root the tape holds and records
/// the original's digest, decision count and terminal. The tape holds the one decision, a fill of the root's
/// eight bytes.
#[test]
fn a_fleet_bundle_replays_from_the_root_its_tape_holds() {
    for profile in PROFILES.iter().map(|shape| shape.name) {
        let manifest = manifest(profile, 2);
        let closed = traced(admit(&manifest).unwrap(), Vec::new());
        let mut sink = Vec::new();
        assert_eq!(
            replay_recording(&closed.sink, &mut sink),
            Ok(Replayed::Reproduced),
            "{profile}"
        );
        let loaded = load(&closed.sink, manifest.capacity().records()).unwrap();
        let drawn = crate::sim::choice::draws(&loaded.tape).expect("a tape of whole draws");
        let fills: Vec<(usize, bool)> = (drawn.iter())
            .map(|draw| (draw.bytes.len(), draw.fill))
            .collect();
        assert_eq!(fills, [(8, true)], "{profile}");
    }
}

/// A report's credit maps to one ending. For the healthy profile a pass is no failure, the scenario's rule the
/// violation of Contain, and another failed rule, an inconclusive verdict or a missed witness unsuccessful under
/// its own text. For the control, a run whose plant took no effect is unsuccessful under the no-effect text
/// whatever its credit, a planted report that passes is unsuccessful under the unseen text, and a planted report
/// that fails the rule is the violation.
#[test]
fn a_fleet_report_s_credit_maps_to_one_ending() {
    use super::super::cluster::{NO_EFFECT, UNSEEN};
    let rule = || Verdict::Fail(hosts::DISPLACED_WITNESS, "shard 4".into());
    let other = "a shard reached neither a serving owner nor a blocker";
    let violation = Some(Failure::Violation(Obligation::Contain, DISPLACED_WITNESS));
    let unsuccessful = |text| Some(Failure::Unsuccessful(text));
    assert_eq!(ending(false, false, Verdict::Pass), None);
    assert_eq!(ending(false, false, rule()), violation);
    assert_eq!(
        ending(false, false, Verdict::Fail(other, "shard 4".into())),
        unsuccessful(other)
    );
    assert_eq!(
        ending(false, false, Verdict::Inconclusive(other)),
        unsuccessful(other)
    );
    assert_eq!(
        ending(false, false, Verdict::Unrun(hosts::FLIP_ACROSS)),
        unsuccessful(hosts::FLIP_ACROSS)
    );
    for credit in [Verdict::Pass, rule(), Verdict::Unrun(hosts::FLIP_ACROSS)] {
        assert_eq!(ending(true, false, credit), unsuccessful(NO_EFFECT));
    }
    assert_eq!(ending(true, true, Verdict::Pass), unsuccessful(UNSEEN));
    assert_eq!(ending(true, true, rule()), violation);
}

/// A run the fleet stopped before its report ends unsuccessful under the text of its stop: a wait that passed its
/// turn budget under [`STALLED`], which leaves the run's verdicts undecided, and a refusal of the run's shape
/// under [`STOPPED`]. The two texts differ, and each is shorter than the 41 bytes a summary prints of a witness,
/// so a sweep keys a stall apart from a refusal.
#[test]
fn a_fleet_stop_maps_to_the_text_of_its_cause() {
    let stall = fleet::Stopped::Stalled(fleet::Stall {
        identity: "0".repeat(16),
        shard: Some(4),
        waited: "the spare's owner serves",
        round: 22,
    });
    assert_eq!(stopped(&stall), (Failure::Unsuccessful(STALLED), 22));
    let refused = fleet::Stopped::Shape(fleet::bounds::Refused::Requests(0));
    assert_eq!(stopped(&refused), (Failure::Unsuccessful(STOPPED), 0));
    assert_ne!(STALLED, STOPPED);
    for text in [STALLED, STOPPED] {
        assert!(text.len() < 41, "{text}");
    }
}

/// A fleet run whose rounds pass the manifest's turn limit ends inconclusive at that limit, as a run of a turn
/// loop does: the bundle counts no turn past the limit and credits neither a pass nor a violation. Under the
/// sample manifest's limit the same root's run fits and passes.
#[test]
fn a_fleet_run_past_the_manifest_s_turn_limit_ends_inconclusive_at_the_limit() {
    let text = crate::sim::manifest_tests::sample(
        "fleet-standby-across-flip",
        &"a".repeat(64),
        "x86_64-linux",
    )
    .replace("turns = 20000", "turns = 1");
    let short = Manifest::parse(&text).unwrap();
    assert_eq!(short.count("turns"), 1);
    let (terminal, _, loaded) = ran(&short);
    let stopped = Terminal::Complete {
        outcome: Outcome::Inconclusive,
        fired: 0,
        required: bit(Obligation::Contain),
    };
    assert_eq!(terminal, stopped);
    assert_eq!((loaded.violation, loaded.work.turns), (None, 1));
    let (_, _, whole) = ran(&manifest("fleet-standby-across-flip", short.root));
    assert!(
        (2..=20_000).contains(&whole.work.turns),
        "{}",
        whole.work.turns
    );
}

/// The root a fleet bundle's tape holds is the root its fleet ran under: the draw's eight bytes read
/// little-endian, and a draw of zero reads root one. A tape with no decision holds no root, and a name outside
/// the fleet profiles has no report lines.
#[test]
fn a_fleet_bundle_s_tape_holds_the_root_its_fleet_ran_under() {
    for profile in PROFILES.iter().map(|shape| shape.name) {
        let (_, _, loaded) = ran(&manifest(profile, 2));
        let drawn = crate::sim::choice::draws(&loaded.tape).expect("a tape of whole draws");
        let bytes = <[u8; 8]>::try_from(drawn[0].bytes.as_slice()).expect("eight bytes");
        let root = recorded_root(&loaded.tape).expect("a root");
        assert_eq!(root, u64::from_le_bytes(bytes).max(1), "{profile}");
        // The same tape with its drawn bytes zeroed holds a draw of zero, which reads root one, and a tape of
        // two decisions holds no root.
        let at = (loaded.tape.windows(8)).position(|window| window == bytes);
        let at = at.expect("the draw's bytes");
        let mut zeroed = loaded.tape.clone();
        zeroed[at..at + 8].fill(0);
        assert_eq!(recorded_root(&zeroed), Some(1), "{profile}");
        let twice = [loaded.tape.clone(), loaded.tape.clone()].concat();
        assert_eq!(recorded_root(&twice), None, "{profile}");
        let text = format!("{:?}", Config::standby_across_flip(root));
        let config = (loaded.fields.iter())
            .find(|(field, _)| *field == crate::sim::trace::Field::Config)
            .expect("a Config field");
        assert!(
            String::from_utf8_lossy(&config.1).contains(&text),
            "{profile}"
        );
    }
    assert_eq!(configured([0; 8]).root, 1);
    assert_eq!(configured(7_u64.to_le_bytes()).root, 7);
    assert_eq!(recorded_root(&[]), None);
    assert_eq!(report_lines("upload", 1, 20_000), None);
}
