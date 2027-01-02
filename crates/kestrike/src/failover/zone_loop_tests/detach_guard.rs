//! `ZoneLoop::step` in `failover/zone_loop/actuate.rs` takes `&StandbyGate` and calls the reclaim step
//! `ZoneLoop::detach` of `failover/zone_loop/reclaim.rs`, a `pub(super)` function that calls `Attacher::detach`.
//! `Attacher::detach` takes a `Witness`.
//!
//! Under `crates/*/src`, the rule skips `tests.rs`, files ending in `_tests.rs`, and directories ending in `_tests`.
//! It counts a `detach` token immediately after `.` or `::` as a call.
//!
//! - Under `failover/zone_loop/`, every detach call must match a [`SITES`] entry by path, receiver, and enclosing
//!   function, with exactly one call per entry.
//! - The gated site's function has a parameter of type `&StandbyGate`, read as the tokens `:`, `&`, `StandbyGate`
//!   and then `,` or `)` in its signature, and the reclaim step's `fn detach` is `pub(super)`, visible to the zone
//!   loop module and its descendants.
//! - Outside `failover/zone_loop/`, the rule flags a source that holds a detach call and the name `Attacher`,
//!   `Witness` or a type that a non-test source implements `Attacher` for, `VolumeActions` among them. One source
//!   is admitted ([`FORWARD`]): the acting start of the reconciler service's lab build, whose effects are an
//!   `Attacher` that the start hands to the gated actuation. It holds one detach call, in the `detach` of that
//!   implementation, which hands its own attacher the witness the actuation gave it. A second call in that
//!   source, and the one call in another function of it, are flagged as every other source's.
//! - A file that a binary takes from outside the `src` trees by a followed `path` attribute
//!   (`clients_closed_tests::reached`) is read as a source outside `failover/zone_loop/`.
//!
//! A test process reads the workspace's sources once and tokenizes each judged source once: [`workspace`] and
//! [`lexed`] hold the results for both tests, and a planted case tokenizes its one planted text and judges it
//! beside the held tokens of every other source.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use crate::clients_closed_tests::{REACHED, reached, reached_outside, reaching};
use crate::oracle::guard_tests::{test_source, tokens, workspace};

/// A detach call the rule admits under `failover/zone_loop/`: its file relative to the workspace root, the token
/// before its `.`, the function whose body holds it, and whether that function takes `&StandbyGate`.
struct Site {
    path: &'static str,
    receiver: &'static str,
    within: &'static str,
    gated: bool,
}

const SITES: [Site; 4] = [
    Site {
        path: "crates/kestrike/src/failover/zone_loop/reclaim.rs",
        receiver: "effects",
        within: "detach",
        gated: false,
    },
    Site {
        path: "crates/kestrike/src/failover/zone_loop/reclaim.rs",
        receiver: "effects",
        within: "leftovers",
        gated: true,
    },
    Site {
        path: "crates/kestrike/src/failover/zone_loop/actuate.rs",
        receiver: "self",
        within: "step",
        gated: true,
    },
    Site {
        path: "crates/kestrike/src/failover/zone_loop/replace.rs",
        receiver: "effects",
        within: "promote",
        gated: true,
    },
];

const ZONE_LOOP: &str = "crates/kestrike/src/failover/zone_loop/";

/// The one detach call the rule admits outside `failover/zone_loop/`: the forwarding call of the effects that
/// the reconciler service's acting start hands the gated actuation, in their own `Attacher::detach`.
const FORWARD: Site = Site {
    path: "crates/kestrike-reconciler/src/act/lab.rs",
    receiver: "attacher",
    within: "detach",
    gated: false,
};

const RECLAIM: &str = "crates/kestrike/src/failover/zone_loop/reclaim.rs";

/// A judged source: its path relative to the workspace root and its tokens.
type Source<'a> = (&'a str, &'a [&'a str]);

/// Whether the rule reads the source at `path` holding `text`: a non-test source that holds `detach` or `Attacher`.
fn judged(path: &str, text: &str) -> bool {
    !test_source(path) && (text.contains("detach") || text.contains("Attacher"))
}

/// The judged sources of [`workspace`]. The first call of a test process tokenizes them, and every call returns
/// those tokens.
fn lexed() -> Vec<Source<'static>> {
    static LEXED: OnceLock<Vec<(&str, Vec<&str>)>> = OnceLock::new();
    let held = LEXED.get_or_init(|| {
        workspace()
            .iter()
            .filter(|(path, text)| judged(path, text))
            .map(|(path, text)| (path.as_str(), tokens(text)))
            .collect()
    });
    held.iter()
        .map(|(path, tokens)| (*path, tokens.as_slice()))
        .collect()
}

fn attachers<'a>(sources: &[Source<'a>]) -> BTreeSet<&'a str> {
    sources
        .iter()
        .flat_map(|(_, tokens)| tokens.windows(3))
        .filter(|window| window[0] == "Attacher" && window[1] == "for")
        .map(|window| window[2])
        .collect()
}

fn findings(sources: &[Source<'_>]) -> Vec<String> {
    let mut names = attachers(sources);
    names.extend(["Attacher", "Witness"]);
    let mut found = Vec::new();
    let mut matched = [0usize; SITES.len()];
    for (path, tokens) in sources {
        let calls = (1..tokens.len())
            .filter(|&at| tokens[at] == "detach" && matches!(tokens[at - 1], "." | "::"));
        if !path.starts_with(ZONE_LOOP) {
            let calls: Vec<usize> = calls.collect();
            let forwards = |call: usize| {
                let within = tokens[..call].iter().rposition(|&token| token == "fn");
                tokens[call - 1] == "."
                    && call >= 2
                    && tokens[call - 2] == FORWARD.receiver
                    && within.is_some_and(|at| tokens.get(at + 1) == Some(&FORWARD.within))
            };
            let admitted = *path == FORWARD.path && matches!(calls[..], [call] if forwards(call));
            if !calls.is_empty() && !admitted && tokens.iter().any(|token| names.contains(token)) {
                found.push(format!(
                    "{path} calls detach beside an Attacher name outside the gated actuation"
                ));
            }
            continue;
        }
        for call in calls {
            let within = tokens[..call].iter().rposition(|&token| token == "fn");
            let site = SITES.iter().position(|site| {
                site.path == *path
                    && tokens[call - 1] == "."
                    && call >= 2
                    && tokens[call - 2] == site.receiver
                    && within.is_some_and(|at| tokens.get(at + 1) == Some(&site.within))
            });
            let (Some(site), Some(within)) = (site, within) else {
                found.push(format!(
                    "{path} calls detach outside the gated actuation's sites"
                ));
                continue;
            };
            matched[site] += 1;
            let body = tokens[within..].iter().position(|&token| token == "{");
            let signature = &tokens[within..within + body.unwrap_or(0)];
            let gate = signature.windows(4).any(|window| {
                window[..3] == [":", "&", "StandbyGate"] && matches!(window[3], "," | ")")
            });
            if SITES[site].gated && !gate {
                found.push(format!(
                    "{path} fn {} takes no &StandbyGate parameter",
                    SITES[site].within
                ));
            }
        }
        let declared = tokens
            .windows(6)
            .any(|window| window == ["pub", "(", "super", ")", "fn", "detach"]);
        if *path == RECLAIM && !declared {
            found.push(format!("{path} declares no pub(super) fn detach"));
        }
    }
    for (site, count) in SITES.iter().zip(matched) {
        if count != 1 {
            found.push(format!(
                "{} holds {count} detach calls in fn {}, expected 1",
                site.path, site.within
            ));
        }
    }
    found.sort();
    found
}

/// The findings over the workspace's `src` trees and `outside`, the files that a binary takes from outside them.
fn checked(outside: &[(String, String)]) -> Vec<String> {
    let read = outside.iter().filter(|(path, text)| judged(path, text));
    let held: Vec<(&str, Vec<&str>)> = read
        .map(|(path, text)| (path.as_str(), tokens(text)))
        .collect();
    let mut tree = lexed();
    tree.extend(held.iter().map(|(path, tokens)| (*path, tokens.as_slice())));
    findings(&tree)
}

/// The findings over the workspace with the source at `path` holding `text`.
fn planted(path: &str, text: &str) -> Vec<String> {
    let plant = tokens(text);
    let mut tree = lexed();
    tree.retain(|(held, _)| *held != path);
    if judged(path, text) {
        tree.push((path, plant.as_slice()));
    }
    findings(&tree)
}

/// The findings over the workspace with the first `from` of the source at `path` replaced by `to`.
fn edited(path: &str, from: &str, to: &str) -> Vec<String> {
    let files = workspace();
    let text = &files.iter().find(|(held, _)| held == path).unwrap().1;
    assert!(text.contains(from), "{path} holds no {from:?}");
    planted(path, &text.replacen(from, to, 1))
}

/// The workspace check verifies both [`SITES`] under `failover/zone_loop/` and requires the derived `Attacher`
/// implementors to include `VolumeActions`.
#[test]
fn only_the_gated_actuation_calls_attacher_detach() {
    let _memory = crate::host::plan::tests::holding_mib(370);
    let files = workspace();
    let paths: BTreeSet<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
    assert!(paths.contains(RECLAIM));
    assert!(paths.contains("crates/kestrike-aws/src/ec2/actions.rs"));
    let sources = lexed();
    assert!(attachers(&sources).contains("VolumeActions"));
    assert_eq!(checked(reached()), Vec::<String>::new());
}

/// The test requires a distinct finding for each planted violation: a second detach call in the admitted source
/// of the reconciler service and its one call under another function's name, a detach call in another crate's source, a
/// detach call in a file that a binary takes from outside the `src` trees, which a rule that reads those trees
/// alone passes, a second call in the reclaim file, a `pub` reclaim step, a removed reclaim call, and an actuation
/// step whose gate parameter is `&()`, is `Option<StandbyGate>`, or is a generic type bounded by
/// `Into<StandbyGate>`. A planted call in a test source, a comment or a string literal yields no finding.
#[test]
fn each_planted_detach_outside_the_gated_actuation_fails_the_rule() {
    const ROGUE: &str = "crates/kestrike-aws/src/ec2/rogue.rs";
    const ACTUATE: &str = "crates/kestrike/src/failover/zone_loop/actuate.rs";
    const REPLACE: &str = "crates/kestrike/src/failover/zone_loop/replace.rs";
    const FORWARDS: &str = "        self.asked(witness.loss_fence(), pair, |attacher| {";
    let forward = FORWARD.path;
    let cases = [
        (
            edited(
                forward,
                FORWARDS,
                "        let _ = self.attacher.detach(witness);\n        self.asked(witness.loss_fence(), pair, |attacher| {",
            ),
            format!("{forward} calls detach beside an Attacher name outside the gated actuation"),
        ),
        (
            edited(
                forward,
                "    fn detach(&mut self, witness: Witness<'_>) -> DetachReply {",
                "    fn detached(&mut self, witness: Witness<'_>) -> DetachReply {",
            ),
            format!("{forward} calls detach beside an Attacher name outside the gated actuation"),
        ),
        (
            planted(
                ROGUE,
                "use kestrike::failover::zone_loop::sources::{Attacher, Witness};\n\
                 pub fn rogue(a: &mut impl Attacher, w: Witness<'_>) { a.detach(w); }",
            ),
            format!("{ROGUE} calls detach beside an Attacher name outside the gated actuation"),
        ),
        (
            planted(
                ROGUE,
                "use kestrike::failover::zone_loop::sources::*;\n\
                 pub fn rogue<W: Wire>(a: &mut super::VolumeActions<W>, w: Detached) {\n\
                 let _ = VolumeActions::detach(a, w);\n}",
            ),
            format!("{ROGUE} calls detach beside an Attacher name outside the gated actuation"),
        ),
        (
            checked(&reached_outside(&reaching(
                "fn rogue(a: &mut impl Attacher, w: Witness<'_>) { a.detach(w); }",
            ))),
            format!("{REACHED} calls detach beside an Attacher name outside the gated actuation"),
        ),
        (
            edited(
                RECLAIM,
                "    pub(super) fn release_attach(",
                "    fn rogue(effects: &mut impl Attacher, w: Witness<'_>) { effects.detach(w); }\n\n    \
                 pub(super) fn release_attach(",
            ),
            format!("{RECLAIM} calls detach outside the gated actuation's sites"),
        ),
        (
            edited(RECLAIM, "pub(super) fn detach(", "pub fn detach("),
            format!("{RECLAIM} declares no pub(super) fn detach"),
        ),
        (
            edited(RECLAIM, "effects.detach(witness)", "DetachReply::Unknown"),
            format!("{RECLAIM} holds 0 detach calls in fn detach, expected 1"),
        ),
        (
            edited(
                ACTUATE,
                "fn step(\n        &mut self,\n        gate: &StandbyGate,",
                "fn step(\n        &mut self,\n        gate: &(),",
            ),
            format!("{ACTUATE} fn step takes no &StandbyGate parameter"),
        ),
        (
            edited(
                ACTUATE,
                "fn step(\n        &mut self,\n        gate: &StandbyGate,",
                "fn step(\n        &mut self,\n        gate: Option<StandbyGate>,",
            ),
            format!("{ACTUATE} fn step takes no &StandbyGate parameter"),
        ),
        (
            edited(
                ACTUATE,
                "fn step(\n        &mut self,\n        gate: &StandbyGate,",
                "fn step<G: Into<StandbyGate>>(\n        &mut self,\n        gate: G,",
            ),
            format!("{ACTUATE} fn step takes no &StandbyGate parameter"),
        ),
        (
            edited(
                REPLACE,
                "fn promote(\n        &mut self,\n        gate: &StandbyGate,",
                "fn promote(\n        &mut self,\n        gate: &(),",
            ),
            format!("{REPLACE} fn promote takes no &StandbyGate parameter"),
        ),
        (
            edited(
                REPLACE,
                "effects.detach(Witness::Displaced(bound))",
                "DetachReply::Unknown",
            ),
            format!("{REPLACE} holds 0 detach calls in fn promote, expected 1"),
        ),
        (
            edited(
                REPLACE,
                "    fn promote(",
                "    fn fence_detach(effects: &mut impl Attacher, w: Witness<'_>) { effects.detach(w); }\n\n    fn promote(",
            ),
            format!("{REPLACE} calls detach outside the gated actuation's sites"),
        ),
    ];
    for (found, finding) in cases {
        assert_eq!(found, std::slice::from_ref(&finding), "{finding}");
    }
    for (path, text) in [
        (
            "crates/kestrike-aws/src/ec2/rogue_tests.rs",
            "use kestrike::failover::zone_loop::sources::Attacher;\n\
             fn rogue(a: &mut impl Attacher) { a.detach(w); }",
        ),
        (
            ROGUE,
            "// Attacher: a.detach(w)\npub const NOTE: &str = \"Witness a.detach(w)\";",
        ),
    ] {
        assert_eq!(planted(path, text), Vec::<String>::new(), "{path}");
    }
}
