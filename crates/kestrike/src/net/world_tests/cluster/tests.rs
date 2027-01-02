//! Cluster runs: multi-owner generated workloads on one retained world,
//! their controls, their topology draws and their replay.

use crate::sim::manifest::Manifest;
use crate::sim::trace::{Outcome, Terminal, load};
use crate::sim::turn::World;

use super::super::bundle::{admit, observed, run_into, traced, unsuccessful_rule};
use super::super::narrate::rules::cataloged;
use super::super::replay::{Replayed, replay_recording};
use super::{
    CLIENTS, Checker, Judged, KeyState, PROFILES, Plant, Reached, Shape, Topology, content,
    decoded, run, shape,
};
use crate::net::audit::{Class, Verdict};
use crate::net::fetch::Outcome as Fetched;
use crate::net::frame::Status;
use crate::net::observe::FirstFailure;
use crate::net::upload::UploadOutcome;
use crate::oracle::{Obligation, RuleText};
use crate::storage::{AllocationId, SlotIndex};

fn manifest(profile: &str, root: u64) -> Manifest {
    let text = crate::sim::manifest_tests::sample(profile, &"a".repeat(64), "x86_64-linux")
        .replace("root = 3", &format!("root = {root}"));
    Manifest::parse(&text).unwrap()
}

/// A checker over `owners` owners and `keys` keys with no upload recorded.
pub(super) fn checker(owners: u8, keys: usize) -> Checker {
    Checker {
        owners,
        keys: vec![
            KeyState {
                next: Some(0),
                ..KeyState::default()
            };
            keys
        ],
        served: [0; CLIENTS].map(|_| vec![false; usize::from(owners)]),
        reached: Reached::default(),
        last: None,
        missed: None,
        first: FirstFailure::default(),
        raised: std::cell::Cell::new(None),
        carried: 0,
        windows: 0,
        planted: false,
        leaked: None,
        acted: false,
        order: super::order::Order::new(super::Plant::None, 0),
    }
}

/// A checker over two owners and two keys with no upload recorded.
pub(super) fn fresh() -> Checker {
    checker(2, 2)
}

/// A cluster world of `shape` over `topology` and `cells`, judged by
/// `checker`, at `phase` with nothing yet run.
fn world<'c>(
    shape: &'static Shape,
    topology: Topology,
    cells: Vec<Box<dyn super::Cell + 'c>>,
    checker: Checker,
    phase: super::Phase,
) -> super::Cluster<'c> {
    super::Cluster {
        shape,
        topology,
        conserved: vec![0; cells.len()],
        cells,
        clients: Box::new(()),
        key_function: crate::net::driver::key_number,
        checker,
        phase,
        progress: 0,
        acts: Vec::new(),
        failure_emitted: false,
        boundaries: 0,
        draw_refusal: None,
        puts: 0,
        stalled: false,
        opened: true,
        now: 0,
        window_events: Vec::new(),
        marks: super::Marks::default(),
        corrupted: false,
        rested_us: 0,
        resume_at: 0,
        clear_at: None,
        failing: None,
    }
}

/// Generated GET `client`'s read of `key` at its contract owner, issued at
/// `floor`, as that owner's reply decided it.
fn get(client: usize, key: u8, floor: u32) -> Judged {
    Judged {
        client,
        owner: Some(key % 2),
        key,
        floor,
        probe: false,
        endpoint: Some(u32::from(key % 2)),
    }
}

/// Records and publishes an upload of `key` of `len` bytes at its contract
/// owner; returns its version.
pub(super) fn published(checker: &mut Checker, key: u8, len: u32) -> u32 {
    let version = checker.next_version(key).unwrap();
    checker.invoked(key, key % 2, len);
    checker.published(key, version, false);
    version
}

/// Turn limits that let every drawn topology finish, four owners included;
/// the sample manifest's `same_time` of 400 stops some four-owner draws.
pub(super) const RAISED: crate::sim::turn::Limits = crate::sim::turn::Limits {
    total: 200_000,
    same_time: 4_000,
    no_progress: 50_000,
};

/// `manifest` with the [`RAISED`] turn limits.
fn raised(manifest: Manifest) -> Manifest {
    manifest
        .with("turns", RAISED.total)
        .with("same_time", RAISED.same_time)
        .with("no_progress", RAISED.no_progress)
}

/// `shape`'s profile at `root`.
pub(super) fn profile_at(shape: &'static Shape, root: u64) -> crate::sim::action::Profile {
    crate::sim::action::Profile {
        name: shape.name,
        declared: super::DECLARED.to_vec(),
        root,
    }
}

/// The draws of `shape`'s run at `root` past its topology and setup
/// draws, with the topology and every partition's setup.
pub(super) fn drawn_at(
    shape: &'static Shape,
    root: u64,
) -> (crate::net::link::Draws, Topology, Vec<super::Setup>) {
    let profile = profile_at(shape, root);
    let draws = std::rc::Rc::new(std::cell::RefCell::new(profile.recorder(&super::sites())));
    let (topology, setups) = super::drawn_setup(&draws, shape).unwrap();
    (draws, topology, setups)
}

/// Runs `shape` from `root` directly within `total` turns and the raised
/// same-time and no-progress limits, through `hook`.
fn run_for(
    shape: &'static Shape,
    root: u64,
    total: u64,
    hook: &mut impl crate::sim::turn::Hook,
) -> super::Ran {
    let profile = profile_at(shape, root);
    let chooser = profile.recorder(&super::sites());
    let limits = crate::sim::turn::Limits { total, ..RAISED };
    run(
        chooser,
        &profile,
        shape,
        (limits, 4096, crate::net::link::UNBOUNDED),
        hook,
    )
}

/// Runs `shape` from `root` directly within the [`RAISED`] limits.
fn run_root(shape: &'static Shape, root: u64) -> super::Ran {
    run_for(shape, root, RAISED.total, &mut ())
}

/// The outcome of the terminal that a cluster bundle's judge gives `ran`,
/// or `None` where the judge ends the run as infrastructure. A case that
/// selects a run by its end, or holds a run to its end, reads this beside
/// the run's first failure: the judge ends a run with a defect as
/// infrastructure whatever failure it recorded, and a run with a failed
/// audit as a violation though its first failure names none.
fn ended_as(ran: &super::Ran) -> Option<Outcome> {
    match ran.judged() {
        Terminal::Complete { outcome, .. } => Some(outcome),
        Terminal::Infrastructure(_) => None,
    }
}

/// `first_root` returns the smallest root in `1..=last` for which `holds`
/// yields `Some(value)`, paired with `value`. It panics with a message
/// containing `premise` when the search exhausts `1..=last`.
pub(super) fn first_root<T>(
    last: u64,
    premise: &str,
    mut holds: impl FnMut(u64) -> Option<T>,
) -> (u64, T) {
    (1..=last)
        .find_map(|root| holds(root).map(|value| (root, value)))
        .unwrap_or_else(|| panic!("the premise: no root from 1 to {last} {premise}"))
}

fn unbroken(
    shape: &'static Shape,
    root: u64,
    hook: &mut impl crate::sim::turn::Hook,
) -> super::Ran {
    let ran = run_for(shape, root, RAISED.total, hook);
    let short = super::short_of(&shape.minima, &ran.reached).map(super::Failure::Unsuccessful);
    assert!(
        ran.failure.is_none() || ran.failure == short,
        "{} root {root}, which a search passes over, fails a check: {:?}",
        shape.name,
        ran.failure
    );
    ran
}

/// Runs `shape` from `root` directly and returns what it reached, its
/// first failure, its topology and whether it ended done.
fn ran(shape: &'static Shape, root: u64) -> (Reached, Option<super::Failure>, Topology, bool) {
    let ran = run_root(shape, root);
    let done = ran.report.end == crate::sim::turn::End::Done;
    (
        ran.reached,
        ran.failure,
        ran.topology.expect("the root drew a topology"),
        done,
    )
}

/// An object's bytes name its key, version and owner, and bytes changed in
/// any position decode to nothing.
#[test]
fn objects_name_their_key_version_and_owner() {
    let bytes = content(3, 7, 1, 2000);
    assert_eq!(decoded(&bytes), Some((3, 1, 7)));
    for at in [0, 3, 1999] {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        assert_eq!(decoded(&changed), None, "byte {at}");
    }
}

/// The broad profile on one retained world: several owners, faults
/// delivered, a logical client reading across owners, every healthy phase's
/// probes passing, and the bundle counting as a pass; a passing run
/// that collects a failed upload outcome stays within `upload_attempts`
/// and counts by its own terminal, as a bundle judges it. The record of
/// the catalog names the two roots that the scans find, so the case holds
/// each scan's result to that number: a change that loses a premise at
/// the named root fails here and does not pass on another.
#[test]
fn a_broad_cluster_run_crosses_owners_and_heals_on_one_world() {
    let broad = shape("cluster-broad").unwrap();
    let (root, run) = first_root(
        40,
        "passes, reads across owners under delivered faults, invalidates and cancels",
        |root| {
            let run = unbroken(broad, root, &mut ());
            let reached = &run.reached;
            let exercised = reached.cross > 0
                && reached.faults > 0
                && reached.hits > 0
                && reached.invalidated > 0
                && reached.cancelled > 0;
            (run.failure.is_none() && exercised).then_some(run)
        },
    );
    assert_eq!(
        root, 2,
        "the root the catalog's record names for the broad run"
    );
    let (reached, topology) = (run.reached, run.topology);
    assert_eq!(run.report.end, crate::sim::turn::End::Done, "{reached:?}");
    let topology = topology.expect("the root drew a topology");
    assert!(topology.owners >= 2);
    assert_eq!(
        reached.healthy, 3,
        "every healthy phase ran on the same world"
    );
    assert!(run.puts <= broad.upload_attempts());
    let (failing, run) = first_root(40, "passes and collects a failed upload outcome", |root| {
        let mut failed = FailedUploads(0);
        let run = unbroken(broad, root, &mut failed);
        (run.failure.is_none() && failed.0 > 0).then_some(run)
    });
    assert_eq!(
        failing, 4,
        "the root the catalog's record names for a collected failed upload"
    );
    assert_eq!(run.report.end, crate::sim::turn::End::Done);
    assert!(run.puts <= broad.upload_attempts());
    assert!(
        run.judged().counts(),
        "the run that collects a failed upload outcome counts: {:?}",
        run.judged()
    );
    let manifest = raised(manifest("cluster-broad", root));
    let closed = traced(admit(&manifest).unwrap(), Vec::new());
    let loaded = load(&closed.sink, manifest.capacity().records()).unwrap();
    assert!(loaded.terminal.counts(), "{:?}", loaded.terminal);
    assert!(loaded.work.turns > 0, "{:?}", loaded.work);
    let seen = observed(&loaded.events);
    let composed = seen.composed.unwrap();
    assert_eq!(composed.owners, u16::from(topology.owners));
    assert_eq!(composed.clients, CLIENTS as u16);
    assert!(seen.faults > 0 && seen.operations > 0);
    let (drawn, counts) = seen.coverage.unwrap();
    assert_eq!(drawn, topology);
    assert_eq!(
        counts.map(u64::from),
        reached.counts(),
        "the bundle records what the run reached"
    );
}

/// Each stored plant applies to the checkout under test or stands applied
/// in it, so a reader can plant it, and the plants' directory holds the
/// table's patches and no other file. The table stands inside the case: it
/// names cases, and a test target that drops a case holds no item of its
/// name.
#[test]
fn each_stored_plant_applies_to_the_checkout_and_has_its_row() {
    /// The stored plants of the cluster world, each beside the case of this
    /// target that reads it red: a patch under `tests/plants` of the crate,
    /// which `git apply` takes from the checkout's top. To read a plant
    /// red, apply its patch with `git apply` from the checkout's top, run
    /// the case its row names, read that case fail, and take the patch out
    /// with `git apply -R`. No lane applies a plant of this table, so the
    /// plant runner and the score do not count it, and its red reading is
    /// repeated by hand.
    ///
    /// `i7-router-next-slot.patch` plants a router in `Driver::submit` that
    /// takes the slot after the one the key function names for a key whose
    /// first byte is the key number's base, so the operations of key number
    /// 0 leave for the next slot's owner: the plant narrows the router's
    /// condition that a key's operations go to its slot's endpoints alone.
    const PLANTS: [(&str, fn()); 1] = [(
        "i7-router-next-slot.patch",
        a_broad_cluster_run_crosses_owners_and_heals_on_one_world,
    )];
    let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let plants = crate_dir.join("tests/plants");
    let top = std::fs::canonicalize(crate_dir.join("../..")).expect("the checkout's top");
    // A copy of the checkout below another repository's top is read as a top of its own.
    let above = top.parent().expect("a directory above the checkout");
    for (patch, _) in PLANTS {
        let applies = |reversed: Option<&str>| {
            let mut apply = std::process::Command::new("git");
            apply
                .args(["apply", "--check"])
                .args(reversed)
                .arg(plants.join(patch))
                .current_dir(&top)
                .env("GIT_CEILING_DIRECTORIES", above);
            let output = crate::bind::fixture::output_quiet(&mut apply).expect("git starts");
            output.status.success()
        };
        assert!(
            applies(None) || applies(Some("-R")),
            "{patch} does not apply"
        );
    }
    let stored = std::fs::read_dir(&plants).expect("the plants' directory");
    let name = |entry: std::io::Result<std::fs::DirEntry>| entry.expect("an entry").file_name();
    let mut stored: Vec<_> = stored.map(name).collect();
    stored.sort();
    let mut named = PLANTS.map(|(patch, _)| std::ffi::OsString::from(patch));
    named.sort();
    assert_eq!(stored, named);
}

/// The pressure profile publishes more objects than its owners hold, so
/// storage reuses slots, its healthy phases still pass with uploads within
/// the declared `upload_attempts`, and the bundle counts.
#[test]
fn a_pressure_run_reuses_storage_and_heals() {
    let pressure = shape("cluster-pressure").unwrap();
    let run = run_root(pressure, 12);
    assert!(run.puts <= pressure.upload_attempts());
    let (reached, failure, done) = (
        run.reached,
        run.failure,
        run.report.end == crate::sim::turn::End::Done,
    );
    assert_eq!(failure, None, "{reached:?}");
    assert!(done);
    assert!(reached.reused > 0, "{reached:?}");
    assert_eq!(reached.healthy, 2);
    let manifest = raised(manifest("cluster-pressure", 12));
    let closed = traced(admit(&manifest).unwrap(), Vec::new());
    assert!(closed.terminal.counts(), "{:?}", closed.terminal);
}

/// With two or three owners, every partition in the extent profile uses the
/// `ebs` attach shape. The record of the catalog names the two roots that
/// the scan finds, the lowest that draw two owners and three, and the case
/// holds each to that number.
#[test]
fn an_extent_run_publishes_and_reads_whole_extents_on_the_ebs_shape_and_heals() {
    let extent = shape("cluster-extent").unwrap();
    assert_eq!(extent.sizes, [crate::storage::EXTENT_PAYLOAD as u32]);
    let least = |profile, key| {
        let held = super::super::bundle::held_by(profile).unwrap();
        held.iter().find(|held| held.0 == key).map(|held| held.1)
    };
    assert_eq!(least(extent.name, "source_bytes"), Some(262_144));
    for profile in &PROFILES {
        let depth = if profile.name == extent.name { 16 } else { 8 };
        let held = least(profile.name, "disk_depth");
        assert_eq!(held, Some(depth), "{}", profile.name);
    }
    for (owners, named) in [(2, 2), (3, 1)] {
        let (root, ()) = first_root(40, "draws the count of owners", |root| {
            (drawn_at(extent, root).1.owners == owners).then_some(())
        });
        assert_eq!(
            root, named,
            "the root the catalog's record names for {owners} owners"
        );
        let run = healed_run(extent, root);
        assert_eq!(run.topology.map(|drawn| drawn.owners), Some(owners));
        assert!(run.puts <= extent.upload_attempts(), "root {root}");
        let manifest = raised(manifest("cluster-extent", root));
        let closed = traced(admit(&manifest).unwrap(), Vec::new());
        assert!(closed.terminal.counts(), "{:?}", closed.terminal);
    }
}

/// The swarm profile at three pinned roots, through the admission of its
/// manifest: one owner on quiet links, two owners on faulted links and
/// four owners. Each run has the owner and key counts of the member its
/// root selects, heals every phase of that member, and counts as a pass.
#[test]
fn swarm_roots_run_the_members_they_select_to_a_counted_pass() {
    for (root, owners, quiet) in [(9, 1, true), (8, 2, false), (17, 4, false)] {
        let member = super::swarm::member(root);
        assert_eq!(member.owners, (owners, owners), "root {root}");
        assert_eq!(
            member.faults == super::link_faults(0, 0, 0, 0),
            quiet,
            "root {root}"
        );
        let manifest = manifest(super::swarm::NAME, root);
        let closed = traced(admit(&manifest).unwrap(), Vec::new());
        assert!(
            closed.terminal.counts(),
            "root {root}: {:?}",
            closed.terminal
        );
        let loaded = load(&closed.sink, manifest.capacity().records()).unwrap();
        let (drawn, counts) = observed(&loaded.events).coverage.unwrap();
        assert_eq!(
            (drawn.owners, drawn.keys),
            (member.owners.0, member.keys.0),
            "root {root}"
        );
        let [.., healthy, _] = counts;
        assert_eq!(healthy, member.phases, "root {root}");
    }
}

/// The two wrong-owner controls and the stale-read control fail the
/// cluster checker's named checks. A wrong-owner control plants through
/// the key function the drivers are given, which sends key 0's operations
/// to the next owner. The case runs each control's roots in their order
/// and selects a run by the end that a bundle's judge gives it: the first
/// root whose run ends as a violation. Of that run it asks the first
/// failure, which is the named rule's violation of the history, and, for
/// a wrong-owner control, the comparison of the routing rule that raised
/// it. A scan that read a run's first failure alone would take a root
/// that recorded the violation and then ended in a defect, which the
/// judge ends as infrastructure, and would pass over a root whose audit
/// failed with no failure of the checker. A root where the plant did what
/// a rule forbids and no check failed ends the case by its name: the scan
/// passes over no miss of the judge for a later root. Of the rule's two
/// comparisons, the owner an upload was sent to against the contract's
/// owner stands first where a publication is collected and where a
/// complete read is judged, and the endpoint a terminal names against
/// that owner second, and the checker keeps which of them raised a run's
/// first failure. At a wrong-owner control's first violating root it is
/// the recorded owner: every upload of key 0, a generated one and a
/// healthy phase's probe's alike, records the owner the drivers send it
/// to, which the contract does not name. A checker that held a
/// publication to its terminal's endpoint alone, or a probe whose upload
/// recorded the probed owner, would raise the violation on the endpoint.
/// A later root whose run ends as a violation is asked for the recorded
/// owner only where its first failure is the routing rule's at a
/// publication: a get sent off its route can expose bytes ahead of the
/// upload's collected outcome, and the run's first failure is then
/// another rule's, which is no fault of the judge. The case holds nothing
/// of the turn at which a violation fell. Other cases hold the second
/// comparison apart: a publication and an acknowledged invalidate fail
/// the rule by the endpoint their terminal names, and
/// `a_read_another_owner_served_fails_the_routing_rule_by_its_deciding_endpoint`
/// holds the rule for a read whose upload names the contract's owner.
#[test]
fn wrong_owner_and_stale_read_controls_fail_their_checks() {
    const ROUTING: &str = "a key was served from an owner its routing contract does not name";
    let recorded = Some(super::Comparison::Recorded);
    for (name, rule, roots, compared) in [
        ("cluster-wrong-owner", ROUTING, 1..=8, recorded),
        ("cluster-swarm-wrong-owner", ROUTING, 1..=24, recorded),
        (
            "cluster-stale-read",
            "a GET returned a version older than one collected or removed before it",
            1..=8,
            None,
        ),
    ] {
        let violation = super::Failure::Violation(Obligation::History, cataloged(rule));
        let mut first = None;
        for root in roots {
            let shape = super::shape_at(name, root).expect("a cluster control");
            assert_ne!(shape.plant, Plant::None);
            let ran = run_root(shape, root);
            assert_ne!(
                ran.failure,
                Some(super::Failure::Unsuccessful(super::UNSEEN)),
                "{name} root {root}: the plant acted and no check caught it"
            );
            let end = ended_as(&ran);
            assert!(
                end.is_some(),
                "{name} root {root}: the run ended as infrastructure: {:?}",
                ran.judged()
            );
            if end != Some(Outcome::Violation) {
                continue;
            }
            let comparison = ran.raised.map(|(comparison, _)| comparison);
            if first.is_none() {
                assert_eq!(
                    (ran.failure.as_ref(), comparison),
                    (Some(&violation), compared),
                    "{name} root {root}: the first root whose run ends as a violation, its first failure and the comparison of the routing rule that raised it"
                );
                first = Some(root);
                if compared.is_none() {
                    break;
                }
            } else if ran.failure.as_ref() == Some(&violation)
                && matches!(ran.raised, Some((_, super::Judgment::Publication)))
            {
                assert_eq!(
                    comparison, compared,
                    "{name} root {root}: a later root whose first failure is a publication off its route"
                );
            }
        }
        assert!(
            first.is_some(),
            "{name}: no root of its range ends as a violation"
        );
    }
}

/// One owner's run is no cluster: no client reads from two owners, so a
/// profile requiring cross-owner reads ends unsuccessful.
#[test]
fn a_single_owner_world_earns_no_cross_owner_coverage() {
    static SINGLE: Shape = Shape {
        name: "cluster-broad",
        owners: (1, 1),
        minima: super::Minima {
            cross: 1,
            ..super::NO_MINIMA
        },
        ..PROFILES[0]
    };
    let (reached, failure, topology, _) = ran(&SINGLE, 7);
    assert_eq!(topology.owners, 1);
    assert_eq!(reached.cross, 0);
    assert_eq!(
        failure,
        Some(super::Failure::Unsuccessful(
            "no logical client read from two owners"
        ))
    );
}

/// Every profile's ranges stay inside the cluster's bounds, and its names
/// are unique and listed.
#[test]
fn every_profile_fits_the_cluster_bounds() {
    for shape in &PROFILES {
        assert!(1 <= shape.owners.0 && shape.owners.0 <= shape.owners.1);
        assert!(shape.keys.0 <= shape.keys.1, "{}", shape.name);
        assert!(
            shape.owners.1 <= shape.keys.1,
            "{}: raising the key count to the owner count stays in range",
            shape.name
        );
        assert!(
            shape.minima.healthy <= u64::from(shape.phases),
            "{}",
            shape.name
        );
        assert!(shape.owners.1 <= super::MAX_OWNERS && shape.keys.1 <= super::MAX_KEYS);
        assert!(!shape.sizes.is_empty() && shape.concurrency > 0 && shape.hot > 0);
        assert!(super::super::catalog::listed(shape.name), "{}", shape.name);
    }
    let names: std::collections::BTreeSet<_> = PROFILES.iter().map(|shape| shape.name).collect();
    assert_eq!(names.len(), PROFILES.len(), "names are unique");
}

/// Roots vary the drawn topology inside the profile's ranges.
#[test]
fn roots_vary_the_topology_inside_its_ranges() {
    let shape = shape("cluster-broad").unwrap();
    let topologies: std::collections::BTreeSet<(u8, u8)> = (1..=12)
        .map(|root| {
            let (_, topology, _) = drawn_at(shape, root);
            assert!((2..=4).contains(&topology.owners));
            assert!((topology.owners.max(3)..=6).contains(&topology.keys));
            assert!(topology.hot < topology.keys);
            (topology.owners, topology.keys)
        })
        .collect();
    assert!(topologies.len() > 1, "{topologies:?}");
}

/// A recorded cluster bundle replays in this process to its digest and
/// passing terminal.
#[test]
fn a_cluster_bundle_replays_to_its_digest() {
    replays_to_its_digest(admit(&passing_broad()).unwrap());
}

fn passing_broad() -> Manifest {
    let passes = |root| {
        let manifest = manifest("cluster-broad", root);
        let closed = traced(admit(&manifest).unwrap(), Vec::new());
        closed.terminal.counts().then_some(manifest)
    };
    first_root(40, "records a passing broad run", passes).1
}

/// Records the run `admitted` names, requires its recording to replay in
/// this process to the recorded digest and a passing terminal, and
/// returns the loaded replay.
fn replays_to_its_digest(
    admitted: super::super::bundle::Admitted<'_>,
) -> crate::sim::trace::Loaded {
    let closed = traced(admitted, Vec::new());
    let mut again = Vec::new();
    assert!(matches!(
        replay_recording(&closed.sink, &mut again),
        Ok(Replayed::Reproduced)
    ));
    let loaded = load(&again, u64::MAX).unwrap();
    assert_eq!(loaded.digest, closed.digest);
    assert!(matches!(
        loaded.terminal,
        Terminal::Complete {
            outcome: Outcome::Pass,
            ..
        }
    ));
    loaded
}

/// The failure a control run's check recorded; `None` for a run whose
/// plant took no effect or met no check, which a search over roots passes
/// by.
fn checked(failure: Option<super::Failure>) -> Option<super::Failure> {
    failure.filter(|failure| {
        !matches!(
            failure,
            super::Failure::Unsuccessful(super::UNSEEN | super::NO_EFFECT)
        )
    })
}

/// Runs `shape` from `root` to its end and returns the whole run.
fn whole(shape: &'static Shape, root: u64) -> super::Ran {
    run_for(shape, root, u64::MAX, &mut ())
}

/// Two virtual years on one retained world: 731 daily fault phases, each
/// followed by a healed phase, the world resting idle between them. Every
/// minimum is met while the checker's carried history, the registry, the
/// outstanding GETs and the links' kept audit records stay bounded, the
/// audits pass and the run counts, and the 730 days of rest are reported
/// apart from the phase time. The 24 windows of 30 phases and the final
/// window of the last 11 all cut and pass, each in its last fault phase,
/// and a GET is outstanding at the final cut.
#[test]
fn two_virtual_years_stay_bounded_on_one_world() {
    let shape = shape("cluster-long").unwrap();
    let mut cuts = Cuts(Vec::new());
    let ran = run_for(shape, 1, u64::MAX, &mut cuts);
    assert_eq!(ran.failure, None, "{:?}", ran.reached);
    assert_eq!(ran.report.end, crate::sim::turn::End::Done);
    assert_eq!(ran.audit, super::Verdict::Pass);
    assert!(ran.judged().counts(), "{:?}", ran.judged());
    const YEARS: u64 = 2 * 365 * super::DAY_US;
    assert!(ran.report.skipped_us > YEARS, "{}", ran.report.skipped_us);
    assert_eq!(ran.rested_us, 730 * super::DAY_US);
    let active = ran.report.skipped_us - ran.rested_us;
    assert!(active > 0 && ran.rested_us > active, "{active}");
    assert!(super::short_of(&shape.minima, &ran.reached).is_none());
    assert_eq!(ran.reached.healthy, 731);
    assert_eq!(ran.windows, 25);
    let cut_at: Vec<(bool, u32)> = (1..=24)
        .map(|n| (true, 30 * n - 1))
        .chain([(true, 730)])
        .collect();
    assert_eq!(cuts.healed(), cut_at);
    assert!(cuts.final_outstanding() > 0, "{:?}", cuts.0.last());
    assert!(ran.report.turns.is_empty() && ran.report.turn_count > 4_096);
    assert!(ran.marks.carried < 400, "{:?}", ran.marks);
    assert!(ran.marks.registry < 128, "{:?}", ran.marks);
    assert!(
        ran.marks.outstanding <= 16 && ran.marks.kept < 64,
        "{:?}",
        ran.marks
    );
}

/// Asserts that `cut`, a run whose window cuts compact, judges as `whole`,
/// the same shape's run without compaction, from `root`: the same counts,
/// failure, audit verdict, judgment, windows and turns, and both runs end
/// `Done`.
fn agrees(cut: &super::Ran, whole: &super::Ran, root: u64) {
    assert_eq!(cut.reached, whole.reached, "root {root}");
    assert_eq!(cut.failure, whole.failure, "root {root}");
    assert_eq!(cut.audit, whole.audit, "root {root}");
    assert_eq!(cut.judged(), whole.judged(), "root {root}");
    assert_eq!(cut.windows, whole.windows, "root {root}");
    assert_eq!(
        cut.report.turn_count, whole.report.turn_count,
        "root {root}"
    );
    assert_eq!(cut.report.end, whole.report.end, "root {root}");
    assert_eq!(cut.report.end, crate::sim::turn::End::Done, "root {root}");
}

/// The number of keys in `ran`'s drawn topology.
fn keys(ran: &super::Ran) -> usize {
    usize::from(ran.topology.expect("a drawn topology").keys)
}

/// Window cuts that retire discharged history judge as the whole history
/// does: one shape with and without compaction reaches the same counts,
/// failure, audit verdict, terminal, windows and turns, while compaction
/// carries less.
#[test]
fn segmented_and_whole_history_checks_agree() {
    static SEGMENTED: Shape = Shape {
        name: "cluster-broad",
        phases: 40,
        window: 4,
        gap_us: super::DAY_US,
        minima: super::NO_MINIMA,
        ..PROFILES[0]
    };
    static WHOLE: Shape = Shape {
        compact: false,
        ..SEGMENTED
    };
    for root in [3, 7] {
        let (segmented, whole) = (whole(&SEGMENTED, root), whole(&WHOLE, root));
        agrees(&segmented, &whole, root);
        assert_eq!(
            segmented.windows,
            SEGMENTED.phases.div_ceil(SEGMENTED.window)
        );
        assert!(
            segmented.marks.carried < whole.marks.carried,
            "{:?} {:?}",
            segmented.marks,
            whole.marks
        );
    }
}

/// A phase count the window does not divide ends in a shorter final window
/// that cuts and passes as every full window does. Under each root the
/// ten-phase run with compaction judges as the run without it, its three
/// passing cuts land in fault phases 4, 8 and 10, a GET is outstanding at
/// the final cut, and its first two cuts match the eight-phase run's, so
/// that run ends where the final window begins. Each run retains one entry
/// per drawn key. At the end each key's floor and next version equal the
/// whole history's, its retired cut lies at or below its floor, and it
/// carries exactly the whole history's versions at or above that cut; some
/// key's cut lies past the eight-phase run's, so the final window retired
/// history.
#[test]
fn a_final_partial_window_retires_as_the_whole_history_judges() {
    static TAILED: Shape = Shape {
        name: "cluster-broad",
        phases: 10,
        window: 4,
        gap_us: super::DAY_US,
        minima: super::NO_MINIMA,
        ..PROFILES[0]
    };
    static UNTAILED: Shape = Shape {
        phases: TAILED.phases - TAILED.phases % TAILED.window,
        ..TAILED
    };
    static WHOLE: Shape = Shape {
        compact: false,
        ..TAILED
    };
    assert_ne!(TAILED.phases % TAILED.window, 0, "the run has a tail");
    for root in [3, 5, 7] {
        let mut cuts = Cuts(Vec::new());
        let tailed = run_for(&TAILED, root, u64::MAX, &mut cuts);
        let mut prefix = Cuts(Vec::new());
        let untailed = run_for(&UNTAILED, root, u64::MAX, &mut prefix);
        let whole = whole(&WHOLE, root);
        assert_eq!(tailed.failure, None, "root {root}");
        agrees(&tailed, &whole, root);
        assert_eq!(
            cuts.healed(),
            [(true, 3), (true, 7), (true, 9)],
            "root {root}"
        );
        let full = (TAILED.phases / TAILED.window) as usize;
        assert_eq!(prefix.0, cuts.0[..full], "root {root}");
        assert!(
            cuts.final_outstanding() > 0,
            "root {root}: {:?}",
            cuts.0.last()
        );
        for ran in [&tailed, &untailed, &whole] {
            assert_eq!(ran.retained.len(), keys(ran), "root {root}");
        }
        for (key, (cut, kept)) in tailed.retained.iter().zip(&whole.retained).enumerate() {
            assert_eq!(cut.floor, kept.floor, "root {root} key {key}");
            assert_eq!(cut.next, kept.next, "root {root} key {key}");
            assert!(cut.retired_below <= cut.floor, "root {root} key {key}");
            let above: std::collections::BTreeMap<_, _> = kept
                .uploads
                .range(cut.retired_below..)
                .map(|(&version, &upload)| (version, upload))
                .collect();
            assert_eq!(cut.uploads, above, "root {root} key {key}");
        }
        assert!(
            tailed
                .retained
                .iter()
                .zip(&untailed.retained)
                .any(|(cut, before)| cut.retired_below > before.retired_below),
            "root {root}: the final window retired history"
        );
    }
}

/// A key's version counter reaching its end after a window cut compacted
/// that key refuses the next upload and ends the run unsuccessful before
/// its last healthy phase completes. In the chosen run that key is the only
/// one whose counter ended, so the refusal is its own, and its retired cut
/// when the counter ended already lay past the counter's first version.
/// Its newest version is the counter's last, and every key's carried
/// versions lie at or above the first version, so no version wrapped.
#[test]
fn a_version_counter_end_after_a_window_cut_refuses_without_wrapping() {
    const FIRST: u32 = u32::MAX - 6;
    static ENDING: Shape = Shape {
        name: "cluster-version-end",
        phases: 4,
        window: 1,
        first_version: FIRST,
        minima: super::NO_MINIMA,
        ..PROFILES[0]
    };
    /// The one key of `ran` whose counter ended, when a window cut
    /// compacted it before the end.
    fn compacted_end(ran: &super::Ran) -> Option<&KeyState> {
        let mut ended = ran.retained.iter().filter(|key| key.next.is_none());
        let key = ended.next()?;
        let compacted = key.ended_retired.is_some_and(|retired| retired > FIRST);
        (compacted && ended.next().is_none()).then_some(key)
    }
    let refused = Some(super::Failure::Unsuccessful(
        "a key's version counter reached its end",
    ));
    let ran = (1..=64)
        .map(|root| whole(&ENDING, root))
        .find(|ran| ran.failure == refused && compacted_end(ran).is_some())
        .expect("a root whose counter ends on a key a window cut compacted");
    assert!(ran.reached.healthy < u64::from(ENDING.phases));
    let ended = compacted_end(&ran).expect("an ended counter");
    assert_eq!(
        ended.uploads.keys().next_back(),
        Some(&u32::MAX),
        "{ended:?}"
    );
    assert_eq!(ran.retained.len(), keys(&ran));
    for key in &ran.retained {
        assert!(
            key.uploads.keys().all(|&version| version >= FIRST),
            "{key:?}"
        );
    }
}

/// The window events a run's hook saw, in order: whether each window
/// passed through its closing action, and its [`super::window_words`].
/// Only a passing entry implies that its cut passed and compacted.
struct Cuts(Vec<(bool, [u32; 10])>);

impl Cuts {
    fn note(&mut self, events: &[crate::sim::trace::Event]) {
        self.0.extend(
            events
                .iter()
                .filter(|event| event.kind == super::WINDOW)
                .map(|event| {
                    (
                        event.payload[super::WINDOW_VERDICT] == 1,
                        super::window_words(&event.payload),
                    )
                }),
        );
    }

    /// Each window's verdict and the healed phases reached when it cut;
    /// a cut in fault phase `n` follows `n - 1` healed phases.
    fn healed(&self) -> Vec<(bool, u32)> {
        self.0
            .iter()
            .map(|&(passing, words)| (passing, words[9]))
            .collect()
    }

    /// The outstanding GETs the final window event counts.
    fn final_outstanding(&self) -> u32 {
        self.0.last().expect("a window cut").1[3]
    }
}

impl crate::sim::turn::Hook for Cuts {
    fn clock(&mut self, _: &[u8], _: u64, events: &[crate::sim::trace::Event]) {
        self.note(events);
    }
    fn turn(&mut self, _: &[u8], _: &crate::sim::turn::Turn, events: &[crate::sim::trace::Event]) {
        self.note(events);
    }
}

/// Runs the late control `shape` from `root` to its end and returns the
/// failure its check recorded, after asserting that the `plant_after`
/// cuts before the plant armed passed and so retired history.
fn late(shape: &'static Shape, root: u64) -> Option<super::Failure> {
    assert!(shape.compact && shape.plant_after >= 2, "{}", shape.name);
    let mut cuts = Cuts(Vec::new());
    let failure = checked(run_for(shape, root, u64::MAX, &mut cuts).failure)?;
    let passed = cuts.0.iter().take_while(|(passing, _)| *passing).count();
    assert!(
        passed >= shape.plant_after as usize,
        "{} root {root}: {:?}",
        shape.name,
        cuts.0
    );
    Some(failure)
}

/// Each control planted once two windows cut and retired history still
/// fails its check: a stale completion crossing a cut, a leaked upload's
/// held request slot, and a changed payload byte on a device. Every cut
/// before the plant armed passed, so each failure follows compaction.
#[test]
fn controls_planted_after_cuts_still_fail() {
    for (name, expected) in [
        (
            "cluster-late-stale",
            super::Failure::Violation(
                crate::oracle::Obligation::History,
                rule!("a GET returned a version older than one collected or removed before it"),
            ),
        ),
        (
            "cluster-late-leak",
            super::Failure::Unsuccessful("a healed owner kept the resources of finished work"),
        ),
    ] {
        let failed = (1..=20).find_map(|root| late(shape(name).unwrap(), root));
        assert_eq!(failed, Some(expected), "{name}");
    }
    let corrupt = (1..=20)
        .find_map(|root| late(shape("cluster-late-corrupt").unwrap(), root))
        .expect("the changed byte fails");
    assert_eq!(
        corrupt,
        super::Failure::Violation(
            Obligation::Bytes,
            rule!("a bound slot's record fails its header or chunk checks"),
        )
    );
}

/// Each swarm control's plant fails a check in a member some root selects:
/// the leak fails the healed owner's resource check, the changed byte a
/// Bytes check, a stale read a History check, and a wrong owner or an
/// acknowledged invalidation that removed nothing a Bytes or History
/// check. A root whose plant took no effect is passed by.
#[test]
fn every_swarm_control_fails_a_check_in_a_drawn_member() {
    for (name, plant, _) in super::swarm::CONTROLS {
        let failed = (1..=24).find_map(|root| {
            let shape = super::swarm::planted(name, root).expect("a swarm control");
            assert_eq!((shape.name, shape.plant), (name, plant));
            checked(whole(shape, root).failure)
        });
        let caught = match (plant, &failed) {
            (Plant::Leak, Some(super::Failure::Unsuccessful(rule))) => {
                *rule == "a healed owner kept the resources of finished work"
            }
            (Plant::Corrupt, Some(super::Failure::Violation(found, _))) => {
                *found == Obligation::Bytes
            }
            (Plant::Misread, Some(super::Failure::Violation(found, rule))) => {
                *found == Obligation::Bytes
                    && *rule == "a GET returned bytes no upload of its key wrote"
            }
            (Plant::StaleRead | Plant::LateStale, Some(super::Failure::Violation(found, _))) => {
                *found == Obligation::History
            }
            (Plant::WrongOwner | Plant::Unremoved, Some(super::Failure::Violation(found, _))) => {
                matches!(found, Obligation::Bytes | Obligation::History)
            }
            _ => false,
        };
        assert!(caught, "{name}: {failed:?}");
    }
}

/// A leak plant armed before any window closes takes effect: its run
/// fails the healed owner's resource check.
#[test]
fn a_leak_planted_from_the_start_fails() {
    static EARLY: Shape = Shape {
        name: "cluster-late-leak",
        plant_after: 0,
        ..PROFILES[6]
    };
    assert_eq!(EARLY.plant, Plant::Leak);
    let failed = (1..=6).find_map(|root| checked(whole(&EARLY, root).failure));
    assert_eq!(
        failed,
        Some(super::Failure::Unsuccessful(
            "a healed owner kept the resources of finished work"
        ))
    );
}

/// The resource check judges a leaked request at the healed probe of the
/// owner that holds it. A turn limit that stops the leak control before
/// that probe, at whichever turn, leaves the run inconclusive with no
/// failure: no check was due, so the plant has not acted.
#[test]
fn a_leak_stopped_before_its_owners_healed_probe_is_inconclusive() {
    use crate::sim::turn::{End, Limit};
    static EARLY: Shape = Shape {
        name: "cluster-late-leak",
        plant_after: 0,
        ..PROFILES[6]
    };
    let kept = super::Failure::Unsuccessful(super::KEPT_RESOURCES);
    let (root, turns) = (1..=6)
        .find_map(|root| {
            let ran = whole(&EARLY, root);
            (ran.failure == Some(kept.clone())).then_some((root, ran.report.turn_count))
        })
        .expect("a root whose leak fails the resource check");
    for total in 1..turns {
        let stopped = run_for(&EARLY, root, total, &mut ());
        assert_eq!(
            (stopped.report.end, stopped.failure),
            (End::Inconclusive(Limit::Total), None),
            "a turn limit of {total}"
        );
    }
}

/// A GET returning a version a window cut retired is a stale read of
/// history: the checker no longer carries the upload, and its retired
/// frontier names the read a History violation where a missing upload
/// would otherwise fail as bytes no upload wrote.
#[test]
fn a_retired_version_reads_as_stale_history() {
    let mut checker = fresh();
    let versions: Vec<u32> = (0..4).map(|_| published(&mut checker, 0, 2000)).collect();
    checker.compact(&[]);
    assert_eq!(checker.keys[0].retired_below, versions[3]);
    assert!(!checker.keys[0].uploads.contains_key(&versions[2]));
    checker.decided(
        get(0, 0, versions[3]),
        Fetched::Complete,
        &content(0, versions[2], 0, 2000),
    );
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("a GET returned a version older than one collected or removed before it")
        ))
    );
}

/// The last version a counter holds is used once, and the next upload
/// finds no version, leaving the uploads unchanged; invalidating that last
/// version cannot raise the floor past it and ends the run unsuccessful.
/// The key's retired cut is captured when the last version is invoked and
/// stays as captured when a later compaction raises the retired cut.
#[test]
fn the_version_counter_end_is_used_once_and_never_wraps() {
    let mut checker = fresh();
    checker.keys[0].next = Some(u32::MAX);
    assert_eq!(checker.keys[0].ended_retired, None);
    assert_eq!(published(&mut checker, 0, 2000), u32::MAX);
    assert_eq!(checker.keys[0].ended_retired, Some(0));
    assert_eq!(checker.first.get(), None);
    let uploads = checker.keys[0].uploads.clone();
    assert_eq!(checker.next_version(0), None);
    checker.invoked(0, 0, 2000);
    assert_eq!(checker.keys[0].uploads, uploads);
    checker.invalidated(0, u32::MAX, false);
    assert_eq!(checker.floor(0), u32::MAX);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Unsuccessful(
            "an invalidation's floor passed the version counter's end"
        ))
    );
    checker.compact(&[]);
    assert_eq!(checker.keys[0].retired_below, u32::MAX);
    assert_eq!(checker.keys[0].ended_retired, Some(0));
}

/// A key's version counter at its end refuses the next upload and ends the
/// run unsuccessful before its last healthy phase completes; no version is
/// reused.
#[test]
fn a_version_counter_at_its_end_refuses_without_wrapping() {
    let shape = shape("cluster-version-end").unwrap();
    let (_, ran) = first_root(40, "takes a counter to its end", |root| {
        let ran = whole(shape, root);
        let met = checked(ran.failure.clone()).is_some();
        met.then_some(ran)
    });
    assert!(ran.puts >= 1);
    assert!(ran.reached.healthy < u64::from(shape.phases));
    assert_eq!(
        ran.failure,
        Some(super::Failure::Unsuccessful(
            "a key's version counter reached its end"
        ))
    );
}

/// A run that its turn limit ends after the first healthy phase has rested
/// less than the first rest's gap: the rest is credited as the clock passes
/// through it, so the rested time never exceeds the clock's advance. The
/// limit is the first that ends root 7 behind its first healthy phase,
/// which the search finds: a run cut there has begun the first rest, and
/// the clock passes through the whole of it a few turns on.
#[test]
fn rest_is_credited_as_virtual_time_passes() {
    let shape = shape("cluster-long").unwrap();
    let (mut short, mut total) = (0, 4096);
    while total - short > 1 {
        let middle = short + (total - short) / 2;
        if run_for(shape, 7, middle, &mut ()).reached.healthy == 0 {
            short = middle;
        } else {
            total = middle;
        }
    }
    let ran = run_for(shape, 7, total, &mut ());
    assert_eq!(
        ran.reached.healthy, 1,
        "the premise: {total} turns end root 7 behind its first healthy phase: {:?}",
        ran.report.end
    );
    assert!(
        ran.rested_us < shape.gap_us,
        "rested {} of the first rest's {}",
        ran.rested_us,
        shape.gap_us
    );
    assert!(
        ran.rested_us <= ran.report.skipped_us,
        "rested {} of skipped {}",
        ran.rested_us,
        ran.report.skipped_us
    );
}

#[test]
fn a_refused_setup_draw_leaves_the_topology_unavailable() {
    let manifest = manifest("cluster-broad", 3);
    let admitted = admit(&manifest).unwrap();
    let chooser = admitted.fed(Vec::new());
    let (closed, end, _) = run_into(admitted, Vec::new(), chooser);
    assert!(
        matches!(
            end,
            crate::sim::turn::End::Defect(crate::sim::turn::Defect::Entropy(_))
        ),
        "{end:?}"
    );
    let loaded = load(&closed.sink, u64::MAX).unwrap();
    assert!(matches!(loaded.terminal, Terminal::Infrastructure(_)));
    let seen = observed(&loaded.events);
    assert_eq!(
        seen.stop,
        Some((3, 2)),
        "the stop event names the entropy defect"
    );
    assert_eq!(
        seen.composed, None,
        "the stop event names a drawn world only"
    );
    assert_eq!(
        seen.coverage, None,
        "the coverage event follows a drawn topology only"
    );
}

/// Each coverage name labels the count in its own position.
#[test]
fn coverage_names_follow_their_counts() {
    let reached = Reached {
        published: 1,
        hits: 2,
        misses: 3,
        refused: 4,
        invalidated: 5,
        cancelled: 6,
        cross: 7,
        reused: 8,
        healthy: 9,
        faults: 10,
    };
    let named: Vec<(&str, u64)> = Reached::NAMES.into_iter().zip(reached.counts()).collect();
    assert_eq!(
        named,
        [
            ("published", 1),
            ("hits", 2),
            ("misses", 3),
            ("refused", 4),
            ("invalidated", 5),
            ("cancelled", 6),
            ("cross", 7),
            ("reused", 8),
            ("healthy", 9),
            ("faults", 10)
        ]
    );
}

/// A complete GET of exactly one published upload passes, counts as a hit
/// and raises its key's floor, so a later GET of an older version fails.
#[test]
fn an_exact_read_raises_the_floor_of_later_reads() {
    let mut checker = fresh();
    let older = published(&mut checker, 1, 2000);
    let newer = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    let floor = checker.floor(1);
    checker.decided(
        get(0, 1, floor),
        Fetched::Complete,
        &content(1, newer, 1, 2000),
    );
    assert_eq!(checker.last, Some((1, 1, newer)));
    assert_eq!(checker.reached.hits, 1);
    assert_eq!(checker.first.get(), None);
    let floor = checker.floor(1);
    checker.decided(
        get(1, 1, floor),
        Fetched::Complete,
        &content(1, older, 1, 2000),
    );
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("a GET returned a version older than one collected or removed before it")
        ))
    );
}

/// A read is evidence of publication even when the PUT's outcome was lost
/// as unknown, and that evidence must survive the cut that retires the
/// read upload.
#[test]
fn a_read_proves_its_key_published_past_the_cut_that_retires_it() {
    let mut checker = fresh();
    let version = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    assert!(!checker.keys[1].published);
    checker.decided(
        get(0, 1, 0),
        Fetched::Complete,
        &content(1, version, 1, 2000),
    );
    assert_eq!(checker.first.get(), None);
    assert!(checker.keys[1].published);
    assert_eq!((checker.reached.hits, checker.reached.published), (1, 0));
    checker.invalidated(1, version, false);
    checker.compact(&[]);
    assert!(checker.keys[1].uploads.is_empty());
    assert!(checker.keys[1].published);
}

/// Another key's bytes, a truncated object and an incomplete GET's spliced
/// prefix each fail the bytes check.
#[test]
fn the_checker_fails_foreign_truncated_and_spliced_bytes() {
    let foreign = "a GET returned bytes no upload of its key wrote";
    let spliced = "an incomplete GET exposed bytes no one upload of its key wrote";
    type Bytes = fn(u32, u32) -> Vec<u8>;
    let cases: [(Fetched, Bytes, &str); 3] = [
        (Fetched::Complete, |_, _| content(0, 0, 0, 2000), foreign),
        (
            Fetched::Complete,
            |version, _| content(1, version, 1, 2000)[..1500].to_vec(),
            foreign,
        ),
        (
            Fetched::Incomplete(Status::OwnerUnavailable),
            |first, second| {
                let mut bytes = content(1, first, 1, 2000)[..1000].to_vec();
                bytes.extend(&content(1, second, 1, 2000)[1000..1500]);
                bytes
            },
            spliced,
        ),
    ];
    for (outcome, bytes, rule) in cases {
        let mut checker = fresh();
        let first = published(&mut checker, 1, 2000);
        let second = published(&mut checker, 1, 2000);
        checker.decided(get(0, 1, 0), outcome, &bytes(first, second));
        assert_eq!(
            checker.first.get(),
            Some(super::Failure::Violation(
                Obligation::Bytes,
                cataloged(rule)
            )),
            "{outcome:?}"
        );
        assert_eq!(checker.last, None);
    }
    let mut checker = fresh();
    let version = published(&mut checker, 1, 2000);
    checker.decided(
        get(0, 1, 0),
        Fetched::Incomplete(Status::OwnerUnavailable),
        &content(1, version, 1, 2000)[..1500],
    );
    assert_eq!(checker.first.get(), None, "a prefix of one version passes");
    assert_eq!(checker.reached.refused, 1);
}

/// An incomplete GET handed bytes out, so an empty buffer under that
/// outcome fails the bytes check, and the exposed prefix must belong to an
/// upload the GET could have read complete: one sent to the owner the GET
/// went to and the contract names, at or above the GET's floor.
#[test]
fn an_incomplete_read_is_held_to_the_bytes_a_complete_read_could_return() {
    let incomplete = Fetched::Incomplete(Status::OwnerUnavailable);
    let mut checker = fresh();
    published(&mut checker, 1, 2000);
    checker.decided(get(0, 1, 0), incomplete, &[]);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::Bytes,
            rule!("an incomplete GET exposed no bytes")
        ))
    );
    let excluded = rule!("an incomplete GET exposed bytes of a version or owner it could not read");
    let mut checker = fresh();
    let older = published(&mut checker, 1, 2000);
    let newer = published(&mut checker, 1, 2000);
    checker.decided(
        get(0, 1, newer),
        incomplete,
        &content(1, older, 1, 2000)[..1500],
    );
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(Obligation::History, excluded)),
        "a prefix of a version below the floor"
    );
    let mut checker = fresh();
    checker.invoked(1, 0, 2000);
    checker.published(1, 0, false);
    let wrong = Judged {
        owner: Some(0),
        endpoint: Some(0),
        ..get(0, 1, 0)
    };
    checker.decided(wrong, incomplete, &content(1, 0, 0, 2000)[..1500]);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(Obligation::History, excluded)),
        "a prefix from the owner the contract does not name"
    );
    let mut checker = fresh();
    let older = published(&mut checker, 1, 2000);
    let newer = published(&mut checker, 1, 2000);
    let short = &content(1, older, 1, 2000)[..3];
    assert_eq!(short, &content(1, newer, 1, 2000)[..3]);
    checker.decided(get(0, 1, newer), incomplete, short);
    assert_eq!(
        checker.first.get(),
        None,
        "a prefix shared with a readable version passes"
    );
    assert_eq!(checker.reached.refused, 1);
}

/// An incomplete GET whose prefix only one readable upload starts, as every
/// prefix holding the object header does, is a read of that upload: the
/// owner served its bytes, so a later no-effect report for it contradicts
/// the read, and a later GET of an older version is stale. A prefix two
/// readable uploads share reads neither.
#[test]
fn an_incomplete_read_that_names_a_version_records_the_read() {
    let incomplete = Fetched::Incomplete(Status::OwnerUnavailable);
    let mut checker = fresh();
    let version = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.decided(
        get(1, 1, 0),
        incomplete,
        &content(1, version, 1, 2000)[..1500],
    );
    assert_eq!(checker.first.get(), None);
    assert_eq!(checker.floor(1), version);
    checker.unpublished(1, version, None);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an owner reported a version a GET read as not published")
        ))
    );
    let mut checker = fresh();
    let older = published(&mut checker, 1, 2000);
    let newer = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.decided(
        get(1, 1, older),
        incomplete,
        &content(1, newer, 1, 2000)[..1500],
    );
    assert_eq!(
        checker.floor(1),
        newer,
        "the incomplete read raised the floor"
    );
    checker.decided(
        get(0, 1, checker.floor(1)),
        Fetched::Complete,
        &content(1, older, 1, 2000),
    );
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("a GET returned a version older than one collected or removed before it")
        ))
    );
    let mut checker = fresh();
    let version = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.decided(get(1, 1, 0), incomplete, &content(1, version, 1, 2000)[..3]);
    assert!(
        checker.keys[1].uploads[&0].published,
        "three bytes of the only readable upload read it"
    );
    checker.unpublished(1, version, None);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an owner reported a version a GET read as not published")
        ))
    );
    let mut checker = fresh();
    let first = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.invoked(1, 1, 2000);
    checker.decided(get(1, 1, 0), incomplete, &content(1, first, 1, 2000)[..3]);
    assert_eq!(checker.first.get(), None);
    assert!(
        checker.keys[1]
            .uploads
            .values()
            .all(|upload| !upload.published),
        "three bytes two readable uploads share read neither"
    );
    assert_eq!(checker.floor(1), 0);
    let mut checker = fresh();
    let older = published(&mut checker, 1, 2000);
    let newer = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.decided(
        get(1, 1, newer),
        incomplete,
        &content(1, older, 1, 2000)[..3],
    );
    assert!(
        checker.keys[1].uploads[&newer].published,
        "the readable upload, not the one below the floor, is read"
    );
    checker.unpublished(1, newer, None);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an owner reported a version a GET read as not published")
        ))
    );
}

/// `Failed`, `Pressure` and `Missing` GETs hand out no bytes: with none they
/// pass and count as refused or missed, and with bytes they fail the bytes
/// check and count nothing.
#[test]
fn a_read_that_exposed_bytes_without_completing_fails_the_bytes_check() {
    let outcomes = [
        Fetched::Failed(Status::TimedOut),
        Fetched::Pressure(Status::ReadOpsPressure),
        Fetched::Missing,
    ];
    for outcome in outcomes {
        let mut checker = fresh();
        let version = published(&mut checker, 1, 2000);
        checker.decided(get(0, 1, 0), outcome, &[]);
        assert_eq!(checker.first.get(), None, "{outcome:?}");
        assert_eq!(
            (checker.reached.misses, checker.reached.refused),
            if outcome == Fetched::Missing {
                (1, 0)
            } else {
                (0, 1)
            },
            "{outcome:?}"
        );
        checker.decided(get(0, 1, 0), outcome, &content(1, version, 1, 2000)[..1000]);
        assert_eq!(
            checker.first.get(),
            Some(super::Failure::Violation(
                Obligation::Bytes,
                rule!("a GET exposed bytes under an outcome that hands none out")
            )),
            "{outcome:?}"
        );
        assert_eq!(
            checker.reached.misses + checker.reached.refused,
            1,
            "{outcome:?}"
        );
        assert_eq!(checker.last, None);
    }
}

/// A read of an upload its owner reported as not published records a
/// history violation regardless of the order of the GET and the owner's
/// outcome report, since one client collects the outcome while the other
/// client's GET may already have read the bytes. A GET that reads a version
/// removed by an invalidation before the GET was issued records a history
/// violation regardless of whether an outcome reported that version's
/// publication.
#[test]
fn the_checker_fails_unpublished_and_invalidated_versions() {
    let mut checker = fresh();
    let version = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.unpublished(1, version, None);
    checker.decided(
        get(0, 1, 0),
        Fetched::Complete,
        &content(1, version, 1, 2000),
    );
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("a GET returned a version its owner reported as not published")
        ))
    );
    let mut checker = fresh();
    let version = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.decided(
        get(1, 1, 0),
        Fetched::Complete,
        &content(1, version, 1, 2000),
    );
    assert_eq!(checker.last, Some((1, 1, version)));
    assert_eq!(checker.first.get(), None, "the read precedes any report");
    checker.unpublished(1, version, None);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an owner reported a version a GET read as not published")
        ))
    );
    for bind_older in [false, true] {
        let mut checker = fresh();
        let older = published(&mut checker, 1, 2000);
        let version = checker.next_version(1).unwrap();
        checker.invoked(1, 1, 2000);
        checker.unpublished(1, version, bind_older.then_some(older));
        assert_eq!(checker.first.get(), None, "bind_older {bind_older}");
    }
    let mut checker = fresh();
    let version = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.unpublished(1, version, Some(version));
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an owner reported a version it binds as not published")
        ))
    );
    for reported in [false, true] {
        let mut checker = fresh();
        let version = checker.next_version(1).unwrap();
        checker.invoked(1, 1, 2000);
        if reported {
            checker.published(1, version, false);
        }
        checker.invalidated(1, version, false);
        let floor = checker.floor(1);
        assert_eq!(floor, version + 1, "reported {reported}");
        checker.decided(
            get(0, 1, floor),
            Fetched::Complete,
            &content(1, version, 1, 2000),
        );
        assert_eq!(
            checker.first.get(),
            Some(super::Failure::Violation(
                Obligation::History,
                rule!("a GET returned a version older than one collected or removed before it")
            )),
            "reported {reported}"
        );
    }
    let mut checker = fresh();
    let version = published(&mut checker, 1, 2000);
    checker.invalidated(1, version, true);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an owner reported a removal while its index binds the key")
        ))
    );
    assert_eq!(checker.floor(1), version + 1);
    let mut checker = fresh();
    checker.unremoved(false);
    assert_eq!(checker.first.get(), None, "an absent key removes nothing");
    checker.unremoved(true);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an owner reported no removal while its index bound the key")
        ))
    );
}

/// Over roots 1 to 24, no run of `cluster-wrong-owner`,
/// `cluster-stale-read` or a swarm control ends under [`UNSEEN`](super::UNSEEN),
/// and each of those nine controls fails a check on some root.
#[test]
fn a_plant_that_takes_effect_fails_a_check() {
    let swarm = super::swarm::CONTROLS.map(|(name, _, _)| name);
    let fixed = PROFILES
        .iter()
        .filter(|shape| shape.plant != Plant::None && !swarm.contains(&shape.name))
        .filter(|shape| !matches!(shape.plant, Plant::Depth1 | Plant::Depth2 | Plant::Depth3))
        .filter(|shape| shape.phases <= 3);
    let runs = fixed
        .map(|shape| (shape.name, (1..=24).map(|root| (shape, root)).collect()))
        .chain(swarm.map(|name| {
            let planted = |root| (super::swarm::planted(name, root).unwrap(), root);
            (name, (1..=24).map(planted).collect::<Vec<_>>())
        }));
    let mut controls = 0;
    for (name, runs) in runs {
        let failures: Vec<_> = runs
            .into_iter()
            .filter_map(|(shape, root)| run_root(shape, root).failure)
            .collect();
        assert!(
            !failures.contains(&super::Failure::Unsuccessful(super::UNSEEN)),
            "{name}: a plant took effect and met no check"
        );
        assert!(
            failures
                .iter()
                .any(|failure| checked(Some(failure.clone())).is_some()),
            "{name}: no root fails a check"
        );
        controls += 1;
    }
    assert_eq!(controls, 9);
}

/// A control's run that recorded no failure ends unsuccessful under the
/// rule its plant's effect selects: one that finished or stopped at a
/// limit after its plant acted met no check, one that finished before its
/// plant acted took no effect, and one a limit stopped before its plant
/// acted, or a defect or a hook ended, names neither.
#[test]
fn a_control_with_no_failure_names_whether_its_plant_acted() {
    use crate::sim::turn::{Defect, End, Limit};
    let unseen = Some(super::Failure::Unsuccessful(super::UNSEEN));
    let idle = Some(super::Failure::Unsuccessful(super::NO_EFFECT));
    let limit = End::Inconclusive(Limit::NoProgress);
    assert_eq!(super::unmet(End::Done, true), unseen);
    assert_eq!(super::unmet(limit, true), unseen);
    assert_eq!(super::unmet(End::Done, false), idle);
    assert_eq!(super::unmet(limit, false), None);
    for acted in [false, true] {
        assert_eq!(super::unmet(End::Halted, acted), None);
        assert_eq!(
            super::unmet(End::Defect(Defect::Due { now: 1, due: 1 }), acted),
            None
        );
    }
}

/// A control whose run issues no generated operation finishes with no
/// failure and ends unsuccessful under [`NO_EFFECT`](super::NO_EFFECT),
/// whether it plants a wrong owner or starts the version counter at its
/// end: its run never counts as a pass. The wrong-owner shape draws one
/// owner: the drivers route a probe by the planted key function as they
/// route a generated operation, so over two owners the probe of key 0
/// alone is caught, and over one the planted function names the
/// contract's owner.
#[test]
fn a_control_whose_plant_takes_no_effect_is_unsuccessful() {
    static NO_WORK: Shape = Shape {
        phase_ops: 0,
        owners: (1, 1),
        ..PROFILES[2]
    };
    static NO_SECOND_VERSION: Shape = Shape {
        phase_ops: 0,
        ..PROFILES[8]
    };
    assert_eq!(NO_WORK.plant, Plant::WrongOwner);
    assert_eq!(NO_SECOND_VERSION.first_version, u32::MAX);
    assert_eq!(NO_SECOND_VERSION.plant, Plant::None);
    for shape in [&NO_WORK, &NO_SECOND_VERSION] {
        let (_, failure, _, done) = ran(shape, 1);
        assert!(done, "{}", shape.name);
        assert_eq!(
            failure,
            Some(super::Failure::Unsuccessful(super::NO_EFFECT)),
            "{}",
            shape.name
        );
    }
}

/// A cluster world of `shape` over `cells`, at root 1's topology, judged
/// by a fresh checker, with every phase done.
fn bare_world(
    shape: &'static Shape,
    cells: Vec<Box<dyn super::Cell + 'static>>,
) -> super::Cluster<'static> {
    let (_, topology, _) = drawn_at(shape, 1);
    world(shape, topology, cells, fresh(), super::Phase::Done)
}

/// A cell with audit verdict `.0` that holds the upload `.1` names and
/// reports the entries in `.2` through `outstanding`. With `.3` set, each
/// conservation judgment records the free-run violation.
struct Audited(Verdict, Option<(u8, u32)>, Vec<(u8, u32)>, bool);

impl super::Cell for Audited {
    fn runnable(&self, _: u64, _: &mut Vec<crate::sim::choice::Candidate>) {}
    fn next_due(&self, _: u64) -> Option<u64> {
        None
    }
    fn advance(&mut self, _: u64, _: &Checker) {}
    fn check(&mut self, _: &Checker) {}
    fn conserve(&mut self, checker: &Checker) -> bool {
        if self.3 {
            checker.first.record(super::Failure::Violation(
                Obligation::Resources,
                rule!(crate::net::observe::FREE_RUNS),
            ));
        }
        self.3
    }
    fn apply(
        &mut self,
        _: &crate::sim::choice::Candidate,
        _: u64,
        _: &mut Checker,
        _: Plant,
    ) -> u64 {
        unimplemented!()
    }
    fn get(&mut self, _: usize, _: u8, _: (u32, u32), _: bool, _: u64) -> u64 {
        unimplemented!()
    }
    fn put(&mut self, _: u8, _: u32, _: Vec<u8>, _: bool, _: u64) -> u64 {
        unimplemented!()
    }
    fn invalidate(&mut self, _: u8, _: u64, _: &mut Checker, _: Plant) -> u64 {
        unimplemented!()
    }
    fn cancellable(&self, _: usize, _: u8) -> bool {
        false
    }
    fn cancel(&mut self, _: usize, _: u8, _: u64) -> u64 {
        unimplemented!()
    }
    fn set_faults(
        &mut self,
        _: crate::net::link::Faults,
        _: super::DeviceFaults,
        _: crate::net::link::TxRelease,
    ) {
    }
    fn returning(&self) -> bool {
        false
    }
    fn active(&self, _: usize) -> bool {
        false
    }
    fn pending(&self, _: usize) -> usize {
        0
    }
    fn uploading(&self) -> bool {
        false
    }
    fn idle(&self) -> bool {
        true
    }
    fn retired(&mut self) -> bool {
        true
    }
    fn reclaimed(&self) -> bool {
        true
    }
    fn take_probe(&mut self) -> Option<(crate::net::upload::UploadOutcome, Option<u32>)> {
        None
    }
    fn fills_stopped(&self) -> bool {
        false
    }
    fn take_collected(&mut self) -> super::Collected {
        super::Collected::Absent
    }
    fn audits(&mut self, _: &mut Vec<crate::sim::trace::Event>) {}
    fn absorb(&mut self) {}
    fn verdict(&self) -> Verdict {
        self.0
    }
    fn take_draw_errors(&mut self) {}
    fn defect(&self) -> Option<crate::sim::turn::Defect> {
        None
    }
    fn set_clocks(&self, _: u64) {}
    fn injected(&self) -> u64 {
        0
    }
    fn applied(&self) -> super::Applied {
        super::Applied::default()
    }
    fn rest(&mut self, _: u64) {}
    fn outstanding(&self, out: &mut Vec<(u8, u32)>) {
        out.extend_from_slice(&self.2);
    }
    fn uploading_version(&self) -> Option<(u8, u32)> {
        self.1
    }
    fn compact(&mut self, _: &Checker) -> usize {
        0
    }
    fn kept(&self) -> usize {
        0
    }
    fn peaks(&self) -> (usize, usize) {
        (0, 0)
    }
    fn leak(&mut self) {}
    fn corrupt(&mut self, _: u8) -> bool {
        false
    }
}

/// A hook counting the turns that collect a failed upload outcome.
struct FailedUploads(u64);

impl crate::sim::turn::Hook for FailedUploads {
    fn turn(&mut self, _: &[u8], turn: &crate::sim::turn::Turn, _: &[crate::sim::trace::Event]) {
        let event = turn.event.0;
        if event[0] == crate::sim::choice::Domain::Workload as u8
            && event[1] == super::OUTCOME
            && turn.outcome == super::super::upload_code(UploadOutcome::Failed(Status::Contended))
        {
            self.0 += 1;
        }
    }
}

/// A cut passes, and so compacts, only when every partition audit passes
/// and no check failed: a failed audit or a recorded checker failure
/// writes verdict byte 0 and retires nothing. The window's words hold its
/// index, the carried uploads and the publications in their places.
#[test]
fn a_cut_fails_once_a_partition_audit_failed() {
    let record = crate::net::audit::Record {
        class: Class::Production,
        reason: crate::net::audit::Reason::Unattributed,
        source: crate::net::audit::Source::Device(0),
    };
    for (verdict, failed_check, passes) in [
        (Verdict::Pass, false, true),
        (Verdict::Fail(record), false, false),
        (Verdict::Pass, true, false),
    ] {
        let shape = shape("cluster-broad").unwrap();
        assert!(shape.compact);
        let mut world = bare_world(
            shape,
            vec![Box::new(Audited(verdict, None, Vec::new(), false))],
        );
        published(&mut world.checker, 1, 2000);
        published(&mut world.checker, 1, 2000);
        if failed_check {
            world
                .checker
                .violation(RuleText::unlisted("a planted checker failure"));
        }
        assert_eq!(world.checker.carried_now(), 2);
        world.cut();
        let event = world.window_events.last().unwrap();
        assert_eq!(
            event.payload[super::WINDOW_VERDICT] == 1,
            passes,
            "{verdict:?} {failed_check}"
        );
        let carried: u32 = if passes { 1 } else { 2 };
        assert_eq!(
            world.checker.carried_now(),
            carried as usize,
            "{verdict:?} {failed_check}"
        );
        assert_eq!(
            super::window_words(&event.payload),
            [0, carried, 0, 0, 0, 2, 0, 0, 0, 0],
            "{verdict:?} {failed_check}"
        );
    }
}

/// A compaction keeps every upload at or above the floor of a GET still
/// outstanding, though the key's floor passed it, across later cuts while
/// newer versions publish: that GET's read of the older version passes,
/// and the version retires once the GET has left the frontier.
#[test]
fn an_outstanding_get_keeps_the_versions_it_may_read() {
    let mut checker = fresh();
    let mut versions: Vec<u32> = (0..4).map(|_| published(&mut checker, 0, 2000)).collect();
    checker.compact(&[(0, versions[1])]);
    assert_eq!(checker.keys[0].retired_below, versions[1]);
    assert!(!checker.keys[0].uploads.contains_key(&versions[0]));
    assert!(checker.keys[0].uploads.contains_key(&versions[1]));
    versions.push(published(&mut checker, 0, 2000));
    checker.compact(&[(0, versions[1])]);
    assert_eq!(checker.keys[0].retired_below, versions[1]);
    assert!(checker.keys[0].uploads.contains_key(&versions[1]));
    checker.decided(
        get(0, 0, versions[1]),
        Fetched::Complete,
        &content(0, versions[1], 0, 2000),
    );
    assert_eq!(checker.first.get(), None);
    checker.compact(&[]);
    assert_eq!(checker.keys[0].retired_below, versions[4]);
    assert!(!checker.keys[0].uploads.contains_key(&versions[1]));
}

/// A passing cut puts each cell's outstanding GET on the compaction
/// frontier: the versions below the GET's floor retire, the versions at
/// or above it stay carried though the key's floor passed them, and the
/// window counts the GET in its outstanding word.
#[test]
fn a_cut_keeps_what_an_outstanding_get_may_read() {
    let shape = shape("cluster-broad").unwrap();
    let mut world = bare_world(
        shape,
        vec![Box::new(Audited(Verdict::Pass, None, vec![(1, 1)], false))],
    );
    let versions: Vec<u32> = (0..3)
        .map(|_| published(&mut world.checker, 1, 2000))
        .collect();
    assert_eq!(versions, [0, 1, 2]);
    assert_eq!(world.checker.floor(1), 2);
    world.cut();
    assert_eq!(world.checker.keys[1].retired_below, 1);
    assert!(!world.checker.keys[1].uploads.contains_key(&0));
    assert_eq!(world.checker.carried_now(), 2);
    let event = world.window_events.last().unwrap();
    assert_eq!(event.payload[super::WINDOW_VERDICT], 1);
    assert_eq!(
        super::window_words(&event.payload),
        [0, 2, 0, 1, 0, 3, 0, 0, 0, 0]
    );
}

/// A check failure, a failing audit or an inconclusive audit that the
/// window's closing action records after a passing cut makes the window
/// event it emits non-passing, so a committed window never names a pass
/// over a record that holds a failure; a closing action that records none
/// keeps the pass.
#[test]
fn a_failure_in_the_closing_action_fails_its_window() {
    let record = crate::net::audit::Record {
        class: Class::Production,
        reason: crate::net::audit::Reason::Unattributed,
        source: crate::net::audit::Source::Device(0),
    };
    let shape = shape("cluster-broad").unwrap();
    for (name, audit, failed_check, conserving, verdict) in [
        ("none", Verdict::Pass, false, false, 1),
        ("check", Verdict::Pass, true, false, 0),
        ("audit", Verdict::Fail(record), false, false, 0),
        (
            "inconclusive",
            Verdict::Inconclusive(crate::net::rules::Bound::Records),
            false,
            false,
            0,
        ),
        ("conservation", Verdict::Pass, false, true, 0),
    ] {
        let mut world = bare_world(
            shape,
            vec![Box::new(Audited(Verdict::Pass, None, Vec::new(), false))],
        );
        world.cut();
        assert_eq!(world.window_events[0].payload[super::WINDOW_VERDICT], 1);
        if failed_check {
            world
                .checker
                .violation(RuleText::unlisted("a failure in the closing action"));
        }
        world.cells[0] = Box::new(Audited(audit, None, Vec::new(), conserving));
        assert_eq!(world.checker.first.get().is_some(), failed_check, "{name}");
        let mut out = Vec::new();
        crate::sim::turn::World::emit(&mut world, &mut out);
        if conserving {
            assert!(
                out.iter()
                    .any(|event| event.kind == super::super::bundle::FAILURE),
                "{name}: the emission carries the rule's failure"
            );
        }
        let windows: Vec<_> = out
            .iter()
            .filter(|event| event.kind == super::WINDOW)
            .collect();
        assert_eq!(windows.len(), 1, "{name}");
        assert_eq!(windows[0].payload[super::WINDOW_VERDICT], verdict, "{name}");
    }
}

/// A healthy phase whose probe never reads its fresh version ends the run
/// unsuccessful after `PROBES` attempts. Each earlier retry's wait deadline
/// becomes the world's next due time, to which the turn controller advances
/// the clock.
#[test]
fn a_probe_that_never_succeeds_ends_the_run_unsuccessful() {
    let shape = shape("cluster-broad").unwrap();
    let (_, topology, _) = drawn_at(shape, 1);
    let mut world = world(shape, topology, Vec::new(), fresh(), super::Phase::Done);
    let now = 5_000;
    for attempt in 0..super::PROBES {
        assert_eq!(world.checker.first.get(), None, "attempt {attempt}");
        world.retry(0, attempt, now);
        if world.phase != super::Phase::Done {
            assert!(world.runnable(now).is_empty(), "attempt {attempt}");
            assert_eq!(world.next_due(now), Some(now + super::RETRY_WAIT_US));
        }
    }
    assert_eq!(world.phase, super::Phase::Done);
    assert_eq!(
        world.checker.first.get(),
        Some(super::Failure::Unsuccessful(
            "healthy work made no progress after the faults healed"
        ))
    );
}

/// A leak caught after two window cuts names its unsuccessful check in its
/// bundle, so a reader tells the leak's detection apart from a plant that
/// took no effect. A shorter rule ends at its recorded length, not at the
/// payload's zero padding. A check raised during the run reaches the bundle
/// as one `OBSERVED` event: settlement records only a failure the run did
/// not emit. A passing bundle names none, and so does one
/// whose only `OBSERVED` event is an inconclusive oracle verdict, or an
/// unsuccessful check whose rule is unprintable or longer than the payload.
#[test]
fn a_detected_leak_names_its_unsuccessful_check_in_its_bundle() {
    const LEAK: &str = "a healed owner kept the resources of finished work";
    const END: &str = "a key's version counter reached its end";
    let cut = crate::sim::trace::PAYLOAD - 3;
    for (profile, whole_rule, rule) in [
        ("cluster-late-leak", LEAK, &LEAK[..cut]),
        ("cluster-version-end", END, END),
    ] {
        let expected = Some(super::Failure::Unsuccessful(whole_rule));
        let (root, ()) = first_root(20, "fails the control's check", |root| {
            (whole(shape(profile).unwrap(), root).failure == expected).then_some(())
        });
        let closed = traced(admit(&manifest(profile, root)).unwrap(), Vec::new());
        let loaded = load(&closed.sink, u64::MAX).unwrap();
        assert_eq!(
            unsuccessful_rule(&loaded).as_deref(),
            Some(rule),
            "{profile}"
        );
        let observed = loaded
            .events
            .iter()
            .filter(|event| event.kind == super::super::bundle::OBSERVED)
            .count();
        assert_eq!(observed, 1, "{profile}");
    }
    let passing_bytes = traced(admit(&passing_broad()).unwrap(), Vec::new()).sink;
    assert_eq!(
        unsuccessful_rule(&load(&passing_bytes, u64::MAX).unwrap()),
        None
    );
    // An inconclusive oracle verdict is no unsuccessful check, and an
    // unsuccessful check whose rule holds a byte outside printable ASCII,
    // or whose recorded length passes the payload, names no rule.
    let mut inconclusive = [0; crate::sim::trace::PAYLOAD];
    inconclusive[..3].copy_from_slice(&[2, 0, 12]);
    inconclusive[3..15].copy_from_slice(b"inconclusive");
    let mut unprintable = [0; crate::sim::trace::PAYLOAD];
    unprintable[..5].copy_from_slice(&[3, 0, 2, b'a', b'\n']);
    let mut overlong = [0; crate::sim::trace::PAYLOAD];
    overlong[..3].copy_from_slice(&[3, 0, 42]);
    for payload in [inconclusive, unprintable, overlong] {
        let mut loaded = load(&passing_bytes, u64::MAX).unwrap();
        loaded.events.push(crate::sim::trace::Event {
            kind: super::super::bundle::OBSERVED,
            payload,
        });
        assert_eq!(unsuccessful_rule(&loaded), None, "{payload:?}");
    }
}

/// A run that ends short of a minimum names the minimum in its bundle,
/// once, behind its coverage and ahead of its stop.
#[test]
fn a_run_short_of_its_minima_names_the_minimum_in_its_bundle() {
    use super::super::bundle::{OBSERVED, STOP};
    const RULE: &str = "fewer exact reads than the profile requires";
    let broad = shape("cluster-broad").unwrap();
    let (root, ()) = first_root(
        200,
        "ends with fewer exact reads than it requires",
        |root| {
            let failure = unbroken(broad, root, &mut ()).failure;
            (failure == Some(super::Failure::Unsuccessful(RULE))).then_some(())
        },
    );
    let manifest = raised(manifest("cluster-broad", root));
    let closed = traced(admit(&manifest).unwrap(), Vec::new());
    let loaded = load(&closed.sink, u64::MAX).unwrap();
    assert!(
        matches!(
            loaded.terminal,
            Terminal::Complete {
                outcome: Outcome::Unsuccessful,
                ..
            }
        ),
        "root {root}: {:?}",
        loaded.terminal
    );
    let cut = crate::sim::trace::PAYLOAD - 3;
    assert_eq!(unsuccessful_rule(&loaded).as_deref(), Some(&RULE[..cut]));
    let at = |kind| loaded.events.iter().position(|event| event.kind == kind);
    let observed = loaded
        .events
        .iter()
        .filter(|event| event.kind == OBSERVED)
        .count();
    assert_eq!(observed, 1);
    assert!(at(super::COVERAGE) < at(OBSERVED), "{:?}", loaded.events);
    assert!(at(OBSERVED) < at(STOP), "{:?}", loaded.events);
}

/// A GET that misses counts as a miss, reads nothing and raises no
/// failure, so a run whose every GET misses reaches no exact read and no
/// cross-owner read. A profile whose minima require exact reads then ends
/// unsuccessful and never counts as a pass.
#[test]
fn an_always_miss_run_falls_short_of_the_hits_minimum() {
    let mut checker = fresh();
    published(&mut checker, 0, 2000);
    let floor = checker.floor(0);
    checker.decided(get(0, 0, floor), Fetched::Missing, &[]);
    assert_eq!((checker.reached.hits, checker.reached.misses), (0, 1));
    assert_eq!((checker.last, checker.first.get()), (None, None));
    for name in ["cluster-broad", "cluster-pressure", "cluster-long"] {
        let minima = shape(name).unwrap().minima;
        assert!(minima.hits > 0, "{name}");
        let reached = Reached {
            published: minima.published,
            hits: 0,
            misses: minima.hits,
            cross: 0,
            reused: minima.reused,
            healthy: minima.healthy,
            faults: minima.faults,
            ..Reached::default()
        };
        assert_eq!(
            super::short_of(&minima, &reached),
            Some("fewer exact reads than the profile requires"),
            "{name}"
        );
    }
}

/// A run whose fault phases issue no operation ends unsuccessful under the
/// broad minima: the healthy phases' probes publish and read at every
/// owner, and those reach no minimum.
#[test]
fn probes_alone_reach_no_minimum() {
    static PROBES_ONLY: Shape = Shape {
        name: "cluster-broad",
        owners: (2, 2),
        phase_ops: 0,
        faults: super::link_faults(0, 0, 0, 0),
        device: super::SOUND,
        sustained: false,
        minima: super::Minima {
            faults: 0,
            ..PROFILES[0].minima
        },
        ..PROFILES[0]
    };
    let (reached, failure, topology, done) = ran(&PROBES_ONLY, 7);
    assert_eq!(topology.owners, 2);
    assert!(done);
    assert_eq!(reached.healthy, 3);
    assert_eq!((reached.published, reached.hits, reached.cross), (0, 0, 0));
    assert_eq!(
        failure,
        Some(super::Failure::Unsuccessful(
            "fewer publications than the profile requires"
        ))
    );
}

/// Client 0 at one partition can hold a retiring upload's device-held
/// source slots beside the next upload's, so the `source_bytes` hold
/// covers the source slot pool its driver holds at that partition's
/// endpoint.
#[test]
fn the_source_bytes_hold_covers_the_source_slot_pool() {
    for shape in &PROFILES {
        let held = super::super::bundle::held_by(shape.name).unwrap();
        let (_, source_bytes) = held
            .iter()
            .find(|(key, _)| *key == "source_bytes")
            .copied()
            .unwrap();
        let slots = crate::net::put_tests::sources_on(shape.attach);
        let pool = u64::from(slots) * u64::from(crate::net::geometry::FRAGMENT_LEN);
        assert!(
            source_bytes >= pool,
            "{}: {source_bytes} < {pool}",
            shape.name
        );
        assert!(source_bytes >= u64::from(shape.largest()), "{}", shape.name);
    }
}

/// A four-owner draw of the broad profile, the top of its owner range,
/// finishes every phase with no failure on one world.
#[test]
fn a_four_owner_broad_run_heals_every_phase() {
    let shape = shape("cluster-broad").unwrap();
    let (_, ran) = first_root(100, "draws four owners and passes", |root| {
        let four = drawn_at(shape, root).1.owners == 4;
        four.then(|| unbroken(shape, root, &mut ()))
            .filter(|ran| ran.failure.is_none())
    });
    assert_eq!(ran.report.end, crate::sim::turn::End::Done);
    assert_eq!(ran.reached.healthy, u64::from(shape.phases));
    assert!(ran.puts <= shape.upload_attempts());
}

/// The stale-read control's violation reaches the bundle as a violating
/// terminal whose violation record names the freshness rule, and the
/// wrong-owner control's as one whose record names the routing rule. A
/// control's run whose plant takes no effect reaches the bundle as an
/// unsuccessful terminal under the no-effect rule. None of the three
/// counts. The drivers route a probe by the planted key function
/// too, so no wrong-owner root of two owners or more ends unsuccessful,
/// and the run without effect is the first stale-read root of 1 to 8 that
/// names the no-effect rule.
#[test]
fn control_bundles_record_their_violation_or_unsuccessful_terminal() {
    let traced_at = |name: &str, root: u64| {
        let manifest = raised(manifest(name, root));
        let closed = traced(admit(&manifest).unwrap(), Vec::new());
        load(&closed.sink, manifest.capacity().records()).unwrap()
    };
    let outcome = |loaded: &crate::sim::trace::Loaded| match loaded.terminal {
        Terminal::Complete { outcome, .. } => Some(outcome),
        Terminal::Infrastructure(_) => None,
    };
    for (name, rule) in [
        (
            "cluster-stale-read",
            rule!("a GET returned a version older than one collected or removed before it"),
        ),
        (
            "cluster-wrong-owner",
            rule!("a key was served from an owner its routing contract does not name"),
        ),
    ] {
        let violated = (1..=8)
            .map(|root| traced_at(name, root))
            .find(|loaded| outcome(loaded) == Some(Outcome::Violation))
            .unwrap_or_else(|| panic!("a {name} root violates"));
        assert!(!violated.terminal.counts(), "{name}");
        assert_eq!(
            violated.violation,
            Some(super::super::bundle::failure_code(
                &super::Failure::Violation(Obligation::History, rule)
            )),
            "the {name} bundle names its rule"
        );
    }
    let idle = (1..=8)
        .map(|root| traced_at("cluster-stale-read", root))
        .find(|loaded| unsuccessful_rule(loaded).as_deref() == Some(super::NO_EFFECT))
        .expect("the premise: the plant of a stale-read root of 1 to 8 takes no effect");
    assert_eq!(outcome(&idle), Some(Outcome::Unsuccessful));
    assert!(!idle.terminal.counts());
    assert_eq!(
        idle.violation, None,
        "a run without effect records no violation"
    );
}

/// Admission accepts a cluster profile only with its base scenario: an
/// encoded edit of its plan is refused.
#[test]
fn a_cluster_manifest_with_an_edited_scenario_is_refused() {
    let (profile, plan, _) = super::named("cluster-broad", 3).unwrap();
    let edit = super::super::replay::Edit::of(&profile, &plan);
    let base = manifest("cluster-broad", 3);
    assert!(admit(&base).is_ok());
    assert_eq!(
        admit(&base.with_scenario(edit.encode())).err(),
        Some(super::super::bundle::Refusal::Scenario)
    );
}

/// Each minimum fails a run that falls one short of it, under its own
/// rule, exactly as calibration and the summary read it, and keeps that
/// rule when every later minimum is short too, so the rules apply in the
/// order published, hits, cross, faults, healthy, reused; a run that meets
/// every minimum exactly passes.
#[test]
fn each_minimum_fails_a_run_one_short_of_it() {
    let minima = super::Minima {
        published: 2,
        hits: 2,
        cross: 2,
        faults: 2,
        healthy: 2,
        reused: 2,
    };
    let met = Reached {
        published: 2,
        hits: 2,
        cross: 2,
        faults: 2,
        healthy: 2,
        reused: 2,
        ..Reached::default()
    };
    assert_eq!(super::short_of(&minima, &met), None);
    type Lower = fn(&mut Reached);
    let cases: [(Lower, &str); 6] = [
        (
            |reached| reached.published -= 1,
            "fewer publications than the profile requires",
        ),
        (
            |reached| reached.hits -= 1,
            "fewer exact reads than the profile requires",
        ),
        (
            |reached| reached.cross -= 1,
            "no logical client read from two owners",
        ),
        (
            |reached| reached.faults -= 1,
            "fewer delivered faults than the profile requires",
        ),
        (
            |reached| reached.healthy -= 1,
            "fewer healed phases than the profile requires",
        ),
        (
            |reached| reached.reused -= 1,
            "fewer reused slots than the profile requires",
        ),
    ];
    for (at, (lower, rule)) in cases.iter().enumerate() {
        let mut short = met;
        lower(&mut short);
        assert_eq!(super::short_of(&minima, &short), Some(*rule));
        for (later, _) in &cases[at + 1..] {
            later(&mut short);
        }
        assert_eq!(
            super::short_of(&minima, &short),
            Some(*rule),
            "minimum {at}"
        );
    }
}

/// A complete read of bytes that name an owner the contract does not route
/// the key to, and one of bytes from the routed owner that reached the GET
/// through another owner, each fail the routing check.
#[test]
fn a_read_served_off_the_routing_contract_fails_the_routing_check() {
    let rule = rule!("a key was served from an owner its routing contract does not name");
    let mut checker = fresh();
    let version = checker.next_version(1).unwrap();
    checker.invoked(1, 0, 2000);
    checker.published(1, version, false);
    let off_route = Judged {
        owner: Some(0),
        endpoint: Some(0),
        ..get(0, 1, 0)
    };
    checker.decided(off_route, Fetched::Complete, &content(1, version, 0, 2000));
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(Obligation::History, rule)),
        "bytes written at an owner the contract does not name"
    );
    let mut checker = fresh();
    let version = published(&mut checker, 1, 2000);
    checker.decided(off_route, Fetched::Complete, &content(1, version, 1, 2000));
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(Obligation::History, rule)),
        "the routed owner's bytes returned by another owner"
    );
}

/// An invalidation that removed a version its owner reported as not
/// published contradicts the report, whichever comes first.
#[test]
fn a_removed_version_reported_as_not_published_fails_the_history_check() {
    let rule = rule!("an owner reported a version an invalidation removed as not published");
    for report_first in [false, true] {
        let mut checker = fresh();
        let version = checker.next_version(1).unwrap();
        checker.invoked(1, 1, 2000);
        if report_first {
            checker.unpublished(1, version, None);
            assert_eq!(checker.first.get(), None);
        }
        checker.invalidated(1, version, false);
        if !report_first {
            assert_eq!(checker.first.get(), None);
            checker.unpublished(1, version, None);
        }
        assert_eq!(
            checker.first.get(),
            Some(super::Failure::Violation(Obligation::History, rule)),
            "report first {report_first}"
        );
    }
}

/// A passing window cut keeps an upload whose outcome is still to be
/// reported, though an invalidation raised the floor past it, and retires
/// the older upload below it: the held upload's later report as not
/// published still contradicts the removal, and a cut without it on the
/// frontier retires it too.
#[test]
fn a_cut_keeps_a_held_upload_checkable() {
    let rule = rule!("an owner reported a version an invalidation removed as not published");
    let shape = shape("cluster-broad").unwrap();
    for held in [true, false] {
        let uploading = held.then_some((1, 1));
        let mut world = bare_world(
            shape,
            vec![Box::new(Audited(
                Verdict::Pass,
                uploading,
                Vec::new(),
                false,
            ))],
        );
        assert_eq!(published(&mut world.checker, 1, 2000), 0);
        let version = world.checker.next_version(1).unwrap();
        assert_eq!(version, 1);
        world.checker.invoked(1, 1, 2000);
        world.checker.invalidated(1, version, false);
        assert_eq!(world.checker.floor(1), version + 1);
        world.cut();
        let event = world.window_events.last().unwrap();
        assert_eq!(event.payload[super::WINDOW_VERDICT], 1, "held {held}");
        assert!(
            !world.checker.keys[1].uploads.contains_key(&0),
            "held {held}"
        );
        assert_eq!(
            world.checker.keys[1].retired_below,
            if held { 1 } else { 2 },
            "held {held}"
        );
        assert_eq!(
            world.checker.keys[1].uploads.contains_key(&version),
            held,
            "held {held}"
        );
        if held {
            world.checker.unpublished(1, version, None);
            assert_eq!(
                world.checker.first.get(),
                Some(super::Failure::Violation(Obligation::History, rule))
            );
        }
    }
}

/// An incomplete GET whose bytes are a prefix of an object of a version a
/// window cut retired fails as a read the GET could not make, as the whole
/// history fails it; the same prefix with a changed payload byte fails the
/// bytes check.
#[test]
fn an_incomplete_read_of_a_retired_version_fails_as_the_whole_history_does() {
    let mut checker = fresh();
    let versions: Vec<u32> = (0..3).map(|_| published(&mut checker, 1, 2000)).collect();
    checker.compact(&[]);
    assert!(!checker.keys[1].uploads.contains_key(&versions[0]));
    checker.decided(
        get(1, 1, versions[2]),
        Fetched::Incomplete(Status::OwnerUnavailable),
        &content(1, versions[0], 1, 2000)[..100],
    );
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an incomplete GET exposed bytes of a version or owner it could not read")
        ))
    );
    let mut checker = fresh();
    let versions: Vec<u32> = (0..3).map(|_| published(&mut checker, 1, 2000)).collect();
    checker.compact(&[]);
    let mut changed = content(1, versions[0], 1, 2000)[..100].to_vec();
    changed[50] ^= 1;
    checker.decided(
        get(1, 1, versions[2]),
        Fetched::Incomplete(Status::OwnerUnavailable),
        &changed,
    );
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::Bytes,
            rule!("an incomplete GET exposed bytes no one upload of its key wrote")
        ))
    );
}

/// An incomplete GET whose bytes start only an upload its owner reported
/// as not published fails the history check, as a complete read of it
/// does.
#[test]
fn an_incomplete_read_of_a_version_reported_as_not_published_fails_the_history_check() {
    let mut checker = fresh();
    let version = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.unpublished(1, version, None);
    checker.decided(
        get(0, 1, 0),
        Fetched::Incomplete(Status::OwnerUnavailable),
        &content(1, version, 1, 2000)[..1500],
    );
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("a GET returned a version its owner reported as not published")
        ))
    );
}

/// The stale-read plant swaps a complete read of a recorded upload for the
/// newest older publication of its key, and leaves bytes naming a key or
/// version the checker never recorded, or a recorded version at another
/// length, as they are.
#[test]
fn the_stale_read_plant_swaps_only_recorded_versions() {
    let mut checker = fresh();
    let older = published(&mut checker, 1, 2000);
    let newer = published(&mut checker, 1, 3000);
    assert_eq!(
        checker.older_publication(&content(1, newer, 1, 3000)),
        Some(content(1, older, 1, 2000))
    );
    assert_eq!(checker.older_publication(&content(1, older, 1, 2000)), None);
    assert_eq!(checker.older_publication(&content(9, 1, 1, 2000)), None);
    assert_eq!(checker.older_publication(&content(1, 7, 1, 2000)), None);
    assert_eq!(
        checker.older_publication(&content(1, 2, 1, 2000)),
        None,
        "the first version no upload took"
    );
    assert_eq!(
        checker.older_publication(&content(1, newer, 1, 2000)),
        None,
        "a recorded version at another length"
    );
    assert_eq!(
        checker.older_publication(&content(1, newer, 0, 3000)),
        None,
        "a recorded version as sent to another owner"
    );
    let failed = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.unpublished(1, failed, None);
    assert_eq!(
        checker.older_publication(&content(1, failed, 1, 2000)),
        None,
        "a version its owner reported as not published"
    );
}

/// A cell whose probe passes but whose finished work keeps its resources,
/// while its links hold a device reference or after they hold none.
struct Held {
    retired: bool,
    reclaimed: bool,
    returning: bool,
    /// What [`super::Cell::late`] reports.
    late: bool,
}

impl super::Cell for Held {
    fn late(&self) -> bool {
        self.late
    }
    fn runnable(&self, _: u64, _: &mut Vec<crate::sim::choice::Candidate>) {}
    fn next_due(&self, _: u64) -> Option<u64> {
        None
    }
    fn advance(&mut self, _: u64, _: &Checker) {}
    fn check(&mut self, _: &Checker) {}
    fn apply(
        &mut self,
        _: &crate::sim::choice::Candidate,
        _: u64,
        _: &mut Checker,
        _: Plant,
    ) -> u64 {
        super::REFUSED
    }
    fn get(&mut self, _: usize, _: u8, _: (u32, u32), _: bool, _: u64) -> u64 {
        super::REFUSED
    }
    fn put(&mut self, _: u8, _: u32, _: Vec<u8>, _: bool, _: u64) -> u64 {
        super::REFUSED
    }
    fn invalidate(&mut self, _: u8, _: u64, _: &mut Checker, _: Plant) -> u64 {
        super::REFUSED
    }
    fn cancellable(&self, _: usize, _: u8) -> bool {
        false
    }
    fn cancel(&mut self, _: usize, _: u8, _: u64) -> u64 {
        super::REFUSED
    }
    fn set_faults(
        &mut self,
        _: crate::net::link::Faults,
        _: super::DeviceFaults,
        _: crate::net::link::TxRelease,
    ) {
    }
    fn returning(&self) -> bool {
        self.returning
    }
    fn active(&self, _: usize) -> bool {
        true
    }
    fn pending(&self, _: usize) -> usize {
        0
    }
    fn uploading(&self) -> bool {
        false
    }
    fn idle(&self) -> bool {
        true
    }
    fn retired(&mut self) -> bool {
        self.retired
    }
    fn reclaimed(&self) -> bool {
        self.reclaimed
    }
    fn take_probe(&mut self) -> Option<(UploadOutcome, Option<u32>)> {
        None
    }
    fn fills_stopped(&self) -> bool {
        false
    }
    fn take_collected(&mut self) -> super::Collected {
        super::Collected::Absent
    }
    fn audits(&mut self, _: &mut Vec<crate::sim::trace::Event>) {}
    fn absorb(&mut self) {}
    fn verdict(&self) -> crate::net::audit::Verdict {
        crate::net::audit::Verdict::Pass
    }
    fn take_draw_errors(&mut self) {}
    fn defect(&self) -> Option<crate::sim::turn::Defect> {
        None
    }
    fn set_clocks(&self, _: u64) {}
    fn injected(&self) -> u64 {
        0
    }
    fn applied(&self) -> super::Applied {
        super::Applied::default()
    }
    fn rest(&mut self, _: u64) {}
    fn outstanding(&self, _: &mut Vec<(u8, u32)>) {}
    fn uploading_version(&self) -> Option<(u8, u32)> {
        None
    }
    fn compact(&mut self, _: &Checker) -> usize {
        0
    }
    fn kept(&self) -> usize {
        0
    }
    fn peaks(&self) -> (usize, usize) {
        (0, 0)
    }
    fn leak(&mut self) {}
    fn corrupt(&mut self, _: u8) -> bool {
        false
    }
}

/// A healed owner whose probe read its fresh version but that keeps a
/// decided request unretired, or a source slot or upload held, once its
/// links hold no device reference, ends the run unsuccessful.
#[test]
fn a_healed_owner_that_keeps_finished_work_ends_the_run_unsuccessful() {
    for (retired, reclaimed) in [(false, true), (true, false)] {
        let mut world = held_world(Held {
            retired,
            reclaimed,
            returning: false,
            late: false,
        });
        world.settle(0);
        assert_eq!(world.phase, super::Phase::Done);
        assert_eq!(
            world.checker.first.get(),
            Some(super::Failure::Unsuccessful(
                "a healed owner kept the resources of finished work"
            )),
            "retired {retired}, reclaimed {reclaimed}"
        );
    }
}

/// Stand-in clients whose driver names a turn at every instant, as a
/// driver does while an ended request of its engine waits to retire.
struct Turning;

impl super::Logical for Turning {
    fn runnable(&self, _: u64, out: &mut Vec<crate::sim::choice::Candidate>) {
        out.push(super::candidate(super::CLIENT_POLL, 0, 0, 0, 0, 0));
    }

    fn next_due(&self, now: u64) -> Option<u64> {
        Some(now + super::super::LINK_TURN_US)
    }

    fn turn(&mut self, _: usize, _: u64) -> u64 {
        0
    }
}

/// A request that never retires fails the run under the resource rule
/// while a driver goes on naming turns. The owner keeps a decided request
/// unretired with its links clear, and the clients name a turn at every
/// instant: the judgment waits inside [`super::RETIRE_WAIT_US`] of the
/// run's clock and ends the run unsuccessful at its end. A judgment that
/// waited for as long as a driver named a turn would leave the world at
/// its probe read with no failure, for a limit of the run to end
/// inconclusive.
#[test]
fn a_request_that_never_retires_fails_the_resource_rule_while_a_driver_names_turns() {
    let mut world = held_world(Held {
        retired: false,
        reclaimed: true,
        returning: false,
        late: false,
    });
    world.clients = Box::new(Turning);
    let reading = world.phase;
    for now in [0, super::RETIRE_WAIT_US - 1] {
        world.settle(now);
        assert_eq!(
            (world.phase, world.checker.first.get()),
            (reading, None),
            "the judgment waits at {now}"
        );
    }
    world.settle(super::RETIRE_WAIT_US);
    assert_eq!(
        (world.phase, world.checker.first.get()),
        (
            super::Phase::Done,
            Some(super::Failure::Unsuccessful(
                "a healed owner kept the resources of finished work"
            ))
        ),
        "the wait's span ends the run under the resource rule"
    );
}

/// A healed owner that holds a source slot or an upload with every request
/// retired is judged in the settlement that finds its links clear, also
/// while a driver names a turn at every instant. No request of a driver's
/// table holds what such an owner keeps, so no turn frees it, and the run
/// ends unsuccessful under the resource rule at once. A judgment that
/// gave this owner the wait of an unretired request would leave the world
/// at its probe read with no failure for [`super::RETIRE_WAIT_US`].
#[test]
fn a_slot_kept_with_every_request_retired_is_judged_at_once_while_a_driver_names_turns() {
    let mut world = held_world(Held {
        retired: true,
        reclaimed: false,
        returning: false,
        late: false,
    });
    world.clients = Box::new(Turning);
    world.settle(0);
    assert_eq!(
        (world.phase, world.checker.first.get()),
        (
            super::Phase::Done,
            Some(super::Failure::Unsuccessful(
                "a healed owner kept the resources of finished work"
            ))
        ),
        "the judgment of a kept slot waits for no turn"
    );
}

/// A client keeps an upload's source slot while a link holds a device
/// reference to it. A healed owner in that state stays at its probe read
/// with no failure, so the resource judgment runs once the links hold no
/// reference.
#[test]
fn a_healed_owner_waits_for_its_links_before_the_resource_judgment() {
    for (retired, reclaimed) in [(false, true), (true, false)] {
        let mut world = held_world(Held {
            retired,
            reclaimed,
            returning: true,
            late: false,
        });
        let reading = world.phase;
        world.settle(0);
        assert_eq!(world.phase, reading);
        assert_eq!(
            world.checker.first.get(),
            None,
            "retired {retired}, reclaimed {reclaimed}"
        );
    }
}

/// The leak plant acts at the healed probe that judges the resources of
/// the owner holding the leaked request, whether or not that judgment
/// fails: a probe that finds nothing kept still counts the plant as
/// acted, so a resource check that misses the leak ends the run under
/// [`UNSEEN`](super::UNSEEN). A probe that waits for its links, and one
/// of an owner that holds no leaked request, leave the plant idle.
#[test]
fn a_leak_acts_at_the_resource_judgment_of_its_owner() {
    for (leaked, kept, returning, acted) in [
        (Some(0), false, false, true),
        (Some(0), true, false, true),
        (Some(0), true, true, false),
        (Some(1), false, false, false),
        (None, false, false, false),
    ] {
        let mut world = held_world(Held {
            retired: !kept,
            reclaimed: true,
            returning,
            late: false,
        });
        world.checker.leaked = leaked;
        world.settle(0);
        assert_eq!(
            world.checker.acted, acted,
            "leaked {leaked:?}, kept {kept}, returning {returning}"
        );
    }
}

/// The control that starts the version counter at its end takes effect
/// when the counter refuses an upload. A probe upload of a key whose
/// counter ended is refused, ends the run under the counter's rule and
/// counts the plant as acted, so a refusal that recorded no failure would
/// end the run under [`UNSEEN`](super::UNSEEN).
#[test]
fn a_refused_upload_at_the_counters_end_counts_the_plant_as_acted() {
    let mut world = held_world(Held {
        retired: true,
        reclaimed: true,
        returning: false,
        late: false,
    });
    world.phase = super::Phase::Probing {
        owner: 0,
        attempt: 0,
        probe: super::Probe::Start,
    };
    world.checker.keys[0].next = None;
    assert_eq!(world.probe_step(0), super::REFUSED);
    assert_eq!(
        world.checker.first.get(),
        Some(super::Failure::Unsuccessful(
            "a key's version counter reached its end"
        ))
    );
    assert_eq!(world.phase, super::Phase::Done);
    assert!(world.checker.acted, "the counter refused an upload");
}

/// A one-owner world at its probe read of version 0, which the checker
/// recorded as read, over `cell`.
fn held_world(cell: Held) -> super::Cluster<'static> {
    let topology = Topology {
        owners: 1,
        keys: 1,
        hot: 0,
    };
    let probing = super::Phase::Probing {
        owner: 0,
        attempt: 0,
        probe: super::Probe::Reading(Some(0)),
    };
    let cells: Vec<Box<dyn super::Cell>> = vec![Box::new(cell)];
    let mut world = world(
        shape("cluster-broad").unwrap(),
        topology,
        cells,
        checker(1, 1),
        probing,
    );
    world.checker.last = Some((0, 0, 0));
    world
}

/// An owner whose index binds a version it reported as not published, one
/// an invalidation removed, or one its own acknowledged INVALIDATE covers,
/// fails its next stopped boundary, with no GET of the key.
#[test]
fn a_binding_of_a_version_reported_as_not_published_fails_the_boundary_check() {
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut bound = false;
    super::partitioned(
        (&setups[..1], &draws, false),
        (4096, crate::net::link::UNBOUNDED),
        crate::net::driver::key_number,
        &mut |mut cells, mut clients| {
            let cell = &mut cells[0];
            let mut checker = checker(1, 1);
            let subject = |now| (Plant::None, now);
            let now = driven(
                (&mut *cell, &mut *clients),
                &mut checker,
                subject(0),
                |_| true,
                |cell, _| cell.active(0),
            );
            let object = content(0, 0, 0, 2000);
            assert_eq!(cell.put(0, 0, object, false, now), super::APPLIED);
            checker.invoked(0, 0, 2000);
            let now = driven(
                (&mut *cell, &mut *clients),
                &mut checker,
                subject(now),
                |_| true,
                |cell, _| !cell.uploading(),
            );
            assert!(
                checker.keys[0].uploads[&0].published,
                "the upload published"
            );
            cell.advance(now, &checker);
            assert_eq!(checker.first.get(), None);
            let rules = [
                rule!("an owner binds a version it reported as not published"),
                rule!("an owner binds a version an invalidation removed"),
            ];
            for (removed, rule) in [false, true].into_iter().zip(rules) {
                let mut judged = self::checker(1, 1);
                judged.keys = checker.keys.clone();
                let upload = judged.keys[0].uploads.get_mut(&0).unwrap();
                upload.no_effect = !removed;
                upload.removed = removed;
                cell.advance(now, &judged);
                assert_eq!(
                    judged.first.get(),
                    Some(super::Failure::Violation(Obligation::History, rule))
                );
            }
            // The bound version covered by its owner's acknowledged
            // INVALIDATE fails the boundary. Another owner's
            // acknowledgment covers nothing of it: that acknowledgment is
            // the routing rule's violation.
            let mut judged = self::checker(1, 1);
            judged.keys = checker.keys.clone();
            assert!(!judged.acknowledged(0, 0, Some(1)));
            assert_eq!(
                (judged.first.get(), judged.keys[0].uploads[&0].covered),
                (
                    Some(super::Failure::Violation(
                        Obligation::History,
                        rule!("a key was served from an owner its routing contract does not name")
                    )),
                    false
                ),
                "another owner's acknowledgment"
            );
            let mut judged = self::checker(1, 1);
            judged.keys = checker.keys.clone();
            assert!(judged.acknowledged(0, 0, Some(0)));
            cell.advance(now, &judged);
            assert_eq!(
                judged.first.get(),
                Some(super::Failure::Violation(
                    Obligation::History,
                    rule!("an owner binds a version an acknowledged invalidation covered")
                ))
            );
            bound = true;
        },
    );
    assert!(bound);
}

/// An invalidation that removed bytes naming a version no upload of the
/// key took fails the bytes check, and leaves the floor and the
/// invalidation count as they were.
#[test]
fn a_removal_of_an_unrecorded_version_fails_the_bytes_check() {
    let mut checker = fresh();
    published(&mut checker, 1, 2000);
    let floor = checker.floor(1);
    checker.invalidated(1, 5, false);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::Bytes,
            rule!("an invalidation removed bytes no upload of its key wrote")
        ))
    );
    assert_eq!(checker.floor(1), floor);
    assert_eq!(checker.reached.invalidated, 0);
}

/// `recorded` names an upload's version for exactly the object [`content`]
/// builds for its key, version, owner and length, and `None` for a
/// mismatch in any of the four.
#[test]
fn recorded_bytes_name_their_upload_exactly() {
    let mut checker = fresh();
    let version = published(&mut checker, 1, 2000);
    let owner = 1;
    assert_eq!(
        checker.recorded(1, &content(1, version, owner, 2000)),
        Some(version)
    );
    assert_eq!(checker.recorded(0, &content(1, version, owner, 2000)), None);
    assert_eq!(
        checker.recorded(1, &content(1, version, owner + 1, 2000)),
        None
    );
    assert_eq!(checker.recorded(1, &content(1, version, owner, 1999)), None);
    assert_eq!(
        checker.recorded(1, &content(1, version + 1, owner, 2000)),
        None
    );
}

/// A removal report agrees with the index only when it names the exact
/// allocation, slot and incarnation, that the index bound when the call
/// began; a removal while the index bound the key to none passes, as one
/// of another key sharing its fingerprint.
#[test]
fn a_removal_must_name_the_allocation_the_index_bound() {
    let bound = AllocationId::new(SlotIndex(3), 7);
    let checker = fresh();
    checker.removal(Some(bound), bound);
    assert_eq!(checker.first.get(), None);
    checker.removal(None, bound);
    assert_eq!(checker.first.get(), None, "no binding");
    for (before, case) in [
        (Some(AllocationId::new(SlotIndex(4), 7)), "another slot"),
        (
            Some(AllocationId::new(SlotIndex(3), 8)),
            "another incarnation",
        ),
    ] {
        let checker = fresh();
        checker.removal(before, bound);
        assert_eq!(
            checker.first.get(),
            Some(super::Failure::Violation(
                Obligation::History,
                rule!("an owner reported removing an allocation its index did not bind")
            )),
            "{case}"
        );
    }
}

/// An index may bind neither an upload its owner reported as not published,
/// nor one an invalidation removed, nor one older than a publication of the
/// key at the same owner; an older upload of the key at another owner, and
/// the newest publication, pass.
#[test]
fn the_binding_rule_refuses_unpublished_removed_and_superseded_versions() {
    let mut checker = fresh();
    let older = published(&mut checker, 1, 2000);
    let newer = published(&mut checker, 1, 2000);
    assert_eq!(checker.binding_rule(1, newer, 1), None);
    assert_eq!(
        checker.binding_rule(1, older, 1),
        Some(rule!(
            "an owner binds a version older than one it published"
        ))
    );
    assert_eq!(
        checker.binding_rule(1, older, 0),
        None,
        "another owner's upload"
    );
    assert_eq!(
        checker.binding_rule(1, 9, 1),
        None,
        "a version no upload took"
    );
    let failed = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    checker.unpublished(1, failed, None);
    assert_eq!(
        checker.binding_rule(1, failed, 1),
        Some(rule!(
            "an owner binds a version it reported as not published"
        ))
    );
    checker.keys[1].uploads.get_mut(&newer).unwrap().removed = true;
    assert_eq!(
        checker.binding_rule(1, newer, 1),
        Some(rule!("an owner binds a version an invalidation removed"))
    );
    checker.keys[1].uploads.get_mut(&newer).unwrap().covered = true;
    assert_eq!(
        checker.binding_rule(1, newer, 1),
        Some(rule!("an owner binds a version an invalidation removed")),
        "a removed version an acknowledgment also covers"
    );
}

/// An INVALIDATE an owner acknowledged covers each upload of its key to
/// that owner up to the version it names, published or still running, so
/// the owner's index may bind none of them. An upload above that version,
/// taken before or after the acknowledgment, stays bindable. Another
/// owner's acknowledgment is the routing rule's violation: it covers no
/// upload, raises no floor and earns no count. A covered upload
/// that was running may end as not published with no failure.
#[test]
fn the_binding_rule_refuses_versions_an_acknowledged_invalidate_covers() {
    let covered = Some(rule!(
        "an owner binds a version an acknowledged invalidation covered"
    ));
    let mut checker = fresh();
    let first = published(&mut checker, 1, 2000);
    let running = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    let above = checker.next_version(1).unwrap();
    checker.invoked(1, 1, 2000);
    assert_eq!(checker.binding_rule(1, running, 1), None);
    let mut other = fresh();
    other.keys = checker.keys.clone();
    assert!(!other.acknowledged(1, running, Some(0)));
    assert_eq!(
        (
            other.first.get(),
            other.binding_rule(1, running, 1),
            other.floor(1),
            other.reached.invalidated,
        ),
        (
            Some(super::Failure::Violation(
                Obligation::History,
                rule!("a key was served from an owner its routing contract does not name")
            )),
            None,
            checker.floor(1),
            0,
        ),
        "another owner's acknowledgment"
    );
    assert!(checker.acknowledged(1, running, Some(1)));
    for version in [first, running] {
        assert_eq!(
            checker.binding_rule(1, version, 1),
            covered,
            "version {version}"
        );
    }
    assert_eq!(
        checker.binding_rule(1, above, 1),
        None,
        "a version above the one the INVALIDATE named"
    );
    let later = published(&mut checker, 1, 2000);
    assert_eq!(checker.binding_rule(1, later, 1), None);
    checker.unpublished(1, running, None);
    assert_eq!(checker.first.get(), None);
}

/// A publication collected while the index binds its own version passes
/// and names the binding as the upload's; one collected while the index
/// binds another version or bytes no upload of the key wrote fails, and an
/// index that binds none passes.
#[test]
fn a_collected_publication_must_be_the_version_its_index_binds() {
    let rule = rule!("an owner reported a publication while its index binds another version");
    let mut checker = fresh();
    let older = published(&mut checker, 1, 2000);
    let version = published(&mut checker, 1, 2000);
    assert!(checker.collected(1, version, 1, Some(Some(version))));
    assert!(!checker.collected(1, version, 1, None));
    assert_eq!(checker.first.get(), None);
    for bound in [Some(older), None] {
        let mut checker = fresh();
        published(&mut checker, 1, 2000);
        let version = published(&mut checker, 1, 2000);
        assert!(!checker.collected(1, version, 1, Some(bound)));
        assert_eq!(
            checker.first.get(),
            Some(super::Failure::Violation(Obligation::History, rule)),
            "bound {bound:?}"
        );
    }
}

/// An invalidation that removes a version an earlier invalidation already
/// removed shows the index bound it again, a violation.
#[test]
fn a_second_removal_of_one_version_fails_the_history_check() {
    let mut checker = fresh();
    let version = published(&mut checker, 1, 2000);
    checker.invalidated(1, version, false);
    assert_eq!(checker.first.get(), None);
    checker.invalidated(1, version, false);
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an owner binds a version an invalidation removed")
        ))
    );
}

/// An incomplete GET at the key's routed owner whose prefix names only an
/// upload sent to another owner fails the readability check.
#[test]
fn a_routed_incomplete_read_of_another_owners_upload_fails_the_history_check() {
    let mut checker = fresh();
    let version = checker.next_version(1).unwrap();
    checker.invoked(1, 0, 2000);
    checker.published(1, version, false);
    checker.decided(
        get(0, 1, 0),
        Fetched::Incomplete(Status::OwnerUnavailable),
        &content(1, version, 0, 2000)[..1500],
    );
    assert_eq!(
        checker.first.get(),
        Some(super::Failure::Violation(
            Obligation::History,
            rule!("an incomplete GET exposed bytes of a version or owner it could not read")
        ))
    );
}

/// Every workload code a cluster candidate carries names its operation
/// in the narrative's cluster world, beside the candidate's cell, client,
/// argument, key and slot. Codes 5 and 6 are written by no run from
/// generator version 5 on, and a bundle recorded before that version
/// carries them: the narrative names them `prepare` and `supply`.
#[test]
fn every_cluster_candidate_names_its_operation() {
    use super::{
        CANCEL, CLIENT_POLL, COVER, GET, INVALIDATE, OUTCOME, OWNER_POLL, PROBE, PUT, READ,
        SERVICE, candidate,
    };
    use crate::net::world_tests::narrate::{World, tests::turn_line};
    for (code, name) in [
        (OWNER_POLL, "owner-poll"),
        (CLIENT_POLL, "client-poll"),
        (SERVICE, "service"),
        (READ, "read"),
        (5, "prepare"),
        (6, "supply"),
        (OUTCOME, "outcome"),
        (PROBE, "probe"),
        (COVER, "cover"),
        (GET, "get"),
        (PUT, "put"),
        (INVALIDATE, "invalidate"),
        (CANCEL, "cancel"),
    ] {
        let line = turn_line(World::Cluster, candidate(code, 1, 1, 0x0102, 3, 2).0, 1);
        let fields = format!("domain=Workload code={name} cell=1 client=1 arg=258 key=3 slot=2 ");
        assert!(line.contains(&fields), "{line}");
    }
}

/// Each turn of a recorded cluster run records the result its action
/// collected from a client: a READ turn's decided GET at that turn's
/// client and owner, an OUTCOME turn's upload at client 0 and that owner,
/// the very upload result its outcome word names, a status exactly for a
/// result that carries one, and nothing at any other turn, so no turn
/// carries an earlier turn's result. The misses and refused GETs the
/// coverage event counts equal the missing and refused results the turns
/// record, and its hits and publications are among the complete reads and
/// published uploads. At a full share, a GET waits behind a draining GET record of its peer, ends the GET occupying its wire slot, or is refused with `RequestPressure`, as it is where its peer's draining records are no more than its waiting GETs.
#[test]
fn cluster_turns_record_the_results_their_reads_and_outcomes_collected() {
    type Seen = [u64; 11];
    let records = |profile, last, premise, holds: fn(&Seen) -> bool| {
        let seen = |root| Some(cluster_observations(profile, root)).filter(holds);
        first_root(last, premise, seen).0
    };
    records(
        "cluster-broad",
        40,
        "records an exact read and a publication",
        |seen| seen[1] > 0 && seen[6] > 0,
    );
    records(
        "cluster-broad",
        40,
        "records a failed GET and no refused one",
        |seen| seen[3] == 0 && seen[4] > 0,
    );
    records(
        "cluster-broad",
        2_000,
        "records a refused GET, a failed GET and a failed upload",
        |seen| seen[3] > 0 && seen[4] > 0 && seen[7] > 0,
    );
    let refused = |seen: &Seen| seen[3] > 0;
    let root = records(
        "cluster-pressure",
        40,
        "records a GET its owner refused",
        refused,
    );
    let pressed = traced(
        admit(&manifest("cluster-pressure", root)).unwrap(),
        Vec::new(),
    );
    assert!(pressed.terminal.counts(), "{:?}", pressed.terminal);
}

/// The count of each observation variant the turns of `profile`'s run at
/// `root` record, after checking each turn's observation against its
/// candidate and outcome word and the coverage event against the counts.
fn cluster_observations(profile: &str, root: u64) -> [u64; 11] {
    use crate::sim::choice::Domain;
    use crate::sim::trace::Tag;
    let closed = traced(admit(&manifest(profile, root)).unwrap(), Vec::new());
    let loaded = load(&closed.sink, u64::MAX).unwrap();
    let mut seen = [0u64; 11];
    let turns = closed.sink.as_chunks::<48>().0.iter();
    for record in turns.filter(|record| record[0] == Tag::Turn as u8) {
        let (candidate, observation) = (&record[12..28], &record[36..48]);
        let workload = candidate[0] == Domain::Workload as u8;
        let named = [
            observation[3],
            observation[4],
            observation[5],
            observation[6],
        ];
        let (code, client, cell) = (candidate[1], candidate[3], candidate[2]);
        match observation[0] {
            0 => {}
            1..=5 => assert!(workload && code == super::READ && named == [client, 0, cell, 0]),
            6..=9 => assert!(workload && code == super::OUTCOME && named == [0, 0, cell, 0]),
            other => panic!("turn variant {other}: {observation:?}"),
        }
        let word = u64::from_le_bytes(record[28..36].try_into().unwrap());
        if workload && code == super::OUTCOME {
            let expected = if word == super::REFUSED { 0 } else { 5 + word };
            assert_eq!(u64::from(observation[0]), expected, "{record:?}");
        }
        let status = u16::from_le_bytes([observation[1], observation[2]]);
        match observation[0] {
            3..=5 | 7 => assert!(Status::from_wire(status).is_some(), "{observation:?}"),
            _ => assert_eq!(status, 0, "{observation:?}"),
        }
        assert!(observation[7..].iter().all(|&byte| byte == 0));
        seen[usize::from(observation[0])] += 1;
    }
    let coverage = loaded
        .events
        .iter()
        .rfind(|event| event.kind == super::COVERAGE);
    let (_, counts) = super::coverage_of(coverage.unwrap());
    let count = |name: &str| {
        u64::from(
            counts[super::Reached::NAMES
                .iter()
                .position(|known| *known == name)
                .unwrap()],
        )
    };
    assert_eq!(count("misses"), seen[2], "{seen:?}");
    assert_eq!(count("refused"), seen[3] + seen[4] + seen[5], "{seen:?}");
    assert!(count("hits") <= seen[1], "{seen:?}");
    assert!(count("published") <= seen[6], "{seen:?}");
    seen
}

/// A cluster turn's outcome names what the cluster's producer records: a
/// refusal for each operation `acted` counts as refused at 0, a count for
/// owner polls, service and coverage writes, a client poll's packed
/// received and sent counts, and a collected upload outcome as its number.
/// The outcomes of codes 5 and 6, the prepare and the supply of a bundle
/// recorded before generator version 5, read as a refusal at 0 and as
/// their number above it.
#[test]
fn every_cluster_outcome_names_its_producers_meaning() {
    use super::{
        APPLIED, CANCEL, CLIENT_POLL, COVER, GET, INVALIDATE, OUTCOME, OWNER_POLL, PROBE, PUT,
        READ, REFUSED, SERVICE, candidate,
    };
    use crate::net::world_tests::narrate::{World, tests::turn_line};
    let line = |code, outcome| turn_line(World::Cluster, candidate(code, 1, 0, 0, 3, 2).0, outcome);
    for code in [READ, 5, 6, OUTCOME, PROBE, GET, PUT, INVALIDATE, CANCEL] {
        assert!(
            line(code, REFUSED).ends_with(" outcome=refused"),
            "{}",
            line(code, REFUSED)
        );
        assert!(
            line(code, APPLIED).ends_with(" outcome=1"),
            "{}",
            line(code, APPLIED)
        );
    }
    for code in [OWNER_POLL, SERVICE, COVER] {
        assert!(line(code, 0).ends_with(" outcome=0"), "{}", line(code, 0));
    }
    let polled = line(CLIENT_POLL, 3 | 5 << 32);
    assert!(polled.ends_with(" received=3 sent=5"), "{polled}");
}

/// Each cluster profile's minima hold the values its recorded bundles were
/// judged under. The configuration record leaves the minima out, and a
/// narrative derives a recorded run's shortfall from this build's minima
/// for the profile the record names, so changing a profile's minima also
/// takes a new `GENERATOR`, and this table with it.
#[test]
fn every_profiles_minima_stay_pinned_to_its_generator() {
    let minima: Vec<(&str, [u64; 6])> = PROFILES
        .iter()
        .map(|shape| {
            let m = shape.minima;
            let values = [m.published, m.hits, m.cross, m.faults, m.healthy, m.reused];
            (shape.name, values)
        })
        .collect();
    assert_eq!(super::GENERATOR, 7, "a new generator pins its minima here");
    assert_eq!(
        minima, PINNED_MINIMA,
        "a changed minimum takes a new GENERATOR"
    );
}
/// Each cluster profile's published, hits, cross, faults, healthy and
/// reused minima under `GENERATOR` 7.
const PINNED_MINIMA: [(&str, [u64; 6]); 21] = [
    ("cluster-broad", [4, 1, 0, 1, 3, 0]),
    ("cluster-pressure", [10, 4, 1, 1, 2, 1]),
    ("cluster-wrong-owner", [0; 6]),
    ("cluster-stale-read", [0; 6]),
    ("cluster-long", [1000, 100, 1, 500, 731, 1]),
    ("cluster-late-stale", [0; 6]),
    ("cluster-late-leak", [0; 6]),
    ("cluster-late-corrupt", [0; 6]),
    ("cluster-version-end", [0; 6]),
    ("cluster-swarm", [0; 6]),
    ("cluster-swarm-wrong-owner", [0; 6]),
    ("cluster-swarm-stale-read", [0; 6]),
    ("cluster-swarm-late-stale", [0; 6]),
    ("cluster-swarm-leak", [0; 6]),
    ("cluster-swarm-corrupt", [0; 6]),
    ("cluster-swarm-misread", [0; 6]),
    ("cluster-swarm-unremoved", [0; 6]),
    ("cluster-order-1", [0; 6]),
    ("cluster-order-2", [0; 6]),
    ("cluster-order-3", [0; 6]),
    ("cluster-extent", [6, 8, 4, 1, 2, 2]),
];

/// The broad profile with sound links, no invalidations, no cancels and
/// no minima, over `device`, its fault phases sustained or not.
const fn on_device(device: super::DeviceFaults, sustained: bool) -> Shape {
    Shape {
        name: "cluster-broad",
        faults: super::link_faults(0, 0, 0, 0),
        device,
        sustained,
        invalidate: false,
        cancel: false,
        minima: super::NO_MINIMA,
        ..PROFILES[0]
    }
}

/// The run of `shape` from `root`, which must pass every check and audit
/// and heal after each of its phases.
fn healed(shape: &'static Shape, root: u64) -> Reached {
    healed_run(shape, root).reached
}

/// [`healed`], returning the whole run.
fn healed_run(shape: &'static Shape, root: u64) -> super::Ran {
    let ran = run_root(shape, root);
    assert_eq!(ran.failure, None, "root {root}: {:?}", ran.reached);
    assert_eq!(ran.report.end, crate::sim::turn::End::Done, "root {root}");
    assert_eq!(ran.audit, super::Verdict::Pass, "root {root}");
    assert_eq!(ran.reached.healthy, u64::from(shape.phases), "root {root}");
    ran
}

/// Under a device whose every write reports an I/O error through sustained
/// fault phases, no generated upload's collected outcome is published,
/// every check passes and every owner answers its probe. The same run over
/// a sound device publishes. With phases that heal as their last operation
/// is issued, the failing device publishes too: an upload whose writes all
/// execute after the heal meets a sound device.
#[test]
fn a_failing_device_write_publishes_nothing_and_the_owners_heal() {
    const FAILING: super::DeviceFaults = super::DeviceFaults {
        write_error: 100,
        ..super::SOUND
    };
    static SOUND: Shape = on_device(super::SOUND, true);
    static SUSTAINED: Shape = on_device(FAILING, true);
    static BRIEF: Shape = on_device(FAILING, false);
    let publishes = |shape, root| healed(shape, root).published > 0;
    let mut from = 0;
    for _ in 0..2 {
        let (past, ()) = first_root(
            20,
            "publishes over a sound device and over one that heals",
            |past| {
                let root = from + past;
                (publishes(&SOUND, root) && publishes(&BRIEF, root)).then_some(())
            },
        );
        from += past;
        let sustained = healed(&SUSTAINED, from);
        assert_eq!(sustained.published, 0, "root {from}: {sustained:?}");
    }
}

/// Under a device whose every read reports an I/O error through sustained
/// fault phases, no generated GET reads an object exactly, more generated
/// GETs end with no complete object than over a sound device, every check
/// passes and every owner heals. The same run over a sound device reads
/// objects exactly.
#[test]
fn a_failing_device_read_serves_nothing_and_the_owners_heal() {
    static SOUND: Shape = on_device(super::SOUND, true);
    static FAILING: Shape = on_device(
        super::DeviceFaults {
            read_error: 100,
            ..super::SOUND
        },
        true,
    );
    for root in [3, 7] {
        let sound = healed(&SOUND, root);
        assert!(sound.hits > 0, "{sound:?}");
        let failing = healed(&FAILING, root);
        assert_eq!(failing.hits, 0, "{failing:?}");
        assert!(failing.refused > sound.refused, "{failing:?} {sound:?}");
    }
}

/// Under a device whose every write that executes through sustained fault
/// phases draws a torn write, no generated upload's collected outcome is
/// published, every check passes and every owner heals, and the same run
/// over a sound device publishes. Each run admits torn writes on ranges
/// the fixture's persistence profile leaves unqualified, which land a
/// prefix of whole sectors and report an I/O error, and carries the
/// no-byte error on hits the device refuses on qualified ones, so both
/// paths of a torn hit are reached. At least one admitted torn write
/// lands a prefix longer than one sector and shorter than its command.
/// The sound run, whose rates are all zero, counts no device fault.
#[test]
fn a_torn_device_write_publishes_nothing_and_the_owners_heal() {
    static SOUND: Shape = on_device(super::SOUND, true);
    static TORN: Shape = on_device(
        super::DeviceFaults {
            write_torn: 100,
            ..super::SOUND
        },
        true,
    );
    let mut from = 0;
    for _ in 0..2 {
        let (past, (root, applied)) = first_root(
            40,
            "publishes over a sound device and tears, refuses and cuts inside a write over the other",
            |past| {
                let root = from + past;
                let sound = healed_run(&SOUND, root);
                assert_eq!(sound.applied, super::Applied::default(), "root {root}");
                let torn = healed_run(&TORN, root);
                assert_eq!(torn.reached.published, 0, "{:?}", torn.reached);
                let applied = torn.applied;
                (sound.reached.published > 0
                    && applied.write_torn > 0
                    && applied.torn_refused > 0
                    && applied.interior > 0)
                    .then_some((root, applied))
            },
        );
        from += past;
        assert_eq!(
            (
                applied.write_error,
                applied.read_error,
                applied.read_partial
            ),
            (0, 0, 0),
            "root {root}: {applied:?}"
        );
    }
}

/// Under a device whose every write that executes through sustained fault
/// phases draws a torn write, over 100-byte objects whose every write is
/// one 4096-byte block the fixture's persistence profile qualifies, the
/// device refuses every torn hit and each refused command carries the
/// no-byte error: no generated upload's collected outcome is published,
/// no torn write is admitted, every check passes and every owner heals.
/// The same run over a sound device publishes, so only the failed
/// commands keep the uploads unpublished.
#[test]
fn a_refused_torn_write_fails_its_command_and_the_owners_heal() {
    const SMALL: &[u32] = &[100];
    static SOUND: Shape = Shape {
        sizes: SMALL,
        ..on_device(super::SOUND, true)
    };
    static TORN: Shape = Shape {
        sizes: SMALL,
        ..on_device(
            super::DeviceFaults {
                write_torn: 100,
                ..super::SOUND
            },
            true,
        )
    };
    for root in [3, 7] {
        let sound = healed(&SOUND, root);
        assert!(sound.published > 0, "{sound:?}");
        let torn = healed_run(&TORN, root);
        assert_eq!(torn.reached.published, 0, "{:?}", torn.reached);
        let applied = torn.applied;
        assert!(applied.torn_refused > 0, "root {root}: {applied:?}");
        assert_eq!(
            super::Applied {
                torn_refused: 0,
                ..applied
            },
            super::Applied::default(),
            "root {root}"
        );
    }
}

/// Under a device whose every read writes a prefix of whole sectors into
/// its buffer and reports an I/O error, through sustained fault phases, no
/// generated GET reads an object exactly, more generated GETs end with no
/// complete object than over a sound device, every check passes and every
/// owner heals, and the same run over a sound device reads objects
/// exactly. Each run applies partial reads, at least one of them with a
/// prefix longer than one sector and shorter than its command.
#[test]
fn a_partial_device_read_serves_nothing_and_the_owners_heal() {
    static SOUND: Shape = on_device(super::SOUND, true);
    static PARTIAL: Shape = on_device(
        super::DeviceFaults {
            read_partial: 100,
            ..super::SOUND
        },
        true,
    );
    for root in [3, 7] {
        let sound = healed(&SOUND, root);
        assert!(sound.hits > 0, "{sound:?}");
        let partial = healed_run(&PARTIAL, root);
        assert_eq!(partial.reached.hits, 0, "{:?}", partial.reached);
        assert!(
            partial.reached.refused > sound.refused,
            "{:?} {sound:?}",
            partial.reached
        );
        let applied = partial.applied;
        assert!(applied.read_partial > 0, "root {root}: {applied:?}");
        assert!(applied.interior > 0, "root {root}: {applied:?}");
        assert_eq!(
            (
                applied.write_error,
                applied.read_error,
                applied.write_torn,
                applied.torn_refused
            ),
            (0, 0, 0, 0),
            "root {root}: {applied:?}"
        );
    }
}

/// Swarm roots 21 to 40, and later ones up to 100 until `shown` holds, each
/// pass every check and audit and heal every phase of the member they select,
/// while across them the devices admit torn writes and apply partial reads.
/// A device fault kind with a zero rate has an applied count of zero,
/// among them a zero rate beside an applied kind of the same operation
/// for each of the four kinds, and a run over a member whose device rates
/// are all zero counts no device fault, as does the sound run of
/// `a_torn_device_write_publishes_nothing_and_the_owners_heal`.
///
/// A device refuses a torn hit only where the draw meets a write of one
/// qualified block.
#[test]
fn swarm_roots_apply_torn_writes_and_partial_reads_and_pass() {
    let mut applied = super::Applied::default();
    let mut split = [false; 4];
    for root in 21..=100 {
        let shown = split == [true; 4] && applied.write_torn > 0 && applied.read_partial > 0;
        if root > 40 && shown {
            break;
        }
        let member = super::swarm::member(root);
        let ran = healed_run(member, root);
        assert!(ran.judged().counts(), "root {root}: {:?}", ran.judged());
        let (device, got) = (member.device, ran.applied);
        let torn = got.write_torn + got.torn_refused;
        // Each kind's rate, its applied count and the applied count of the
        // other kind of the same operation.
        let kinds = [
            (device.write_error, got.write_error, torn),
            (device.read_error, got.read_error, got.read_partial),
            (device.write_torn, torn, got.write_error),
            (device.read_partial, got.read_partial, got.read_error),
        ];
        for (at, (rate, count, partner)) in kinds.into_iter().enumerate() {
            assert!(
                rate > 0 || count == 0,
                "root {root}: {device:?} applied {got:?}"
            );
            // A zero rate beside a kind of the same operation that this
            // root applied drew at that operation's commands, so its zero
            // count judges the selection's split.
            split[at] |= rate == 0 && partner > 0;
        }
        applied = applied.plus(got);
    }
    assert_eq!(
        split, [true; 4],
        "each kind's zero rate beside a drawing one"
    );
    assert!(
        applied.write_torn > 0,
        "the premise: a device admits a torn write: {applied:?}"
    );
    first_root(
        400,
        "passes and refuses a torn hit on a qualified range",
        |root| {
            let member = super::swarm::member(root);
            if member.device.write_torn == 0 {
                return None;
            }
            let ran = unbroken(member, root, &mut ());
            (ran.applied.torn_refused > 0 && ran.judged().counts()).then_some(())
        },
    );
    assert!(
        applied.read_partial > 0,
        "the premise: a device applies a partial read: {applied:?}"
    );
}

/// Every fault the world can attach is honest for every command length a
/// generated profile submits: the no-byte error, built with the zero
/// length every drawn error and every refused torn hit pass, and the
/// prefix kind of each operation at each prefix length. The match over
/// the kinds has no wildcard arm, so a kind added to the draw fails to
/// compile here until it has a range of prefixes; the array the loop
/// visits must list it too. The assertion's helper refuses a lying fault,
/// so the check can fail.
#[test]
fn every_drawn_device_fault_is_honest() {
    use crate::storage::device::sim::{Fault, Report};
    use crate::storage::{Operation, SECTOR};
    let honest = |fault: Fault, len: u32| fault.report(len) == Report::Honest;
    assert!(!honest(Fault::CorruptSuccess, SECTOR as u32));
    // A cluster owner's device transfers at most one buffer per command.
    let most = crate::storage::owner_fixture::BUFFER / SECTOR as u32;
    for sectors in 1..=most {
        let len = sectors * SECTOR as u32;
        for op in [Operation::Read, Operation::Write] {
            for kind in [super::DeviceKind::Error, super::DeviceKind::Prefix] {
                let prefixes = match kind {
                    super::DeviceKind::Error => 0..=0,
                    super::DeviceKind::Prefix => 1..=sectors,
                };
                for prefix in prefixes {
                    let fault = super::device_fault(op, kind, prefix);
                    assert!(honest(fault, len), "{fault:?} on {len} bytes");
                }
            }
        }
    }
}

/// The building function maps each operation and kind to its fault: the
/// no-byte error status for either operation, built with the zero length
/// every drawn error and every refused torn hit pass, a torn write of the drawn
/// prefix for a write and a partial read of it for a read.
#[test]
fn each_drawn_kind_builds_its_fault() {
    use crate::storage::device::sim::Fault;
    use crate::storage::{DeviceStatus, Operation};
    for op in [Operation::Read, Operation::Write] {
        assert_eq!(
            super::device_fault(op, super::DeviceKind::Error, 0),
            Fault::Status(DeviceStatus::Kernel(-libc::EIO))
        );
    }
    for sectors in [1, 7, 32] {
        assert_eq!(
            super::device_fault(Operation::Write, super::DeviceKind::Prefix, sectors),
            Fault::TornWrite { sectors }
        );
        assert_eq!(
            super::device_fault(Operation::Read, super::DeviceKind::Prefix, sectors),
            Fault::PartialReadFailure { sectors }
        );
    }
}

/// The configuration record carries each device rate: shapes that differ
/// only in one of the four rates write different records.
#[test]
fn the_configuration_record_carries_every_device_rate() {
    const fn with(device: super::DeviceFaults) -> Shape {
        on_device(device, true)
    }
    static SHAPES: [Shape; 5] = [
        with(super::SOUND),
        with(super::DeviceFaults {
            write_error: 1,
            ..super::SOUND
        }),
        with(super::DeviceFaults {
            read_error: 1,
            ..super::SOUND
        }),
        with(super::DeviceFaults {
            write_torn: 1,
            ..super::SOUND
        }),
        with(super::DeviceFaults {
            read_partial: 1,
            ..super::SOUND
        }),
    ];
    let records: std::collections::BTreeSet<Vec<u8>> = SHAPES
        .iter()
        .map(|shape| bare_world(shape, Vec::new()).config())
        .collect();
    assert_eq!(records.len(), SHAPES.len());
}

/// An operation whose two rates are zero draws nothing: each run passes on
/// a chooser that omits the device fault site of every operation whose
/// rates are zero, where a draw there would be refused and end the run
/// with a choice defect. A device with all four rates zero runs with no
/// disk site; a device whose write_torn rate is 100 runs with its write
/// site alone and one whose read_partial rate is 100 with its read site
/// alone, each applying its own kind. A companion run of each one-sided
/// device gives its silent operation an error rate of 100 on every site.
/// The companion draws nothing for that operation until its first command
/// executes under the rates, so the two runs agree up to that command, and
/// the companion's positive error count shows that the one-sided run
/// executes a command of its silent operation while the rates are in
/// force. The write_torn device on a chooser with no disk site ends in the
/// defect at a write site, so the check can fail.
#[test]
fn an_operation_with_zero_rates_draws_nothing() {
    use crate::sim::choice::{ChoiceError, Defect as Harness, Domain};
    use crate::sim::turn::{Defect, End};
    use crate::storage::Operation;
    const TORN: super::DeviceFaults = super::DeviceFaults {
        write_torn: 100,
        ..super::SOUND
    };
    const PARTIAL: super::DeviceFaults = super::DeviceFaults {
        read_partial: 100,
        ..super::SOUND
    };
    static SOUND: Shape = on_device(super::SOUND, true);
    static TEARS: Shape = on_device(TORN, true);
    static READS: Shape = on_device(PARTIAL, true);
    static TEARS_FAILING_READS: Shape = on_device(
        super::DeviceFaults {
            read_error: 100,
            ..TORN
        },
        true,
    );
    static READS_FAILING_WRITES: Shape = on_device(
        super::DeviceFaults {
            write_error: 100,
            ..PARTIAL
        },
        true,
    );
    // The chooser keeps every site outside the disk domain and, of the
    // disk sites, only the device fault sites of `kept`.
    let on = |shape: &'static Shape, root: u64, kept: &[Operation]| {
        let profile = profile_at(shape, root);
        let sites: Vec<_> = super::sites()
            .into_iter()
            .filter(|site| {
                site.domain != Domain::Disk
                    || kept
                        .iter()
                        .any(|&op| *site == super::device_site(site.actor, op))
            })
            .collect();
        run(
            profile.recorder(&sites),
            &profile,
            shape,
            (RAISED, 4096, crate::net::link::UNBOUNDED),
            &mut (),
        )
    };
    let both = [Operation::Read, Operation::Write];
    for root in [3, 7] {
        for (shape, kept) in [
            (&SOUND, &[][..]),
            (&TEARS, &[Operation::Write]),
            (&READS, &[Operation::Read]),
        ] {
            let ran = on(shape, root, kept);
            assert_eq!(ran.failure, None, "root {root}: {:?}", shape.device);
            assert_eq!(ran.report.end, End::Done, "root {root}: {:?}", shape.device);
            let applied = ran.applied;
            assert_eq!(
                applied.write_torn > 0,
                shape.device.write_torn > 0,
                "root {root}: {applied:?}"
            );
            assert_eq!(
                applied.read_partial > 0,
                shape.device.read_partial > 0,
                "root {root}: {applied:?}"
            );
        }
        let reads = on(&TEARS_FAILING_READS, root, &both).applied;
        assert!(reads.read_error > 0, "root {root}: {reads:?}");
        let writes = on(&READS_FAILING_WRITES, root, &both).applied;
        assert!(writes.write_error > 0, "root {root}: {writes:?}");
        let refused = on(&TEARS, root, &[]);
        assert!(
            matches!(
                refused.report.end,
                End::Defect(Defect::Choice(ChoiceError::HarnessDefect(Harness::Unregistered(site))))
                    if site.domain == Domain::Disk
                        && site == super::device_site(site.actor, Operation::Write)
            ),
            "root {root}: {:?}",
            refused.report.end
        );
    }
}

/// A run whose shape gives one operation two device rates that sum past
/// 100 panics before its first draw, though each rate alone is at most
/// 100.
#[test]
#[should_panic(expected = "an operation's device rates 1 and 100 sum past 100")]
fn device_rates_that_sum_past_100_are_refused() {
    static OVER: Shape = on_device(
        super::DeviceFaults {
            write_error: 1,
            write_torn: 100,
            ..super::SOUND
        },
        true,
    );
    run_root(&OVER, 3);
}

/// One draw below 100 selects the no-byte error for exactly the values
/// below the error rate, the prefix kind for exactly the next `prefix`
/// values and no fault for the rest, for rate pairs at both ends and
/// between.
#[test]
fn one_draw_selects_each_kind_for_exactly_its_rate() {
    for (error, prefix) in [
        (0, 0),
        (0, 100),
        (100, 0),
        (10, 10),
        (3, 7),
        (50, 50),
        (0, 5),
    ] {
        let expected: Vec<_> = std::iter::repeat_n(Some(super::DeviceKind::Error), error as usize)
            .chain(std::iter::repeat_n(
                Some(super::DeviceKind::Prefix),
                prefix as usize,
            ))
            .chain(std::iter::repeat_n(None, (100 - error - prefix) as usize))
            .collect();
        let chosen: Vec<_> = (0..100)
            .map(|drawn| super::device_kind(drawn, error, prefix))
            .collect();
        assert_eq!(chosen, expected, "({error}, {prefix})");
    }
}

/// A recorded swarm root whose member draws the torn-write and
/// partial-read rates positive, and whose direct run admits torn writes
/// and applies partial reads under the manifest's own bounds, replays in
/// this process to its digest and passing terminal. The recording
/// reaches the same coverage counts as the direct run whose applied
/// counts the test read.
#[test]
fn a_swarm_bundle_with_torn_writes_and_partial_reads_replays_to_its_digest() {
    let (root, direct) = first_root(300, "applies torn writes and partial reads", |root| {
        let device = super::swarm::member(root).device;
        if device.write_torn == 0 || device.read_partial == 0 {
            return None;
        }
        let manifest = manifest(super::swarm::NAME, root);
        let direct = super::session(&admit(&manifest).unwrap(), &mut ()).unwrap();
        let applied = &direct.applied;
        (direct.failure.is_none() && applied.write_torn > 0 && applied.read_partial > 0)
            .then_some(direct)
    });
    let manifest = manifest(super::swarm::NAME, root);
    let loaded = replays_to_its_digest(admit(&manifest).unwrap());
    let (_, counts) = observed(&loaded.events).coverage.unwrap();
    assert_eq!(counts, direct.reached.counts().map(|count| count as u32));
}

/// Each of the links' stale replay, truncation, would-block and failing
/// call faults, alone through sustained fault phases over a sound device,
/// is delivered, and the run passes every check and audit and heals after
/// each phase.
#[test]
fn each_call_and_frame_fault_is_delivered_and_the_owners_heal() {
    use crate::net::link::Faults;
    const fn on_links(faults: Faults) -> Shape {
        Shape {
            name: "cluster-broad",
            faults,
            sustained: true,
            minima: super::NO_MINIMA,
            ..PROFILES[0]
        }
    }
    const NONE: Faults = super::link_faults(0, 0, 0, 0);
    static SHAPES: [Shape; 4] = [
        on_links(Faults { stale: 20, ..NONE }),
        on_links(Faults {
            truncate: 20,
            ..NONE
        }),
        on_links(Faults {
            would_block: 20,
            ..NONE
        }),
        on_links(Faults { error: 20, ..NONE }),
    ];
    for shape in &SHAPES {
        for root in [3, 7] {
            let ran = healed_run(shape, root);
            let (reached, truncated) = (ran.reached, ran.truncated);
            assert!(reached.faults > 0, "{:?}: {reached:?}", shape.faults);
            // The truncation shape delivers truncated datagrams to owners,
            // and each owner drops every one of them as truncated.
            if shape.faults.truncate > 0 {
                assert!(truncated.delivered > 0, "root {root}: {reached:?}");
                assert_eq!(truncated.delivered, truncated.dropped, "root {root}");
            }
        }
    }
}

/// An acknowledged INVALIDATE of a key over every version up to its
/// newest raises the key's floor past that version: a GET issued before
/// the acknowledgment may still return the version, and one issued after
/// it fails as a stale read. A key that took no version has none to name.
#[test]
fn an_acknowledged_invalidation_fails_a_later_read_of_its_versions() {
    let stale = super::Failure::Violation(
        Obligation::History,
        rule!("a GET returned a version older than one collected or removed before it"),
    );
    let mut checker = fresh();
    assert_eq!(checker.taken(1), None);
    checker.invoked(1, 1, 2000);
    checker.invoked(1, 1, 2000);
    assert_eq!(checker.taken(1), Some(1));
    checker.published(1, 1, false);
    let before = get(0, 1, checker.floor(1));
    checker.acknowledged(1, 1, Some(1));
    assert_eq!((checker.floor(1), checker.reached.invalidated), (2, 1));
    let bytes = content(1, 1, 1, 2000);
    checker.decided(before, Fetched::Complete, &bytes);
    assert_eq!(checker.first.get(), None);
    checker.decided(get(0, 1, checker.floor(1)), Fetched::Complete, &bytes);
    assert_eq!(checker.first.get(), Some(stale));
}

/// An invalidate's acknowledgment raises its key's floor however many
/// invalidates client 0 submitted after it, and each of those reaches the
/// owner. Client 0 submits the invalidate of key 0 and then 64 of key 1 at
/// one time. Its driver offers an invalidate of one key and interval only
/// behind the ending of the one before it, so the 64 leave one behind the
/// other, and the turn that takes an acknowledgment raises its key's floor
/// past the version it named. An owner acknowledges an INVALIDATE by the
/// request field of its frame, so the 65 acknowledgments the checker
/// counts are 65 INVALIDATEs on the wire. A driver that accepted the 64
/// submits and sent the first alone would raise both floors and count two.
#[test]
fn an_acknowledgment_raises_its_floor_after_64_later_invalidates() {
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut raised = false;
    super::partitioned(
        (&setups[..1], &draws, true),
        (4096, crate::net::link::UNBOUNDED),
        crate::net::driver::key_number,
        &mut |mut cells, mut clients| {
            let cell = &mut cells[0];
            let mut checker = checker(1, 2);
            checker.invoked(0, 0, 2000);
            checker.invoked(1, 0, 2000);
            let subject = |now| (Plant::None, now);
            let now = driven(
                (&mut *cell, &mut *clients),
                &mut checker,
                subject(0),
                |_| true,
                |cell, _| cell.active(0),
            );
            let sent = cell.invalidate(0, now, &mut checker, Plant::None);
            assert_eq!(sent, super::APPLIED);
            let later = (0..64)
                .filter(|_| cell.invalidate(1, now, &mut checker, Plant::None) == super::APPLIED)
                .count();
            assert_eq!(later, 64, "client 0's driver took every later invalidate");
            driven(
                (&mut *cell, &mut *clients),
                &mut checker,
                subject(now),
                |_| true,
                |_, checker| checker.reached.invalidated == 65,
            );
            assert_eq!(checker.first.get(), None);
            assert_eq!(
                checker.reached.invalidated, 65,
                "the owner acknowledged the first INVALIDATE and each of the 64 behind it"
            );
            assert_eq!(
                (checker.floor(0), checker.floor(1)),
                (1, 1),
                "each acknowledged INVALIDATE raised its key's floor"
            );
            raised = true;
        },
    );
    assert!(raised);
}

/// An acknowledgment names a version of its own key up to the newest one
/// it was sent with, that version included, and no version of another
/// key or above it. A GET reads the acknowledgments taken before it was
/// issued, a prefix of the list.
#[test]
fn an_acknowledgment_names_its_keys_versions_up_to_its_newest() {
    let acknowledged = [(0, 1), (1, 3)];
    for (key, version, named) in [
        (0, 0, true),
        (0, 1, true),
        (0, 2, false),
        (1, 3, true),
        (1, 4, false),
        (2, 0, false),
    ] {
        assert_eq!(
            super::names(&acknowledged, key, version),
            named,
            "key {key} version {version}"
        );
    }
    assert!(
        !super::names(&acknowledged[..1], 1, 3),
        "a later acknowledgment"
    );
    assert!(!super::names(&[], 0, 0));
}

/// A control's plant counts as having acted when the checker recorded it
/// or a partition observed it late, so a run with either and no failure
/// ends as a missed control, and a run with neither as no effect.
#[test]
fn a_partitions_late_effect_counts_as_the_plants() {
    use crate::sim::turn::End;
    for (acted, late) in [(false, false), (true, false), (false, true)] {
        let mut world = held_world(Held {
            retired: true,
            reclaimed: true,
            returning: false,
            late,
        });
        world.checker.acted = acted;
        assert_eq!(world.planted(), acted || late);
        let unmet = super::unmet(End::Done, world.planted());
        let expected = if acted || late {
            super::UNSEEN
        } else {
            super::NO_EFFECT
        };
        assert_eq!(unmet, Some(super::Failure::Unsuccessful(expected)));
    }
}

/// Drives one partition and the logical clients under `plant`: applies the
/// runnable events `allowed` admits, the partition's and the drivers'
/// turns, in sorted order by step, and advances the clock when none is
/// runnable. Behind each event the partition reports the invalidates its
/// driver ended, as the cluster does. It stops when `done` holds, when
/// no event is runnable and none is due, or when the steps run out, and
/// returns the time reached.
pub(super) fn driven(
    (cell, clients): (
        &mut Box<dyn super::Cell + '_>,
        &mut (dyn super::Logical + '_),
    ),
    checker: &mut Checker,
    (plant, mut now): (Plant, u64),
    allowed: impl Fn(&super::Candidate) -> bool,
    done: impl Fn(&dyn super::Cell, &Checker) -> bool,
) -> u64 {
    for step in 0..20_000 {
        if done(&**cell, checker) {
            break;
        }
        cell.set_clocks(now);
        let mut out = Vec::new();
        cell.runnable(now, &mut out);
        clients.runnable(now, &mut out);
        out.retain(|event| allowed(event));
        out.sort();
        if out.is_empty() {
            let due = cell.next_due(now).into_iter().chain(clients.next_due(now));
            let Some(due) = due.min() else {
                break;
            };
            now = due;
            cell.advance(now, checker);
        } else {
            let event = &out[step % out.len()];
            if turns_a_driver(event) {
                clients.turn(usize::from(event.0[3]), now);
            } else {
                cell.apply(event, now, checker, plant);
            }
            cell.acknowledged(checker, plant);
            cell.absorb();
        }
    }
    now
}

/// Whether `event` is the turn of a logical client's driver.
pub(super) fn turns_a_driver(event: &super::Candidate) -> bool {
    event.0[0] == crate::sim::choice::Domain::Workload as u8 && event.0[1] == super::CLIENT_POLL
}

/// Whether `event` is an event of the partition's device, which an
/// upload's write needs to publish.
fn moves_the_device(event: &super::Candidate) -> bool {
    event.0[0] == crate::sim::choice::Domain::Disk as u8
}

/// The turn of client 0's driver that takes an invalidate's
/// acknowledgment judges the owner's binding at once, with no clock move
/// after it. Under the
/// unremoved plant the owner still binds the version the INVALIDATE
/// named: that turn records the binding violation and the plant's
/// effect. With no plant the owner removed the object, and the same turn
/// records no failure and no effect.
#[test]
fn an_acknowledgment_judges_its_owners_binding_when_it_arrives() {
    let rebound = super::Failure::Violation(
        Obligation::History,
        rule!("an owner binds a version an acknowledged invalidation covered"),
    );
    for plant in [Plant::Unremoved, Plant::None] {
        let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
        let mut judged = false;
        super::partitioned(
            (&setups[..1], &draws, true),
            (4096, crate::net::link::UNBOUNDED),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let cell = &mut cells[0];
                let mut checker = checker(1, 1);
                let now = driven(
                    (&mut *cell, &mut *clients),
                    &mut checker,
                    (plant, 0),
                    |_| true,
                    |cell, _| cell.active(0),
                );
                assert_eq!(
                    cell.put(0, 0, content(0, 0, 0, 2000), false, now),
                    super::APPLIED
                );
                checker.invoked(0, 0, 2000);
                let now = driven(
                    (&mut *cell, &mut *clients),
                    &mut checker,
                    (plant, now),
                    |_| true,
                    |cell, _| !cell.uploading(),
                );
                assert!(
                    checker.keys[0].uploads[&0].published,
                    "the upload published"
                );
                assert_eq!(cell.invalidate(0, now, &mut checker, plant), super::APPLIED);
                // A clock move before the acknowledgment judges an upload no
                // acknowledgment covers, so the failure below is the turn's.
                driven(
                    (&mut *cell, &mut *clients),
                    &mut checker,
                    (plant, now),
                    |_| true,
                    |_, checker| {
                        if checker.reached.invalidated == 1 {
                            return true;
                        }
                        assert_eq!((checker.first.get(), checker.acted), (None, false));
                        false
                    },
                );
                assert_eq!(checker.reached.invalidated, 1, "the acknowledgment arrived");
                let planted = plant == Plant::Unremoved;
                assert_eq!(checker.first.get(), planted.then(|| rebound.clone()));
                assert_eq!(checker.acted, planted);
                assert!(!cell.late());
                judged = true;
            },
        );
        assert!(judged, "{plant:?}");
    }
}

/// Runs `after` on partition `owner` of a versioned cluster under the
/// unremoved plant, once the acknowledgment of an invalidate of the key
/// that owner serves arrived while that key's first upload was held
/// short of its publication, with every event of the owner's device
/// withheld. The upload took version 0 before the
/// invalidate, so the acknowledgment covers it; nothing is bound when it
/// arrives, so that turn records no failure and no effect. `after` takes
/// the partition with the logical clients, the checker, the key and the
/// time reached.
fn held_past_its_acknowledgment(
    owner: u8,
    mut after: impl FnMut(
        (
            &mut Box<dyn super::Cell + '_>,
            &mut (dyn super::Logical + '_),
        ),
        &mut Checker,
        u8,
        u64,
    ),
) {
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let partitions = usize::from(owner) + 1;
    let mut ran = false;
    super::partitioned(
        (&setups[..partitions], &draws, true),
        (4096, crate::net::link::UNBOUNDED),
        crate::net::driver::key_number,
        &mut |mut cells, mut clients| {
            let cell = &mut cells[usize::from(owner)];
            let plant = Plant::Unremoved;
            let key = owner;
            let mut checker = checker(partitions as u8, partitions);
            assert_eq!(checker.route(key), owner);
            let now = driven(
                (&mut *cell, &mut *clients),
                &mut checker,
                (plant, 0),
                |_| true,
                |cell, _| cell.active(0),
            );
            let object = content(key, 0, owner, 2000);
            assert_eq!(cell.put(key, 0, object, false, now), super::APPLIED);
            checker.invoked(key, owner, 2000);
            assert_eq!(
                cell.invalidate(key, now, &mut checker, plant),
                super::APPLIED
            );
            let held = |event: &super::Candidate| !moves_the_device(event);
            let now = driven(
                (&mut *cell, &mut *clients),
                &mut checker,
                (plant, now),
                held,
                |_, checker| checker.reached.invalidated == 1,
            );
            assert_eq!(checker.reached.invalidated, 1, "the acknowledgment arrived");
            assert!(
                checker.keys[usize::from(key)].uploads[&0].covered,
                "the acknowledging owner's upload is covered"
            );
            assert_eq!((checker.first.get(), checker.acted), (None, false));
            assert!(!cell.late());
            after((&mut *cell, &mut *clients), &mut checker, key, now);
            ran = true;
        },
    );
    assert!(ran);
}

/// Under the unremoved plant, an upload that takes its version before the
/// INVALIDATE and publishes after the acknowledgment binds a version the
/// acknowledgment covers. The acknowledgment covers the upload at the
/// owner that acknowledged, on partition 0 and on partition 1. The
/// upload's outcome collection then fails the binding and the partition
/// records the plant's late effect, with no GET issued.
#[test]
fn an_upload_that_publishes_after_its_keys_acknowledgment_fails_its_binding() {
    for owner in [0, 1] {
        held_past_its_acknowledgment(owner, |world, checker, key, now| {
            let plant = Plant::Unremoved;
            let (cell, clients) = world;
            driven(
                (&mut *cell, clients),
                checker,
                (plant, now),
                |_| true,
                |cell, _| !cell.uploading(),
            );
            assert!(
                checker.keys[usize::from(key)].uploads[&0].published,
                "the upload published"
            );
            assert_eq!(
                checker.first.get(),
                Some(super::Failure::Violation(
                    Obligation::History,
                    rule!("an owner binds a version an acknowledged invalidation covered"),
                )),
                "owner {owner}"
            );
            assert!(cell.late(), "the plant's late effect");
        });
    }
}

/// A stopped boundary observes the same late binding with the upload's
/// outcome uncollected and no GET issued: it fails the binding and the
/// partition records the plant's late effect. With the upload's covered
/// mark cleared, the boundary fails nothing and the partition still
/// records the effect, from its own acknowledgments, so the run would end
/// as a missed control.
#[test]
fn a_stopped_boundary_records_a_late_binding_with_its_outcome_uncollected() {
    for judged in [true, false] {
        held_past_its_acknowledgment(0, |world, checker, key, now| {
            let (cell, clients) = world;
            if !judged {
                let upload = checker.keys[usize::from(key)].uploads.get_mut(&0);
                upload.expect("the held upload").covered = false;
            }
            let uncollected = |event: &super::Candidate| event.0[1] != super::OUTCOME;
            driven(
                (&mut *cell, clients),
                checker,
                (Plant::Unremoved, now),
                uncollected,
                |cell, _| cell.late(),
            );
            assert!(cell.late(), "a stopped boundary saw the binding");
            assert!(cell.uploading(), "the outcome is uncollected");
            let failure = judged.then_some(super::Failure::Violation(
                Obligation::History,
                rule!("an owner binds a version an acknowledged invalidation covered"),
            ));
            assert_eq!((checker.first.get(), checker.acted), (failure, false));
        });
    }
}

/// The broad profile with sound links and devices, no cancels and no
/// minima, over versioned sessions, with or without the unremoved plant.
const fn versioned(plant: Plant) -> Shape {
    Shape {
        name: "cluster-broad",
        faults: super::link_faults(0, 0, 0, 0),
        versioned: true,
        cancel: false,
        plant,
        minima: super::NO_MINIMA,
        ..PROFILES[0]
    }
}

/// Over versioned sessions on sound links, on roots 3 and 7, at least one
/// of client 0's INVALIDATEs is acknowledged, one upload that names its
/// version publishes and one GET reads an object exactly, every check
/// passes and every owner heals.
#[test]
fn a_versioned_run_acknowledges_its_invalidations_and_heals() {
    static VERSIONED: Shape = versioned(Plant::None);
    for root in [3, 7] {
        let reached = healed(&VERSIONED, root);
        assert!(
            reached.invalidated > 0 && reached.published > 0 && reached.hits > 0,
            "root {root}: {reached:?}"
        );
    }
}

/// An INVALIDATE that names a key no upload takes is acknowledged and
/// removes nothing of the key the run tracks it under, so the owner still
/// binds a version the acknowledgment covers: on each of roots 1 to 8
/// the run fails as a binding of a covered version.
#[test]
fn an_acknowledged_invalidation_that_removed_nothing_fails_its_owners_binding() {
    static UNREMOVED: Shape = versioned(Plant::Unremoved);
    for root in 1..=8 {
        assert_eq!(
            run_root(&UNREMOVED, root).failure,
            Some(super::Failure::Violation(
                Obligation::History,
                rule!("an owner binds a version an acknowledged invalidation covered"),
            )),
            "root {root}"
        );
    }
}

/// A unit leaked through owner 0's partition at its first poll fails the
/// conservation rule's free-run text in a turn's emission. The same shape
/// without the plant passes.
#[test]
fn a_unit_leaked_through_a_partition_fails_the_free_runs() {
    static LEAKED: Shape = Shape {
        name: "cluster-leaked-unit",
        phases: 1,
        plant: Plant::LeakedUnit,
        minima: super::NO_MINIMA,
        ..super::BROAD
    };
    static PLAIN: Shape = Shape {
        plant: Plant::None,
        ..LEAKED
    };
    for root in [1, 2] {
        let mut batches = super::super::Batches::default();
        let ran = run_for(&LEAKED, root, RAISED.total, &mut batches);
        assert_eq!(
            ran.failure,
            Some(super::Failure::Violation(
                Obligation::Resources,
                rule!(crate::net::observe::FREE_RUNS)
            )),
            "root {root}"
        );
        let emitted = batches.0.iter().find(|(_, events)| {
            events
                .iter()
                .any(|event| event.kind == super::super::bundle::FAILURE)
        });
        assert!(
            emitted.is_some_and(|(clock, _)| !clock),
            "root {root}: a turn emitted the failure"
        );
        let plain = run_root(&PLAIN, root);
        assert_eq!(plain.failure, None, "root {root}");
        assert_eq!(
            plain.report.end,
            crate::sim::turn::End::Done,
            "root {root}: the sibling finished"
        );
        assert_eq!(plain.audit, Verdict::Pass, "root {root}");
    }
}

/// Every partition judges conservation once per emission: once after each
/// applied turn and once after each clock move.
#[test]
fn every_partition_judges_conservation_after_every_turn_and_clock_move() {
    let ran = unbroken(shape("cluster-broad").unwrap(), 1, &mut ());
    assert_eq!(ran.report.end, crate::sim::turn::End::Done);
    let topology = ran.topology.expect("the root drew a topology");
    assert_eq!(ran.conserved.len(), usize::from(topology.owners));
    let emissions = ran.report.turn_count + ran.boundaries;
    assert!(ran.report.turn_count > 0 && ran.boundaries > 0);
    for (partition, judged) in ran.conserved.iter().enumerate() {
        assert_eq!(*judged, emissions, "partition {partition}");
    }
}

#[test]
fn a_lease_a_partitions_multiplexer_swallows_fails_the_datagram_accounts() {
    static UNCOUNTED: Shape = Shape {
        name: "cluster-uncounted",
        phases: 1,
        plant: Plant::Uncounted,
        minima: super::NO_MINIMA,
        ..super::BROAD
    };
    static PLAIN: Shape = Shape {
        plant: Plant::None,
        ..UNCOUNTED
    };
    let mut seed = None;
    for root in [1, 2] {
        let ran = run_root(&UNCOUNTED, root);
        assert!(
            ran.acted,
            "root {root}: premise: owner 0's multiplexer dropped a lease"
        );
        assert_eq!(
            ran.failure,
            Some(super::Failure::Violation(
                Obligation::Contain,
                rule!(crate::net::observe::UNACCOUNTED)
            )),
            "root {root}"
        );
        assert!(
            ran.failure_emitted,
            "root {root}: a stopped boundary's emission caught it"
        );
        let plain = run_root(&PLAIN, root);
        assert_eq!(plain.failure, None, "root {root}");
        assert_eq!(
            plain.report.end,
            crate::sim::turn::End::Done,
            "root {root}: the sibling finished"
        );
        assert_eq!(plain.audit, Verdict::Pass, "root {root}");
        seed = seed.or(Some(ran));
    }
    // The smallest turn limit whose run drops the lease ends on that
    // turn, before any stopped boundary judges it.
    let seed = seed.expect("root 1 ran");
    let (mut low, mut high) = ((0, None), (seed.report.turn_count, seed));
    while high.0 - low.0 > 1 {
        let middle = low.0 + (high.0 - low.0) / 2;
        let ran = run_for(&UNCOUNTED, 1, middle, &mut ());
        if ran.acted {
            high = (middle, ran);
        } else {
            low = (middle, Some(ran));
        }
    }
    let (last, shorter) = (high.1, low.1.expect("a positive shorter limit"));
    assert_eq!(
        last.failure,
        Some(super::Failure::Violation(
            Obligation::Contain,
            rule!(crate::net::observe::UNACCOUNTED)
        )),
        "the teardown's accounts check caught the dropped lease"
    );
    assert!(
        !last.failure_emitted,
        "no emission judged the dropped lease"
    );
    assert!(!shorter.acted, "the run one turn shorter dropped no lease");
    assert_eq!(
        shorter.failure, None,
        "the run one turn shorter has no failure"
    );
}

/// The control of the broad profile's run: the profile's scenario at root
/// 3, run under a key function that sends key 0 to the next owner, ends in
/// the routing rule's violation, so the assertion of a pass fails and
/// names the rule. The control holds its own premise: the same root's run
/// without the plant passes, with no failure and a terminal that counts,
/// so the planted run's failure is the plant's. A root whose plain run
/// failed ends the case on that premise, under fixed words that hold the
/// text of no rule and nothing of the failure: a plain run that itself
/// breaks the routing rule, as under a driver that sends key 0 to the
/// wrong owner with no plant, would else print that rule into the
/// premise's panic, and the expected panic would match it. The rule's
/// text reaches the case's panic from the planted run alone, behind two
/// more holds of that run under fixed words: the end that a bundle's
/// judge gives it is a violation, and its first failure is a violation of
/// the history.
#[test]
#[should_panic(expected = "a key was served from an owner its routing contract does not name")]
fn negative_control_a_key_function_that_sends_key_0_to_the_next_owner_fails_the_broad_run() {
    static MISROUTED: Shape = Shape {
        plant: Plant::WrongOwner,
        ..PROFILES[0]
    };
    assert_eq!(MISROUTED.name, "cluster-broad");
    let plain = run_root(&PROFILES[0], 3);
    assert!(
        plain.failure.is_none() && plain.judged().counts(),
        "the premise: the broad profile's run at root 3 passes without the plant, and it ended {:?}, with a first failure: {}",
        plain.judged(),
        plain.failure.is_some()
    );
    let planted = run_root(&MISROUTED, 3);
    assert_eq!(
        ended_as(&planted),
        Some(Outcome::Violation),
        "the planted run ends as another than a violation by the bundle's judge"
    );
    let failure = planted.failure;
    // A failure of another class that carries the rule's text ends the
    // case here, under words that the expected panic does not match.
    assert!(
        failure.is_none() || failure == off_its_route(),
        "the planted run's first failure is of another class than a violation of the history"
    );
    assert_eq!(failure, None);
}

/// The bytes an engine handed a GET that did not complete reach the
/// checker through the driver's armed record alone. The case takes the
/// first swarm root whose run collects a get that an engine ended
/// incomplete, by the outcome the driver kept of that engine and not by
/// the turn's observation, which a get its driver ended alone behind a
/// fragment shares; the catalog's record names that root, and the case
/// holds the scan to the number. At that root:
///
/// 1. with the record armed, as every cluster world arms it, the checker
///    reads the bytes as a prefix of an upload and the run passes and
///    counts;
/// 2. with the record of each such get holding its entry and no byte, the
///    run ends in the rule on an incomplete GET that exposed none;
/// 3. with the record of each such get holding another first byte than
///    the engine handed out, the run ends in the rule on bytes that no
///    one upload of the key wrote;
/// 4. under clients that arm no record, the run ends in the rule of
///    arm 2.
///
/// Arms 2 and 3 change the record of the gets that an engine ended
/// incomplete and of no other get, so their failures are of those gets.
/// So the rule still bites, a record that noted nothing would fail every
/// such history, and a collector that put a good prefix in the place of
/// what the record holds for such a get would pass arm 3.
#[test]
fn an_incomplete_gets_bytes_reach_the_checker_through_the_armed_record_alone() {
    let engine_ended_one = || {
        (super::clients::witnessed_engines().into_iter())
            .any(|engine| matches!(engine, Some(Fetched::Incomplete(_))))
    };
    let (root, member) = first_root(
        200,
        "collects a get that an engine ended incomplete",
        |root| {
            let member = super::swarm::member(root);
            let _witness = super::clients::witnessing();
            unbroken(member, root, &mut ());
            engine_ended_one().then_some(member)
        },
    );
    assert_eq!(root, 1, "the root the catalog's record names for this case");
    let armed = run_root(member, root);
    assert_eq!(armed.failure, None, "swarm root {root}");
    assert!(
        armed.judged().counts(),
        "swarm root {root}: {:?}",
        armed.judged()
    );
    let bytes = |rule| {
        Some(super::Failure::Violation(
            Obligation::Bytes,
            cataloged(rule),
        ))
    };
    {
        let (_alone, _emptied) = (
            super::clients::incomplete_alone(),
            super::clients::emptied(),
        );
        let emptied = run_root(member, root);
        assert_eq!(
            (ended_as(&emptied), emptied.failure),
            (
                Some(Outcome::Violation),
                bytes("an incomplete GET exposed no bytes")
            ),
            "swarm root {root}: the record of an engine's incomplete get holds no byte"
        );
    }
    {
        let (_alone, _garbled) = (
            super::clients::incomplete_alone(),
            super::clients::garbled(),
        );
        let garbled = run_root(member, root);
        assert_eq!(
            (ended_as(&garbled), garbled.failure),
            (
                Some(Outcome::Violation),
                bytes("an incomplete GET exposed bytes no one upload of its key wrote")
            ),
            "swarm root {root}: the record of an engine's incomplete get holds a wrong first byte"
        );
    }
    let _unarmed = super::clients::unarmed();
    assert_eq!(
        run_root(member, root).failure,
        bytes("an incomplete GET exposed no bytes"),
        "swarm root {root}: no record armed"
    );
}

/// The first fault phase issues no operation until each client has held a
/// session with every owner, and nothing else ends that wait. With the
/// owner of cell 1 of two never answering, both drivers hold their
/// sessions with owner 0 and go on opening toward owner 1, the run issues
/// no operation at either owner, and the controller's no-progress limit
/// ends it inconclusive, which counts as no pass. A wait that gave up
/// would issue operations at owner 0 and report progress.
#[test]
fn a_run_whose_owner_never_answers_issues_nothing_and_ends_at_the_no_progress_limit() {
    use crate::sim::turn::{End, Limit, Limits};
    static TWO: Shape = Shape {
        owners: (2, 2),
        ..PROFILES[0]
    };
    let _silenced = super::silenced(1);
    let profile = profile_at(&TWO, 1);
    let chooser = profile.recorder(&super::sites());
    let limits = Limits {
        total: 20_000,
        same_time: 400,
        no_progress: 5_000,
    };
    let link = crate::net::link::UNBOUNDED;
    let ran = run(chooser, &profile, &TWO, (limits, 4096, link), &mut ());
    assert_eq!(ran.report.end, End::Inconclusive(Limit::NoProgress));
    assert_eq!((ran.report.progress, ran.puts, &ran.failure), (0, 0, &None));
    let reached = ran.reached;
    assert_eq!(
        reached.published + reached.hits + reached.misses + reached.refused,
        0,
        "{reached:?}"
    );
    assert!(!ran.judged().counts(), "{:?}", ran.judged());
}

/// Drives every partition of `cells` and the logical clients from `now`:
/// applies the runnable events in sorted order by step, the collection of
/// an upload's outcome left out, and moves the clock when none is
/// runnable. It stops when `done` holds of the partitions, the checker and
/// the events runnable then, when nothing is runnable or due, or when the
/// steps run out, and leaves `now` at the time reached.
fn driven_together(
    parts: (
        &mut [Box<dyn super::Cell + '_>],
        &mut (dyn super::Logical + '_),
    ),
    checker: &mut Checker,
    now: &mut u64,
    done: impl Fn(&[Box<dyn super::Cell + '_>], &Checker, &[super::Candidate]) -> bool,
) {
    driven_to(parts, checker, now, (u64::MAX, Plant::None), done);
}

/// Drives as [`driven_together`] does, and stops as well once the time
/// reached stands at or behind `until`. Each partition applies its events
/// and takes its acknowledgments under `plant`.
fn driven_to(
    (cells, clients): (
        &mut [Box<dyn super::Cell + '_>],
        &mut (dyn super::Logical + '_),
    ),
    checker: &mut Checker,
    now: &mut u64,
    (until, plant): (u64, Plant),
    done: impl Fn(&[Box<dyn super::Cell + '_>], &Checker, &[super::Candidate]) -> bool,
) {
    use crate::sim::choice::Domain;
    for step in 0..20_000 {
        if *now >= until {
            return;
        }
        let mut out = Vec::new();
        for cell in cells.iter() {
            cell.set_clocks(*now);
            cell.runnable(*now, &mut out);
        }
        clients.runnable(*now, &mut out);
        if done(&*cells, checker, &out) {
            return;
        }
        out.retain(|event| event.0[0] != Domain::Workload as u8 || event.0[1] != super::OUTCOME);
        out.sort();
        if out.is_empty() {
            let due = cells.iter().filter_map(|cell| cell.next_due(*now));
            let Some(due) = due.chain(clients.next_due(*now)).min() else {
                return;
            };
            *now = due;
            for cell in cells.iter_mut() {
                cell.advance(*now, checker);
            }
            continue;
        }
        let event = &out[step % out.len()];
        if turns_a_driver(event) {
            clients.turn(usize::from(event.0[3]), *now);
        } else {
            cells[usize::from(event.0[2])].apply(event, *now, checker, plant);
        }
        for cell in cells.iter_mut() {
            cell.acknowledged(checker, plant);
            cell.absorb();
        }
    }
}

/// The checker takes the owner that served a GET from the endpoint whose
/// reply decided it, not from the partition that holds the GET. The
/// drivers route key 0 to the next owner, while the upload and the GET of
/// key 0 carry the contract's owner, owner 0: the object names owner 0 and
/// is uploaded through partition 1, whose owner the drivers send it to,
/// and once that upload has its terminal the GET is issued at partition 0.
/// Owner 1 serves the read complete with the upload's bytes, and the
/// routing rule fails it on the serving owner alone, since the upload's
/// recorded owner is the contract's. A checker handed the owner of the
/// partition that holds the GET would count the read as a hit. The second
/// arm is the same history under a driver that names endpoint 0, the
/// contract's, on that read: the terminal's endpoint and the recorded
/// owner both read 0, while the driver's own record of its takes says
/// that the engine of endpoint 1 handed the read its bytes. The read is
/// held to the endpoint that handed them and fails the rule in both arms.
/// A checker that compared the two reported numbers alone would count the
/// second arm's read as a hit. The third arm is the second under clients
/// that arm no record of the fragments' bytes: the driver's marks of the
/// takes alone name the endpoint whose engine handed the read its
/// fragments, and the read fails the rule as it does with the record. A
/// checker that read the handing endpoint from the record of the bytes
/// alone would count the third arm's read as a hit.
#[test]
fn a_read_another_owner_served_fails_the_routing_rule_by_its_deciding_endpoint() {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    for (named, armed) in [(None, true), (Some(0), true), (Some(0), false)] {
        let _unarmed = (!armed).then(super::clients::unarmed);
        let mut judged = false;
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, crate::net::link::UNBOUNDED),
            super::next_owner_for_key_zero,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 1);
                let mut now = 0;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[1].active(0) && cells[1].active(1),
                );
                let put = cells[1].put(0, 0, content(0, 0, 0, 2000), false, now);
                assert_eq!(put, super::APPLIED);
                checker.invoked(0, 0, 2000);
                let decided = |event: &super::Candidate| {
                    event.0[0] == crate::sim::choice::Domain::Workload as u8
                        && event.0[1] == super::OUTCOME
                        && event.0[2] == 1
                };
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |_, _, runnable| runnable.iter().any(decided),
                );
                assert_eq!(checker.first.get(), None, "the upload through partition 1");
                let _witness = super::clients::witnessing();
                let _named = named.map(|endpoint| super::clients::naming(Some(endpoint)));
                let get = cells[0].get(1, 0, (0, 0), false, now);
                assert_eq!(get, super::APPLIED);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
                );
                assert_eq!(
                    super::clients::witnessed(),
                    vec![(Ended::Complete, Some(1))],
                    "the premise: owner 1's reply decided the read complete"
                );
                assert_eq!(
                    (checker.first.get(), checker.reached.hits),
                    (
                        Some(super::Failure::Violation(
                            Obligation::History,
                            cataloged(
                                "a key was served from an owner its routing contract does not name"
                            )
                        )),
                        0
                    ),
                    "the read owner 1 served, handed out under endpoint {named:?} with the record of its bytes armed {armed}, is judged by the endpoint that served it"
                );
                assert_eq!(
                    checker.raised.get(),
                    Some((super::Comparison::Endpoint, super::Judgment::Read)),
                    "the endpoint's comparison raised it, behind a recorded owner that is the contract's"
                );
                judged = true;
            },
        );
        assert!(judged);
    }
}

/// `shape` under `plant` with no minima, for a control of a drawn shape.
fn planted_on(shape: &Shape, plant: Plant) -> &'static Shape {
    Box::leak(Box::new(Shape {
        plant,
        minima: super::NO_MINIMA,
        ..*shape
    }))
}

/// One turn as [`Observations`] keeps it: its event's code, its
/// observation's variant and status, and whether the turn's events hold
/// the run's failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Observed {
    code: u8,
    seen: (u8, u16),
    failed: bool,
}

/// A hook keeping each turn as an [`Observed`].
#[derive(Default)]
struct Observations(Vec<Observed>);

impl crate::sim::turn::Hook for Observations {
    fn turn(
        &mut self,
        _: &[u8],
        turn: &crate::sim::turn::Turn,
        events: &[crate::sim::trace::Event],
    ) {
        let seen = turn.observation;
        let failure = crate::net::world_tests::bundle::FAILURE;
        self.0.push(Observed {
            code: turn.event.0[1],
            seen: (seen[0], u16::from_le_bytes([seen[1], seen[2]])),
            failed: events.iter().any(|event| event.kind == failure),
        });
    }
}

/// The world judges the outcome the engine gave a GET, which the driver's
/// terminal folds away: `Failed` and `Incomplete` end one terminal. The
/// wrong form is an engine that reports `Failed` behind a fragment it
/// handed out, planted where the driver's step reads the engine's
/// terminal, ahead of the driver's record of it. The case takes the first
/// swarm root at which the plant's mark stands in a run under the plant
/// and the member itself, with the minima of its profile, passes and
/// counts without it; a root where the mark stands and no check failed
/// ends the case by name. Between those two runs the first unequal pair
/// of a turn's observed variant and status reads `Failed` where the
/// member's run reads `Incomplete` under the same status. The failure is
/// that of the changed read: the planted run's failure stands among the
/// events of that very turn, which collects a read, and the bundle's
/// judge ends the run as a violation of the rule on bytes under an
/// outcome that hands none out. Armed behind more windows than the run
/// closes, the plant leaves the same sequence of those pairs as the
/// member's run. A collector that made the engine's outcome again from
/// the terminal's status and the mark of a handed fragment records
/// `Incomplete` in both runs and passes the plant, and a judge that
/// passed the changed read and raised the rule at a later one records
/// its failure at another turn.
#[test]
fn an_engine_that_reports_failed_behind_a_handed_fragment_fails_the_bytes_check() {
    use crate::sim::turn::End;
    const FAILED: u8 = 4;
    const INCOMPLETE: u8 = 5;
    let observed = |shape: &'static Shape, root: u64| {
        let mut seen = Observations::default();
        let ran = run_for(shape, root, RAISED.total, &mut seen);
        (ran, seen.0)
    };
    let premise = "has an engine end a GET incomplete in a run whose member passes";
    let (root, ((ran, planted), (plain, unplanted))) = first_root(200, premise, |root| {
        let member = super::swarm::member(root);
        let under = observed(planted_on(member, Plant::FailedBehind), root);
        if !under.0.acted {
            return None;
        }
        assert_ne!(
            under.0.failure,
            Some(super::Failure::Unsuccessful(super::UNSEEN)),
            "swarm root {root}: the plant acted and no check caught it"
        );
        let plain = observed(member, root);
        (plain.0.failure.is_none() && plain.0.judged().counts()).then_some((under, plain))
    });
    let member = super::swarm::member(root);
    let pairs = |turns: &[Observed]| turns.iter().map(|turn| turn.seen).collect::<Vec<_>>();
    let first = (unplanted.iter().zip(&planted))
        .position(|(plain, planted)| plain.seen != planted.seen)
        .expect("the plant changed no turn's observation");
    assert_eq!(
        (unplanted[first].seen.0, planted[first].seen),
        (INCOMPLETE, (FAILED, unplanted[first].seen.1)),
        "swarm root {root}: the engine's `Failed` reaches the record of turn {first}"
    );
    assert_eq!(
        (
            planted.iter().position(|turn| turn.failed),
            planted[first].code
        ),
        (Some(first), super::READ),
        "swarm root {root}: the planted run's failure stands at the turn that collects the changed get"
    );
    assert_eq!(
        (ended_as(&ran), ran.failure),
        (
            Some(Outcome::Violation),
            Some(super::Failure::Violation(
                Obligation::Bytes,
                rule!("a GET exposed bytes under an outcome that hands none out")
            ))
        ),
        "swarm root {root}: the end that a bundle's judge gives the planted run, and its first failure"
    );
    assert_eq!(
        (&plain.failure, plain.report.end),
        (&None, End::Done),
        "swarm root {root}: the member passes"
    );
    assert!(plain.judged().counts(), "{:?}", plain.judged());
    let late: &'static Shape = Box::leak(Box::new(Shape {
        plant_after: u32::MAX,
        ..*planted_on(member, Plant::FailedBehind)
    }));
    let (unarmed, unchanged) = observed(late, root);
    assert!(
        pairs(&unchanged) == pairs(&unplanted),
        "swarm root {root}: a plant armed behind the run changed a turn's observation"
    );
    assert_eq!(
        (unarmed.acted, ended_as(&unarmed), unarmed.failure),
        (
            false,
            Some(Outcome::Unsuccessful),
            Some(super::Failure::Unsuccessful(super::NO_EFFECT))
        ),
        "swarm root {root}: the plant stays off until its windows closed"
    );
}

/// The failed-behind plant's mark travels with the get that the plant
/// changed: it stands where a get is collected whose engine's outcome
/// reads `Failed` though a step of that get took a fragment. The wrong
/// form is a mark read from the plant's count of the thread, which stands
/// at whatever get is collected next. Owner 0 holds an object of three
/// fragments, and client 1's get of it is cancelled behind its first
/// fragment, so its driver ends it with no outcome of an engine. The
/// plant stands on the thread and has changed one terminal of an engine,
/// which is none of this get's. The get is collected under the armed
/// plant: it counts as refused with no failure, and the plant's mark does
/// not stand. The swarm run of the case above holds the other half: the
/// mark stands in the run whose own get the plant changed.
#[test]
fn the_failed_behind_plants_mark_stands_at_no_get_but_the_one_it_changed() {
    use crate::net::driver_tests::{fail_behind, failed_behind, failed_behind_count};
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let len = 3 * crate::net::geometry::FRAGMENT_LEN - 100;
    let one_by_one = crate::net::link::LinkLimits {
        tx_slots: 1,
        ..crate::net::link::UNBOUNDED
    };
    let mut judged = false;
    super::partitioned(
        (&setups[..2], &draws, false),
        (4096, one_by_one),
        crate::net::driver::key_number,
        &mut |mut cells, mut clients| {
            let mut checker = checker(2, 1);
            let mut now = 0;
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| cells[0].active(0) && cells[0].active(1),
            );
            let put = cells[0].put(0, 0, content(0, 0, 0, len), false, now);
            assert_eq!(put, super::APPLIED);
            checker.invoked(0, 0, len);
            let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
            cells[0].apply(&collection, now, &mut checker, Plant::None);
            let get = cells[0].get(1, 0, (0, 0), false, now);
            assert_eq!(get, super::APPLIED);
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| crate::net::driver::handed_any() || cells[0].pending(1) == 0,
            );
            assert!(
                crate::net::driver::handed_any() && cells[0].cancellable(1, 0),
                "the premise: a step took a fragment, and the get stands undecided"
            );
            assert_eq!(cells[0].cancel(1, 0, now), super::APPLIED);
            // The plant stands, armed, and has changed the terminal of
            // another get than the one the partition holds.
            let _failing = fail_behind();
            let other = failed_behind(crate::net::fetch::Terminal {
                attempt: crate::net::requests::RequestId::from_wire(0),
                intended_us: now,
                decided_us: now,
                decided_by: crate::net::fetch::Decider::Wait,
                outcome: Fetched::Incomplete(Status::OwnerUnavailable),
            });
            assert_eq!(
                (other.outcome, failed_behind_count()),
                (Fetched::Failed(Status::OwnerUnavailable), 1),
                "the premise: the plant changed one terminal of an engine on this thread"
            );
            checker.planted = true;
            driven_to(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                (u64::MAX, Plant::FailedBehind),
                |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
            );
            assert_eq!(
                (
                    cells[0].pending(1),
                    checker.first.get(),
                    checker.reached.refused
                ),
                (0, None, 1),
                "the premise: the cancelled get was collected and counts as refused"
            );
            assert!(
                !checker.acted,
                "the plant's mark stands at a get whose engine's outcome the plant did not change"
            );
            judged = true;
        },
    );
    assert!(judged);
}

/// A hook counting the invalidates a driver accepted, and the probes the
/// world started behind the first of them.
#[derive(Default)]
struct ProbesBehindAnInvalidate {
    accepted: u64,
    probes: u64,
}

impl crate::sim::turn::Hook for ProbesBehindAnInvalidate {
    fn turn(&mut self, _: &[u8], turn: &crate::sim::turn::Turn, _: &[crate::sim::trace::Event]) {
        let event = turn.event.0;
        let workload = event[0] == crate::sim::choice::Domain::Workload as u8;
        self.probes += u64::from(workload && event[1] == super::PROBE && self.accepted > 0);
        self.accepted +=
            u64::from(workload && event[1] == super::INVALIDATE && turn.outcome == super::APPLIED);
    }
}

/// The healthy drain holds each tracked invalidate until its terminal is
/// collected. The wrong form is a driver that never ends an accepted
/// invalidate. Over versioned sessions on sound links, on roots 3 and 7,
/// a driver accepts an invalidate and the partitions collect no terminal
/// of one: the run leaves the fault phase that accepted it, a sustained
/// phase too, and stays in that phase's drain, where no probe starts
/// behind the accepted invalidate, and the controller's no-progress limit
/// ends the run inconclusive, which counts as no pass. The same runs
/// without the plant start their probes, heal every phase and count. A
/// drain that read the GETs and the upload alone would heal every phase
/// and end the run done, and one that started its probe and held the
/// probe's read would start a probe behind the invalidate.
#[test]
fn a_driver_that_never_ends_an_accepted_invalidate_does_not_heal() {
    use crate::sim::turn::{End, Limit};
    static VERSIONED: Shape = versioned(Plant::None);
    static SUSTAINED: Shape = Shape {
        sustained: true,
        ..versioned(Plant::None)
    };
    for (shape, root) in [
        (&VERSIONED, 3),
        (&VERSIONED, 7),
        (&SUSTAINED, 3),
        (&SUSTAINED, 7),
    ] {
        let named = (shape.sustained, root);
        let phases = u64::from(shape.phases);
        let mut seen = ProbesBehindAnInvalidate::default();
        let ran = {
            let _endless = super::clients::endless();
            run_for(shape, root, RAISED.total, &mut seen)
        };
        assert!(
            seen.accepted > 0,
            "{named:?}: premise: a driver accepted an invalidate"
        );
        assert_eq!(
            seen.probes, 0,
            "{named:?}: a probe started behind an invalidate that has no terminal"
        );
        assert!(
            ran.draining,
            "{named:?}: the run left its fault phase and holds in the drain"
        );
        assert_eq!(
            (ran.report.end, &ran.failure),
            (End::Inconclusive(Limit::NoProgress), &None),
            "{named:?}: {:?}",
            ran.reached
        );
        assert!(ran.reached.healthy < phases, "{named:?}: {:?}", ran.reached);
        assert_eq!(ran.reached.invalidated, 0, "{named:?}");
        // A run that the no-progress limit ended with a failed audit counts
        // as no pass too, and is no inconclusive bundle: the end is asked by
        // its name.
        assert_eq!(
            ended_as(&ran),
            Some(Outcome::Inconclusive),
            "{named:?}: {:?}",
            ran.judged()
        );
        let mut seen = ProbesBehindAnInvalidate::default();
        let plain = run_for(shape, root, RAISED.total, &mut seen);
        assert!(
            seen.accepted > 0 && seen.probes > 0,
            "{named:?}: the sibling starts probes behind its invalidates"
        );
        assert_eq!(
            (&plain.failure, plain.report.end, plain.reached.healthy),
            (&None, End::Done, phases),
            "{named:?}: the sibling heals every phase"
        );
        assert!(plain.judged().counts(), "{named:?}: {:?}", plain.judged());
    }
}

/// A get and an upload that a driver accepted and that never end hold the
/// run as an invalidate does, and such a run counts as no pass. The wrong
/// form is a driver that never ends an accepted operation of the kind: the
/// clients take no terminal of it, so its partition never collects one.
/// On root 3 of the broad profile, plain and with its faults sustained,
/// the run heals no phase: a sustained fault phase keeps its faults for
/// the outstanding operation, and a plain one leaves for the drain, which
/// holds its probes for it. No failure falls, the controller's
/// no-progress limit ends the run, and the bundle's judge ends it
/// inconclusive. The same runs without the plant heal every phase and
/// count. A drain and a fault phase that read the invalidates alone, or
/// nothing, would heal the phase and probe with the operation outstanding.
#[test]
fn a_driver_that_never_ends_an_accepted_get_or_upload_does_not_heal() {
    use super::clients::Unended;
    use crate::sim::turn::{End, Limit};
    static SUSTAINED: Shape = Shape {
        sustained: true,
        ..PROFILES[0]
    };
    for (shape, unended) in [
        (&PROFILES[0], Unended::Gets),
        (&PROFILES[0], Unended::Uploads),
        (&SUSTAINED, Unended::Gets),
        (&SUSTAINED, Unended::Uploads),
    ] {
        let named = (shape.sustained, unended);
        let ran = {
            let _endless = super::clients::never_ending(unended);
            run_root(shape, 3)
        };
        assert_eq!(
            (ran.report.end, &ran.failure, ran.reached.healthy),
            (End::Inconclusive(Limit::NoProgress), &None, 0),
            "{named:?}: {:?}",
            ran.reached
        );
        assert_eq!(
            ran.draining, !shape.sustained,
            "{named:?}: a sustained phase holds in its faults, and a plain one in its drain"
        );
        assert_eq!(
            ended_as(&ran),
            Some(Outcome::Inconclusive),
            "{named:?}: {:?}",
            ran.judged()
        );
        let plain = run_root(shape, 3);
        assert_eq!(
            (&plain.failure, plain.report.end, plain.reached.healthy),
            (&None, End::Done, u64::from(shape.phases)),
            "{named:?}: the sibling heals every phase"
        );
        assert!(plain.judged().counts(), "{named:?}: {:?}", plain.judged());
    }
}

thread_local! {
    /// Whether a case stands inside the submit it sends off its route,
    /// which the key function it gives the drivers reads.
    static OFF_ROUTE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The key function of a driver that routes one operation alone to the
/// next owner: the contract's slot for every key, and the slot after it
/// while the case stands inside the submit it names. A key function is
/// handed the key and the slot count and no request, and a driver calls it
/// inside the submit alone, so the case names that submit.
fn next_owner_while_off_route(key: &[u8; 32], slots: u32) -> u32 {
    let slot = crate::net::driver::key_number(key, slots);
    if OFF_ROUTE.get() && slots > 0 {
        (slot + 1) % slots
    } else {
        slot
    }
}

/// `submit` with the drivers' key function sending what it submits to the
/// next owner.
fn off_route<T>(submit: impl FnOnce() -> T) -> T {
    OFF_ROUTE.set(true);
    let submitted = submit();
    OFF_ROUTE.set(false);
    submitted
}

/// Whether `event` collects the outcome of partition `cell`'s upload.
fn collects_the_upload_of(cell: u8, event: &super::Candidate) -> bool {
    event.0[0] == crate::sim::choice::Domain::Workload as u8
        && event.0[1] == super::OUTCOME
        && event.0[2] == cell
}

/// Drives the partitions and the clients until the upload that partition
/// `cell` holds has its terminal, and returns the event that collects its
/// outcome, which the drive leaves out.
fn upload_ended(
    cells: &mut [Box<dyn super::Cell + '_>],
    clients: &mut (dyn super::Logical + '_),
    checker: &mut Checker,
    now: &mut u64,
    cell: u8,
) -> super::Candidate {
    let collects = |event: &super::Candidate| collects_the_upload_of(cell, event);
    driven_together((&mut *cells, clients), checker, now, |_, _, runnable| {
        runnable.iter().any(collects)
    });
    let mut runnable = Vec::new();
    cells[usize::from(cell)].runnable(*now, &mut runnable);
    (runnable.into_iter().find(collects)).expect("the upload ended with its outcome uncollected")
}

/// The routing rule's violation, as a run's first failure.
fn off_its_route() -> Option<super::Failure> {
    Some(super::Failure::Violation(
        Obligation::History,
        cataloged("a key was served from an owner its routing contract does not name"),
    ))
}

/// An acknowledgment moves a key's floor and earns its count only where
/// the endpoint that decided it is the owner the key's routing contract
/// names. The wrong form is a key function that sends the invalidate alone
/// to the next owner. Key 0's upload goes to owner 0, which publishes and
/// binds it, and the invalidate of key 0, tracked at partition 0, leaves
/// for owner 1, which holds no object of the key. While owner 1's links
/// lose every datagram, no acknowledgment of that invalidate is handed
/// out and nothing fails: the submit and the send are no violation. On sound
/// links owner 1 acknowledges, and the routing rule fails in the step in
/// which the clients hand the partition that terminal, `Acknowledged`
/// under endpoint 1, with no GET issued: the acknowledgment raises no
/// floor, earns no count and covers no upload. A checker that took the
/// acknowledgment under whatever endpoint its terminal names would count
/// it and leave owner 0's binding unjudged, and a judge that refused the
/// send would fail with no acknowledgment handed out.
#[test]
fn an_invalidate_the_next_owner_acknowledged_fails_the_routing_rule_at_its_acknowledgment() {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut judged = false;
    super::partitioned(
        (&setups[..2], &draws, true),
        (4096, crate::net::link::UNBOUNDED),
        next_owner_while_off_route,
        &mut |mut cells, mut clients| {
            let mut checker = checker(2, 1);
            let mut now = 0;
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| cells[0].active(0) && cells[1].active(0),
            );
            let put = cells[0].put(0, 0, content(0, 0, 0, 2000), false, now);
            assert_eq!(put, super::APPLIED);
            checker.invoked(0, 0, 2000);
            let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
            cells[0].apply(&collection, now, &mut checker, Plant::None);
            assert!(
                checker.keys[0].uploads[&0].published && checker.first.get().is_none(),
                "the premise: owner 0 published key 0's upload"
            );
            let floor = checker.floor(0);
            let judgment = |checker: &Checker| {
                (
                    checker.first.get(),
                    checker.reached.invalidated,
                    checker.floor(0),
                    checker.keys[0].uploads[&0].covered,
                )
            };
            let _witness = super::clients::witnessing();
            let handed = |ended: Ended| {
                (super::clients::witnessed().into_iter())
                    .filter(|(outcome, _)| *outcome == ended)
                    .map(|(_, endpoint)| endpoint)
                    .collect::<Vec<_>>()
            };
            // Owner 1 answers nothing: no acknowledgment of the invalidate
            // sent to it is handed out, and the judge holds no failure.
            cells[1].set_faults(
                super::link_faults(100, 0, 0, 0),
                super::SOUND,
                crate::net::link::TxRelease::AtDelivery,
            );
            let invalidate = off_route(|| cells[0].invalidate(0, now, &mut checker, Plant::None));
            assert_eq!(invalidate, super::APPLIED);
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |_, checker, _| {
                    checker.first.get().is_some() || !super::clients::witnessed().is_empty()
                },
            );
            assert_eq!(
                (handed(Ended::Acknowledged), judgment(&checker)),
                (Vec::new(), (None, 0, floor, false)),
                "an invalidate no owner acknowledged fails nothing: {:?}",
                super::clients::witnessed()
            );
            // The invalidate sent to the silent owner has ended, ahead of
            // the links' return: one terminal was handed out, and it is no
            // acknowledgment. An arm that stopped with the invalidate
            // still out would show nothing of a lost one, and the owner
            // could acknowledge that first invalidate behind the heal. The
            // terminal holds an admission, the turn in which a transport
            // took the INVALIDATE: the invalidate left its driver, and an
            // invalidate that its driver ended unsent, with no frame taken,
            // would hold none. Owner 0's links are sound and it answered
            // nothing of the kind, so the frame left toward owner 1.
            let lost = super::clients::witnessed();
            assert!(
                matches!(lost[..], [(ended, _)] if ended != Ended::Acknowledged)
                    && super::clients::witnessed_admissions() == [true],
                "the premise: the invalidate sent to the silent owner left its driver and ended with no acknowledgment, and the clients handed out {lost:?}"
            );
            // Owner 1 answers again and acknowledges the next one.
            cells[1].set_faults(
                crate::net::link::Faults::default(),
                super::SOUND,
                crate::net::link::TxRelease::AtDelivery,
            );
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| cells[0].active(0) && cells[1].active(0),
            );
            let invalidate = off_route(|| cells[0].invalidate(0, now, &mut checker, Plant::None));
            assert_eq!(invalidate, super::APPLIED);
            assert_eq!(judgment(&checker), (None, 0, floor, false), "at the submit");
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |_, checker, _| {
                    checker.first.get().is_some() || !handed(Ended::Acknowledged).is_empty()
                },
            );
            assert_eq!(
                (handed(Ended::Acknowledged), judgment(&checker)),
                (vec![Some(1)], (off_its_route(), 0, floor, false)),
                "the acknowledgment owner 1 decided fails in the step that hands it out"
            );
            judged = true;
        },
    );
    assert!(judged);
}

/// A publication moves a key's floor and earns its count only where the
/// endpoint that decided it is the owner the key's routing contract names.
/// The wrong form is a key function that sends the upload alone to the
/// next owner. The object of key 0 names owner 0 at version 3, above the
/// key's floor, and is uploaded through partition 0, which tracks it,
/// while the drivers send it to owner 1, which publishes it. The routing
/// rule fails where that publication is collected, with no GET issued:
/// the terminal handed out is `Published` under endpoint 1, and the
/// publication raises no floor, earns no count and leaves the upload
/// unread as published. A checker that judged the publication under the
/// partition that tracks it would count it and raise the floor to 3. The
/// upload records the contract's owner, so the rule's first comparison
/// passes and the endpoint's raises the failure, by its name. No
/// generated run of a wrong-owner control holds that history: there every
/// upload of key 0 records the owner the drivers send it to.
#[test]
fn a_publication_the_next_owner_decided_fails_the_routing_rule_at_its_collection() {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut judged = false;
    super::partitioned(
        (&setups[..2], &draws, false),
        (4096, crate::net::link::UNBOUNDED),
        next_owner_while_off_route,
        &mut |mut cells, mut clients| {
            let mut checker = checker(2, 1);
            checker.keys[0].next = Some(3);
            let mut now = 0;
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| cells[0].active(0) && cells[1].active(0),
            );
            let put = off_route(|| cells[0].put(0, 3, content(0, 3, 0, 2000), false, now));
            assert_eq!(put, super::APPLIED);
            checker.invoked(0, 0, 2000);
            let floor = checker.floor(0);
            assert!(
                floor < 3,
                "the premise: the upload's version is above the floor"
            );
            let _witness = super::clients::witnessing();
            let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
            assert_eq!(checker.first.get(), None, "the upload through partition 0");
            let outcome = cells[0].apply(&collection, now, &mut checker, Plant::None);
            assert_eq!(
                (outcome, super::clients::witnessed()),
                (
                    super::super::upload_code(UploadOutcome::Published),
                    vec![(Ended::Published, Some(1))]
                ),
                "the premise: partition 0 tracks the upload, and owner 1 published it"
            );
            assert_eq!(
                (
                    checker.first.get(),
                    checker.reached.published,
                    checker.floor(0),
                    checker.keys[0].uploads[&3].published,
                ),
                (off_its_route(), 0, floor, false),
                "the publication owner 1 decided is judged by its deciding endpoint"
            );
            assert_eq!(
                checker.raised.get(),
                Some((super::Comparison::Endpoint, super::Judgment::Publication)),
                "the endpoint's comparison raised it, behind a recorded owner that is the contract's"
            );
            judged = true;
        },
    );
    assert!(judged);
}

/// A collected publication is held to the contract's owner by two
/// comparisons in one order: the owner its upload records first, the
/// endpoint its terminal names second. The contract gives key 0 to owner
/// 0. A publication whose upload records owner 0 under a terminal that
/// names endpoint 1 fails the routing rule by the endpoint's comparison,
/// by its name, and its twin that holds both fails nothing. One whose
/// upload records owner 1 fails it by the recorded owner's, under
/// endpoint 0 and under endpoint 1 alike. The first row is the history in
/// which the recorded owner is right and the endpoint is wrong. No
/// generated run of a wrong-owner control holds it, since every upload
/// there records the owner the drivers send it to, so a checker that lost
/// the second comparison would still fail both controls on the first:
/// this row and the collections of the cases beside it are what refuse
/// such a checker. A publication whose upload the checker holds no record
/// of fails by the recorded owner's comparison as well, under the
/// contract's endpoint: with no record there is no owner to read, and the
/// comparison certifies none. A guard that read an existing entry alone
/// would pass that publication on to the floor and the count.
#[test]
fn a_publication_is_held_to_its_recorded_owner_and_then_to_its_terminals_endpoint() {
    use super::{Comparison, Judgment};
    // The owner the upload records, where the checker holds a record of
    // it, the endpoint its terminal names, and the comparison that refuses
    // the publication.
    for (recorded, endpoint, refused) in [
        (Some(0), 1, Some(Comparison::Endpoint)),
        (Some(0), 0, None),
        (Some(1), 0, Some(Comparison::Recorded)),
        (Some(1), 1, Some(Comparison::Recorded)),
        (None, 0, Some(Comparison::Recorded)),
    ] {
        let checker = {
            let mut checker = fresh();
            if let Some(recorded) = recorded {
                checker.invoked(0, recorded, 2000);
            }
            checker
        };
        let routed = checker.published_on_route(0, 0, Some(endpoint));
        assert_eq!(
            (routed, checker.first.get(), checker.raised.get()),
            match refused {
                Some(comparison) => (
                    false,
                    off_its_route(),
                    Some((comparison, Judgment::Publication))
                ),
                None => (true, None, None),
            },
            "an upload that records owner {recorded:?}, published under endpoint {endpoint}"
        );
    }
}

/// A publication and an acknowledgment count only under a terminal that
/// names the contract's owner as it stands: an endpoint is present, and
/// its whole number is the owner's. The wrong form is a terminal of key
/// 0, which owner 0 holds, that names no endpoint, and one that names
/// endpoint 256, whose low eight bits read 0. Owner 0 publishes key 0's
/// upload and acknowledges its invalidate, and the clients hand the
/// partition each terminal under the planted endpoint: under none and
/// under 256 the routing rule fails at the publication, which earns no
/// count, raises no floor and marks no upload, and likewise at the
/// acknowledgment; under endpoint 0 both count. A judge that put the
/// tracking partition in the place of a missing endpoint, or narrowed the
/// endpoint to eight bits, would count all three.
#[test]
fn a_decision_counts_under_no_missing_endpoint_and_under_no_number_above_the_owners() {
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    for (named, counts) in [(None, false), (Some(256), false), (Some(0), true)] {
        for acknowledged in [false, true] {
            let mut judged = false;
            super::partitioned(
                (&setups[..2], &draws, true),
                (4096, crate::net::link::UNBOUNDED),
                crate::net::driver::key_number,
                &mut |mut cells, mut clients| {
                    let mut checker = checker(2, 1);
                    checker.keys[0].next = Some(3);
                    let mut now = 0;
                    driven_together(
                        (&mut cells[..], &mut *clients),
                        &mut checker,
                        &mut now,
                        |cells, _, _| cells[0].active(0),
                    );
                    let put = cells[0].put(0, 3, content(0, 3, 0, 2000), false, now);
                    assert_eq!(put, super::APPLIED);
                    checker.invoked(0, 0, 2000);
                    let floor = checker.floor(0);
                    let collection =
                        upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                    // The acknowledgment's arm judges behind an honest
                    // publication; the publication's arm plants here.
                    let planted = (!acknowledged).then(|| super::clients::naming(named));
                    cells[0].apply(&collection, now, &mut checker, Plant::None);
                    drop(planted);
                    // The turn's record names the endpoint as the terminal
                    // gives it, and puts no owner in the place of none or
                    // of a number that no owner has.
                    let recorded = match named.filter(|_| !acknowledged) {
                        Some(endpoint) => endpoint as u16,
                        None if acknowledged => 0,
                        None => u16::MAX,
                    };
                    assert_eq!(
                        cells[0].take_collected(),
                        super::Collected::Put(0, recorded, UploadOutcome::Published),
                        "the turn's record of a publication under endpoint {named:?}"
                    );
                    let routed = if counts || acknowledged {
                        None
                    } else {
                        off_its_route()
                    };
                    let published = counts || acknowledged;
                    assert_eq!(
                        (
                            checker.first.get(),
                            checker.reached.published,
                            checker.floor(0),
                            checker.keys[0].uploads[&3].published,
                        ),
                        (
                            routed,
                            u64::from(published),
                            if published { 3 } else { floor },
                            published
                        ),
                        "a publication under endpoint {named:?}"
                    );
                    if !acknowledged {
                        judged = true;
                        return;
                    }
                    let floor = checker.floor(0);
                    let _planted = super::clients::naming(named);
                    let invalidate = cells[0].invalidate(0, now, &mut checker, Plant::None);
                    assert_eq!(invalidate, super::APPLIED);
                    driven_together(
                        (&mut cells[..], &mut *clients),
                        &mut checker,
                        &mut now,
                        |_, checker, _| {
                            checker.first.get().is_some() || checker.reached.invalidated > 0
                        },
                    );
                    assert_eq!(
                        (
                            checker.first.get(),
                            checker.reached.invalidated,
                            checker.floor(0),
                            checker.keys[0].uploads[&3].covered,
                        ),
                        if counts {
                            (None, 1, 4, true)
                        } else {
                            (off_its_route(), 0, floor, false)
                        },
                        "an acknowledgment under endpoint {named:?}"
                    );
                    judged = true;
                },
            );
            assert!(judged, "endpoint {named:?}");
        }
    }
}

/// A get that took a fragment and did not end complete is judged on the
/// bytes it took, by the record of them. The wrong form is a known take
/// whose record of bytes is lost. Owner 0 holds an object of key 0 of
/// three fragments, and each link holds one transmit reference at a time,
/// so the fragments reach a client one by one. Client 1 asks for the
/// object and is cancelled behind the first fragment a step of its get
/// took, so its driver ends the get cancelled with the mark of a take:
/// the case holds the terminal handed out to `Cancelled` under no
/// endpoint, with no outcome of an engine. With the record of the bytes
/// armed, the bytes
/// are a prefix of the upload and the get counts as refused with no
/// failure. Under a record whose entry holds another first byte, the
/// bytes are a prefix of no upload, and the get fails the rule on bytes
/// that no one upload of its key wrote: a cancelled get's bytes are held
/// to a prefix, and are not waved through for the ending. Under clients
/// that arm no record of the bytes, the same get
/// fails the rule on an incomplete GET that exposed none, and so it does
/// under a record that keeps the get's entry with no byte in it: an entry
/// of no byte says as little of what the take handed out as no entry.
/// Where the marks of the takes start over behind the take, the record
/// holds the get's bytes under no mark of a take: bytes that no step is
/// known to have taken are no evidence of what an engine handed out,
/// though they are a prefix of the upload, and the get fails the rule on
/// bytes under an ending that hands none out.
/// Each way the
/// get leaves the checker no exact read: the one it held from before
/// stands for no later get. A judge that
/// read a lost record as a read of no byte would count the refusal and
/// check no prefix, and one that asked for the record only where the mark
/// stands would count the unmarked prefix as a refusal and learn its
/// version.
#[test]
fn a_cancelled_get_whose_take_left_no_record_of_its_bytes_fails_the_bytes_check() {
    use crate::net::driver::Outcome as Ended;
    /// What the clients hand a partition as the record of the get's bytes.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Record {
        Kept,
        Garbled,
        Unarmed,
        Emptied,
        Unmarked,
    }
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let len = 3 * crate::net::geometry::FRAGMENT_LEN - 100;
    let one_by_one = crate::net::link::LinkLimits {
        tx_slots: 1,
        ..crate::net::link::UNBOUNDED
    };
    for record in [
        Record::Kept,
        Record::Garbled,
        Record::Unarmed,
        Record::Emptied,
        Record::Unmarked,
    ] {
        let _unarmed = (record == Record::Unarmed).then(super::clients::unarmed);
        let _emptied = (record == Record::Emptied).then(super::clients::emptied);
        let _garbled = (record == Record::Garbled).then(super::clients::garbled);
        let mut judged = false;
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, one_by_one),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 1);
                let mut now = 0;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0) && cells[0].active(1),
                );
                let put = cells[0].put(0, 0, content(0, 0, 0, len), false, now);
                assert_eq!(put, super::APPLIED);
                checker.invoked(0, 0, len);
                let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                cells[0].apply(&collection, now, &mut checker, Plant::None);
                assert!(
                    checker.keys[0].uploads[&0].published && checker.first.get().is_none(),
                    "the premise: owner 0 published key 0's upload"
                );
                let _witness = super::clients::witnessing();
                let get = cells[0].get(1, 0, (0, 0), false, now);
                assert_eq!(get, super::APPLIED);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| crate::net::driver::handed_any() || cells[0].pending(1) == 0,
                );
                assert!(
                    crate::net::driver::handed_any() && cells[0].cancellable(1, 0),
                    "the premise: a step took a fragment, and the get stands undecided"
                );
                // The checker holds an exact read from before this get.
                checker.last = Some((0, 0, 0));
                assert_eq!(cells[0].cancel(1, 0, now), super::APPLIED);
                // The marks start over: the record keeps the get's bytes,
                // and no mark says that a step of the get took them.
                let _marks = (record == Record::Unmarked).then(crate::net::driver::mark);
                assert_eq!(
                    crate::net::driver::handed_any(),
                    record != Record::Unmarked,
                    "{record:?}: the premise: the mark of the get's take stands, but where the marks started over"
                );
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
                );
                assert_eq!(
                    (
                        super::clients::witnessed(),
                        super::clients::witnessed_engines()
                    ),
                    (vec![(Ended::Cancelled, None)], vec![None]),
                    "{record:?}: the premise: the driver ended the get cancelled, with no outcome of an engine"
                );
                let failed = |rule| {
                    Some(super::Failure::Violation(
                        Obligation::Bytes,
                        cataloged(rule),
                    ))
                };
                assert_eq!(
                    (checker.first.get(), checker.reached.refused, checker.last),
                    match record {
                        Record::Kept => (None, 1, None),
                        Record::Garbled => {
                            let rule =
                                "an incomplete GET exposed bytes no one upload of its key wrote";
                            (failed(rule), 0, None)
                        }
                        Record::Unarmed | Record::Emptied => {
                            (failed("an incomplete GET exposed no bytes"), 0, None)
                        }
                        Record::Unmarked => {
                            let rule = "a GET exposed bytes under an outcome that hands none out";
                            (failed(rule), 0, None)
                        }
                    },
                    "{record:?}: a cancelled get behind a take"
                );
                judged = true;
            },
        );
        assert!(judged);
    }
}

/// A get that ends `OwnerUnavailable` is one that no endpoint of its slot
/// admitted: no step of it ran at an engine, so it took nothing and holds
/// no byte, and it is judged apart from a get that its driver ended by a
/// cancel or at its deadline, whose steps may have taken fragments. The
/// wrong form is a driver that reports `OwnerUnavailable` for a get that
/// took a fragment. Owner 0 holds an object of key 0 of three fragments,
/// and each link holds one transmit reference at a time. In the first
/// three rows client 1 asks for the object and is cancelled behind the
/// first fragment a step of its get took:
///
/// 1. the driver's own terminal, `Cancelled`: the bytes are a prefix of
///    the upload, and the get counts as refused with no failure;
/// 2. the same take and the same prefix under a terminal that reads
///    `OwnerUnavailable`, which the planted driver reports: the get fails
///    the rule on a GET that exposed bytes under an outcome that hands
///    none out;
/// 3. the planted driver under clients that arm no record of the bytes,
///    so the mark of a take stands alone: the get fails the same rule;
/// 4. a get submitted ahead of client 1's session with owner 0, which the
///    driver itself ends `OwnerUnavailable` with no take: it counts as
///    refused with no failure, and its key learns no publication.
///
/// In each row the get leaves the checker no exact read. A judge that
/// reads a driver's three endings as one passes row 2 as it passes row 1.
#[test]
fn a_get_that_no_endpoint_admitted_took_nothing_and_holds_no_byte() {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let len = 3 * crate::net::geometry::FRAGMENT_LEN - 100;
    let one_by_one = crate::net::link::LinkLimits {
        tx_slots: 1,
        ..crate::net::link::UNBOUNDED
    };
    // Each row: whether a step of the get takes a fragment, whether the
    // planted driver reports its terminal, and whether the clients arm the
    // record of the bytes; then the outcome the driver wrote, whether the
    // get fails the rule, and the count of refused gets.
    let rows = [
        ((true, false, true), (Ended::Cancelled, false, 1)),
        ((true, true, true), (Ended::Cancelled, true, 0)),
        ((true, true, false), (Ended::Cancelled, true, 0)),
        ((false, false, true), (Ended::OwnerUnavailable, false, 1)),
    ];
    let mut judged = Vec::new();
    for ((taken, planted, armed), _) in rows {
        let _unarmed = (!armed).then(super::clients::unarmed);
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, one_by_one),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 1);
                let mut now = 0;
                if taken {
                    driven_together(
                        (&mut cells[..], &mut *clients),
                        &mut checker,
                        &mut now,
                        |cells, _, _| cells[0].active(0) && cells[0].active(1),
                    );
                    let put = cells[0].put(0, 0, content(0, 0, 0, len), false, now);
                    assert_eq!(put, super::APPLIED);
                    checker.invoked(0, 0, len);
                    let collection =
                        upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                    cells[0].apply(&collection, now, &mut checker, Plant::None);
                    assert!(
                        checker.keys[0].uploads[&0].published && checker.first.get().is_none(),
                        "the premise: owner 0 published key 0's upload"
                    );
                }
                let _witness = super::clients::witnessing();
                let get = cells[0].get(1, 0, (0, 0), false, now);
                assert_eq!(get, super::APPLIED);
                if taken {
                    driven_together(
                        (&mut cells[..], &mut *clients),
                        &mut checker,
                        &mut now,
                        |cells, _, _| crate::net::driver::handed_any() || cells[0].pending(1) == 0,
                    );
                    assert!(
                        crate::net::driver::handed_any() && cells[0].cancellable(1, 0),
                        "the premise: a step took a fragment, and the get stands undecided"
                    );
                    assert_eq!(cells[0].cancel(1, 0, now), super::APPLIED);
                } else {
                    assert!(
                        !cells[0].active(1),
                        "the premise: client 1 holds no session with owner 0"
                    );
                }
                // The checker holds an exact read from before this get.
                checker.last = Some((0, 0, 0));
                let _planted = planted.then(super::clients::unadmitting);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
                );
                let wrote: Vec<_> = (super::clients::witnessed().into_iter())
                    .map(|(outcome, _)| outcome)
                    .collect();
                judged.push((
                    wrote,
                    (crate::net::driver::handed_any(), cells[0].pending(1)),
                    (checker.first.get(), checker.reached.refused),
                    (checker.last, checker.keys[0].published),
                ));
            },
        );
    }
    let expected: Vec<_> = (rows.into_iter())
        .map(|((taken, ..), (wrote, fails, refused))| {
            let failure = fails.then(|| {
                super::Failure::Violation(
                    Obligation::Bytes,
                    cataloged("a GET exposed bytes under an outcome that hands none out"),
                )
            });
            // The collection took the get's mark, and the key holds the
            // publication the premise collected and no other.
            (vec![wrote], (false, 0), (failure, refused), (None, taken))
        })
        .collect();
    assert_eq!(
        judged, expected,
        "the four rows: a cancelled get behind a take, the same get reported as unadmitted with and without the record of its bytes, and a get that no endpoint admitted"
    );
}

/// A get with bytes is judged under the endpoint that handed them, and
/// each endpoint is read at its full width. Owner 0 holds an object of key
/// 0 of three fragments, each link holds one transmit reference at a
/// time, and client 1's get of it is cancelled behind the first fragment
/// a step of it took, so the driver's record of its takes names endpoint
/// 0 and its terminal names none. The clients hand that terminal out
/// under four endpoints:
///
/// 1. the driver's own, none: the get is judged under the endpoint that
///    handed it bytes, counts as refused, and the turn's record names
///    owner 0;
/// 2. endpoint 0, which handed the bytes: a driver ends a get by its
///    caller's cancel on no reply of an owner, so a cancel's terminal
///    that names an endpoint was ended by no cancel of a driver;
/// 3. endpoint 256, whose low eight bits read 0: no owner of the run has
///    that number, the get could read no upload, and the turn's record
///    names 256;
/// 4. endpoint 1, another than the one that handed the bytes: no owner
///    served the get as its terminal says, and it could read no upload.
///
/// Row 2 ends the run unsuccessful under the text of an ending whose
/// cause does not stand, and counts no refused get: its bytes are a
/// prefix of the upload, so no rule of the cache fails first.
/// Rows 3 and 4 fail the rule on an incomplete GET that exposed bytes of a
/// version or owner it could not read. A judge that narrowed the endpoint
/// to eight bits counts row 3 as refused, with a record that names owner
/// 0, as it counts row 1, and a judge that held a cancel to its issuer
/// alone counts row 2 so.
///
/// A reply of an owner decides no cancel, so the agreement of the
/// terminal's endpoint with the one that handed the bytes is held on a
/// get that an owner's reply ended, whose terminal names that owner by
/// right. In four more rows owner 0's device fails every read behind the
/// first fragment that a step of the get took, so owner 0's reply ends
/// the get incomplete, and the driver's terminal names endpoint 0:
///
/// 5. the driver's own, endpoint 0, which handed the bytes: the get
///    counts as refused, and the turn's record names owner 0;
/// 6. none: the get is judged under the endpoint that handed it bytes,
///    and counts as refused;
/// 7. endpoint 256, and 8. endpoint 1: as rows 3 and 4.
#[test]
fn a_get_with_bytes_is_judged_under_the_endpoint_that_handed_them_at_its_full_width() {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let len = 3 * crate::net::geometry::FRAGMENT_LEN - 100;
    let one_by_one = crate::net::link::LinkLimits {
        tx_slots: 1,
        ..crate::net::link::UNBOUNDED
    };
    let unreadable = || {
        Some(super::Failure::Violation(
            Obligation::History,
            cataloged("an incomplete GET exposed bytes of a version or owner it could not read"),
        ))
    };
    // Each row: whether an engine ends the get, and the endpoint the
    // clients hand the terminal out under, where they plant one; then the
    // owner the turn's record names, the run's first failure and the count
    // of refused gets.
    let rows = [
        ((false, None), (0, None, 1)),
        (
            (false, Some(Some(0))),
            (0, Some(super::Failure::Unsuccessful(super::UNCAUSED)), 0),
        ),
        ((false, Some(Some(256))), (256, unreadable(), 0)),
        ((false, Some(Some(1))), (1, unreadable(), 0)),
        ((true, None), (0, None, 1)),
        ((true, Some(None)), (0, None, 1)),
        ((true, Some(Some(256))), (256, unreadable(), 0)),
        ((true, Some(Some(1))), (1, unreadable(), 0)),
    ];
    let mut judged = Vec::new();
    for ((partial, named), _) in &rows {
        let partial = *partial;
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, one_by_one),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 1);
                let mut now = 0;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0) && cells[0].active(1),
                );
                let put = cells[0].put(0, 0, content(0, 0, 0, len), false, now);
                assert_eq!(put, super::APPLIED);
                checker.invoked(0, 0, len);
                let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                cells[0].apply(&collection, now, &mut checker, Plant::None);
                assert!(
                    checker.keys[0].uploads[&0].published && checker.first.get().is_none(),
                    "the premise: owner 0 published key 0's upload"
                );
                let _witness = super::clients::witnessing();
                let get = cells[0].get(1, 0, (0, 0), false, now);
                assert_eq!(get, super::APPLIED);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| crate::net::driver::handed_any() || cells[0].pending(1) == 0,
                );
                assert!(
                    crate::net::driver::handed_any() && cells[0].cancellable(1, 0),
                    "the premise: a step took a fragment, and the get stands undecided"
                );
                if partial {
                    // Owner 0's device fails every read from here on, so
                    // the owner ends the get behind the fragment it sent.
                    cells[0].set_faults(
                        crate::net::link::Faults::default(),
                        super::DeviceFaults {
                            read_error: 100,
                            ..super::SOUND
                        },
                        crate::net::link::TxRelease::AtDelivery,
                    );
                } else {
                    assert_eq!(cells[0].cancel(1, 0, now), super::APPLIED);
                }
                // The record of the turn that collects the get holds that
                // collection alone.
                let _upload = cells[0].take_collected();
                let _named = named.map(super::clients::naming);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
                );
                let engines = super::clients::witnessed_engines();
                if partial {
                    assert!(
                        super::clients::witnessed() == [(Ended::Failed, Some(0))]
                            && matches!(engines[..], [Some(Fetched::Incomplete(_))]),
                        "the premise: owner 0's reply ended the get behind a fragment, and the driver's terminal names endpoint 0: {:?}, {engines:?}",
                        super::clients::witnessed()
                    );
                } else {
                    assert_eq!(
                        (super::clients::witnessed(), engines),
                        (vec![(Ended::Cancelled, None)], vec![None]),
                        "the premise: the driver ended the get by the cancel, under no endpoint"
                    );
                }
                let recorded = match cells[0].take_collected() {
                    super::Collected::Get(1, owner, _) => Some(owner),
                    _ => None,
                };
                judged.push((recorded, checker.first.get(), checker.reached.refused));
            },
        );
    }
    let expected: Vec<_> = (rows.into_iter())
        .map(|(_, (recorded, failure, refused))| (Some(recorded), failure, refused))
        .collect();
    assert_eq!(
        judged, expected,
        "the eight rows: the owner the turn's record names, the first failure and the refused gets"
    );
}

/// An ending of a get that its driver alone gives counts only where its
/// cause stands, which the terminal's outcome does not prove: a cancel is
/// the issuer's own, taken ahead of the get's deadline, a deadline is the
/// one the get was submitted with, neither names an endpoint, since no
/// reply of an owner decided it, a
/// get that no endpoint admitted has no admission time and names no
/// endpoint, and the driver fails a get that its engine completed only
/// for a fragment's manifest that names allocation zero, which its test
/// record keeps beside the engine's outcome. Owner 0 holds an object of
/// key 0 of three fragments, client 1 holds its session with owner 0, so
/// an engine admits its get at the submit, and the get takes one of four
/// courses: it is cancelled at its submit, ahead of any fragment; owner
/// 0's links lose every datagram and it ends at its deadline; on the same
/// links its issuer cancels it at its deadline, where the driver ends it
/// `Expired`; or it runs
/// to the engine's `Complete`. The rows:
///
/// 1. the cancelled get under the driver's own terminal counts as refused;
/// 2. the same get reported `OwnerUnavailable`, with its admission time
///    and no take, is no get that no endpoint admitted;
/// 3. the same get reported `Expired` ended ahead of its deadline;
/// 4. the get that ended at its deadline counts as refused;
/// 5. the same get reported `Cancelled` was cancelled by no issuer;
/// 6. the completed get whose fragments' manifests the driver reads as
///    naming allocation zero is failed by its driver and counts as refused,
///    its bytes a prefix of the upload;
/// 7. the completed get of a correctly allocated object, reported as
///    failed for its integrity, has no manifest that names allocation zero;
/// 8. the cancelled get of row 1 under a terminal that names endpoint 0
///    was ended by no cancel of a driver;
/// 9. the get of row 4 under a terminal that names endpoint 0 was ended
///    by no deadline of a driver;
/// 10. the get that its issuer cancelled at its deadline, which the driver
///     ended `Expired`, counts as refused;
/// 11. the same get reported `Cancelled` was taken at its deadline, where
///     a driver ends a get by the deadline and by no cancel.
///
/// Rows 2, 3, 5, 7, 8, 9 and 11 end the run unsuccessful under the text of
/// an ending whose cause does not stand, count no refused get and raise no
/// violation of a cache rule. A judge that read the terminal's outcome
/// alone counts each of the seven as refused, as it counts rows 1, 4, 6
/// and 10, and one that held a cancel to its issuer's word alone counts
/// rows 8 and 11.
#[test]
fn a_drivers_own_ending_of_a_get_counts_only_where_its_cause_stands() {
    use crate::net::driver::Outcome as Ended;
    #[derive(Clone, Copy, PartialEq)]
    enum Course {
        Cancelled,
        Expires,
        CancelledAtItsDeadline,
        Completes,
    }
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let len = 3 * crate::net::geometry::FRAGMENT_LEN - 100;
    let uncaused = || Some(super::Failure::Unsuccessful(super::UNCAUSED));
    // Each row: the get's course, whether the driver reads each manifest as
    // naming allocation zero, the ending the planted driver reports in
    // the place of its own, and the endpoint it names in the place of its
    // own; then the outcome the driver wrote, the run's first failure and
    // the count of refused gets.
    let rows = [
        (
            (Course::Cancelled, false, None, None),
            (Ended::Cancelled, None, 1),
        ),
        (
            (
                Course::Cancelled,
                false,
                Some(Ended::OwnerUnavailable),
                None,
            ),
            (Ended::Cancelled, uncaused(), 0),
        ),
        (
            (Course::Cancelled, false, Some(Ended::Expired), None),
            (Ended::Cancelled, uncaused(), 0),
        ),
        (
            (Course::Expires, false, None, None),
            (Ended::Expired, None, 1),
        ),
        (
            (Course::Expires, false, Some(Ended::Cancelled), None),
            (Ended::Expired, uncaused(), 0),
        ),
        (
            (Course::Completes, true, None, None),
            (Ended::Failed, None, 1),
        ),
        (
            (Course::Completes, false, Some(Ended::Failed), None),
            (Ended::Complete, uncaused(), 0),
        ),
        (
            (Course::Cancelled, false, None, Some(0)),
            (Ended::Cancelled, uncaused(), 0),
        ),
        (
            (Course::Expires, false, None, Some(0)),
            (Ended::Expired, uncaused(), 0),
        ),
        (
            (Course::CancelledAtItsDeadline, false, None, None),
            (Ended::Expired, None, 1),
        ),
        (
            (
                Course::CancelledAtItsDeadline,
                false,
                Some(Ended::Cancelled),
                None,
            ),
            (Ended::Expired, uncaused(), 0),
        ),
    ];
    let mut judged = Vec::new();
    for &((course, zero, reported, named), (wrote, ..)) in &rows {
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, crate::net::link::UNBOUNDED),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 1);
                let mut now = 0;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0) && cells[0].active(1),
                );
                let put = cells[0].put(0, 0, content(0, 0, 0, len), false, now);
                assert_eq!(put, super::APPLIED);
                checker.invoked(0, 0, len);
                let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                cells[0].apply(&collection, now, &mut checker, Plant::None);
                assert!(
                    checker.keys[0].uploads[&0].published
                        && checker.first.get().is_none()
                        && cells[0].active(1),
                    "the premise: owner 0 published key 0's upload, and client 1 holds its session with owner 0"
                );
                if course == Course::Expires || course == Course::CancelledAtItsDeadline {
                    cells[0].set_faults(
                        super::link_faults(100, 0, 0, 0),
                        super::SOUND,
                        crate::net::link::TxRelease::AtDelivery,
                    );
                }
                let _witness = super::clients::witnessing();
                let _zero = zero.then(crate::net::driver_tests::name_allocation_zero);
                let deadline = now + super::super::WAIT_US;
                let get = cells[0].get(1, 0, (0, 0), false, now);
                assert_eq!(get, super::APPLIED);
                if course == Course::Cancelled {
                    assert_eq!(cells[0].cancel(1, 0, now), super::APPLIED);
                }
                if course == Course::CancelledAtItsDeadline {
                    driven_to(
                        (&mut cells[..], &mut *clients),
                        &mut checker,
                        &mut now,
                        (deadline, Plant::None),
                        |_, _, _| false,
                    );
                    assert!(
                        now >= deadline && cells[0].cancellable(1, 0),
                        "the premise: the clock stands at the get's deadline, and the get stands undecided"
                    );
                    assert_eq!(cells[0].cancel(1, 0, now), super::APPLIED);
                }
                let _reporting = reported.map(|to| super::clients::reporting(wrote, to));
                let _named = named.map(|endpoint| super::clients::naming(Some(endpoint)));
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
                );
                let handed: Vec<_> = (super::clients::witnessed().into_iter())
                    .map(|(outcome, _)| outcome)
                    .collect();
                judged.push((
                    handed,
                    cells[0].pending(1),
                    checker.first.get(),
                    checker.reached.refused,
                ));
            },
        );
    }
    let expected: Vec<_> = (rows.into_iter())
        .map(|(_, (wrote, failure, refused))| (vec![wrote], 0, failure, refused))
        .collect();
    assert_eq!(
        judged, expected,
        "the eleven rows: the outcome the driver wrote, the gets left uncollected, the first failure and the refused gets"
    );
}

/// The wrong-owner control's key function for key 4: the slot after the
/// one the contract names.
fn next_owner_for_key_four(key: &[u8; 32], slots: u32) -> u32 {
    let slot = crate::net::driver::key_number(key, slots);
    if key[0] == super::KEY_BASE + 4 && slots > 0 {
        (slot + 1) % slots
    } else {
        slot
    }
}

/// The wrong-owner plant's mark is the plant's own: it stands where
/// another endpoint than the drivers' contract function names decided,
/// whatever the judge made of that decision. The wrong form is a mark
/// written inside the arms that refuse the decision. Among two owners the
/// contract names owner 0 for key 4, and the drivers' key function sends
/// the key's upload to owner 1, which publishes it. The checker here
/// holds a contract of three owners, under which key 4 is owner 1's, so
/// it takes that publication and counts it with no failure: the plant's
/// mark stands all the same, and a run that ended so reads that the plant
/// met no check. A mark written where the judge refuses would be lost
/// with the refusal, and the run's end would read that the plant took no
/// effect.
#[test]
fn the_wrong_owner_plants_mark_stands_where_a_checker_takes_the_planted_decision() {
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut judged = false;
    super::partitioned(
        (&setups[..2], &draws, false),
        (4096, crate::net::link::UNBOUNDED),
        next_owner_for_key_four,
        &mut |mut cells, mut clients| {
            let mut checker = checker(3, 5);
            let mut now = 0;
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| cells[1].active(0),
            );
            let put = cells[1].put(4, 0, content(4, 0, 1, 2000), false, now);
            assert_eq!(put, super::APPLIED);
            checker.invoked(4, 1, 2000);
            let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 1);
            let outcome = cells[1].apply(&collection, now, &mut checker, Plant::WrongOwner);
            assert_eq!(
                (outcome, checker.first.get(), checker.reached.published),
                (super::super::upload_code(UploadOutcome::Published), None, 1),
                "the premise: this checker takes owner 1's publication of key 4"
            );
            assert!(
                checker.acted,
                "the plant's mark stands apart from the judgment"
            );
            assert_eq!(
                super::unmet(crate::sim::turn::End::Done, checker.acted),
                Some(super::Failure::Unsuccessful(super::UNSEEN))
            );
            judged = true;
        },
    );
    assert!(judged);
}

/// The wrong-owner plant's mark reads one predicate where a complete read,
/// a publication and an acknowledgment are collected: the drivers' key
/// function names another endpoint for the key than the contract's
/// function does among the run's owners, and that planted endpoint
/// decided. Two versioned partitions hold one upload of key 0, a read of
/// it by the other client and its invalidate, each collected under the
/// armed plant while the clients hand out every terminal under one
/// endpoint. With drivers that send key 0 to owner 1, the mark stands in
/// all three under endpoint 1 and in none under endpoint 0, which the
/// contract names, under endpoint 256, which no owner has, or under no
/// endpoint. With drivers under the contract's own function the plant has
/// no effect on key 0 in this topology, and a terminal that names
/// endpoint 1 marks nothing. A mark that read any endpoint but the
/// contract's as the plant's effect would stand under 256, and one that
/// read the judged owner of a read would stand under no endpoint. In the
/// last row the function the partitions read names 256 for key 0 while
/// the collections are made, a number no owner has and so no slot, and
/// every terminal is handed out under 256: no planted owner decided, and
/// the mark stands nowhere. A mark that compared the terminal's number
/// with the function's alone would stand in all three.
#[test]
fn the_wrong_owner_plants_mark_stands_only_where_the_planted_endpoint_decided() {
    use crate::net::driver::{KeyFunction, Outcome as Ended, key_number};
    thread_local! {
        /// Whether the case stands at a collection, where the last row's
        /// key function names no slot.
        static COLLECTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    /// The contract's slot for every key, and for key 0, while the case
    /// stands at a collection, 256, which no run's owners reach. A driver
    /// calls its key function inside a submit alone, so the drivers of
    /// this function route by the contract.
    fn no_slot_at_a_collection(key: &[u8; 32], slots: u32) -> u32 {
        if COLLECTING.get() && key[0] == super::KEY_BASE {
            256
        } else {
            crate::net::driver::key_number(key, slots)
        }
    }
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let planted: KeyFunction = super::next_owner_for_key_zero;
    // The drivers' key function, the endpoint every terminal is handed
    // out under, and whether the plant's mark stands.
    let rows: [(KeyFunction, Option<u32>, bool); 6] = [
        (planted, Some(1), true),
        (planted, Some(0), false),
        (planted, Some(256), false),
        (planted, None, false),
        (key_number, Some(1), false),
        (no_slot_at_a_collection, Some(256), false),
    ];
    for (at, (function, named, acted)) in rows.into_iter().enumerate() {
        let mut marks = Vec::new();
        super::partitioned(
            (&setups[..2], &draws, true),
            (4096, crate::net::link::UNBOUNDED),
            function,
            &mut |mut cells, mut clients| {
                // The partition that holds key 0's operations is the one
                // the drivers send them to.
                let owner = function(&super::key_bytes(0), 2) as u8;
                let home = usize::from(owner);
                let mut checker = checker(2, 1);
                let mut now = 0;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[home].active(0) && cells[home].active(1),
                );
                let put = cells[home].put(0, 0, content(0, 0, owner, 2000), false, now);
                assert_eq!(put, super::APPLIED);
                checker.invoked(0, owner, 2000);
                let collection =
                    upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, owner);
                let _witness = super::clients::witnessing();
                let _named = super::clients::naming(named);
                let handed = |ended: Ended| {
                    let witnessed = super::clients::witnessed();
                    witnessed.iter().any(|(outcome, _)| *outcome == ended)
                };
                COLLECTING.set(true);
                cells[home].apply(&collection, now, &mut checker, Plant::WrongOwner);
                assert!(
                    handed(Ended::Published),
                    "the premise: a publication was collected"
                );
                marks.push(std::mem::take(&mut checker.acted));
                COLLECTING.set(false);
                let get = cells[home].get(1, 0, (0, 0), false, now);
                assert_eq!(get, super::APPLIED);
                COLLECTING.set(true);
                driven_to(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    (u64::MAX, Plant::WrongOwner),
                    |cells, _, _| cells[home].pending(1) == 0,
                );
                assert!(
                    handed(Ended::Complete),
                    "the premise: a complete read was collected"
                );
                marks.push(std::mem::take(&mut checker.acted));
                COLLECTING.set(false);
                let invalidate = cells[home].invalidate(0, now, &mut checker, Plant::None);
                assert_eq!(invalidate, super::APPLIED);
                COLLECTING.set(true);
                driven_to(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    (u64::MAX, Plant::WrongOwner),
                    |_, _, _| handed(Ended::Acknowledged),
                );
                assert!(
                    handed(Ended::Acknowledged),
                    "the premise: an acknowledgment was collected"
                );
                marks.push(std::mem::take(&mut checker.acted));
                COLLECTING.set(false);
            },
        );
        assert_eq!(
            marks, [acted; 3],
            "row {at}, under endpoint {named:?}: the mark at the publication, the read and the acknowledgment"
        );
    }
}

/// A probe counts as healthy only where each engine at the probed owner
/// holds no live request and no receive reservation, beside the handles'
/// retirement. The wrong form is a driver that releases a get's entry and
/// keeps the engine's request. On roots 1 and 2 the plant leaves, at the
/// first read a partition collects, a decided GET request in the reading
/// client's engine that no entry of the driver's table holds: the healed
/// probe of that owner ends the run under the resource rule, and the same
/// shape without the plant passes and counts. A judgment that asked the
/// handles alone, and client 0's uploads and source slots, would pass the
/// probe.
#[test]
fn an_engine_request_kept_behind_a_released_entry_fails_the_resource_rule() {
    static KEPT: Shape = Shape {
        name: "cluster-kept-slot",
        phases: 1,
        plant: Plant::KeptSlot,
        minima: super::NO_MINIMA,
        ..super::BROAD
    };
    static PLAIN: Shape = Shape {
        plant: Plant::None,
        ..KEPT
    };
    for root in [1, 2] {
        let ran = run_root(&KEPT, root);
        assert!(
            ran.acted,
            "root {root}: premise: a healed probe judged the owner whose engine keeps the request"
        );
        assert_eq!(
            (ended_as(&ran), ran.failure),
            (
                Some(Outcome::Unsuccessful),
                Some(super::Failure::Unsuccessful(super::KEPT_RESOURCES))
            ),
            "root {root}: the end that a bundle's judge gives the run, and its first failure"
        );
        let plain = run_root(&PLAIN, root);
        assert_eq!(
            (&plain.failure, plain.report.end),
            (&None, crate::sim::turn::End::Done),
            "root {root}: the sibling finished"
        );
        assert!(plain.judged().counts(), "root {root}: {:?}", plain.judged());
    }
}

/// A probe counts as healthy only where each engine at the probed owner
/// holds no receive reservation, whatever its request census reads. The
/// wrong form is a fragment's lease kept behind a request the engine
/// retired. On the first root whose run ends so, the plant took the first
/// fragment of a GET it began under the driver, cancelled the GET and
/// retired its request, and keeps the fragment's lease: the healed probe
/// of that owner ends the run under the resource rule, and when the run
/// ended that engine held no live request and one reservation, which the
/// lease's drop gave back. The same shape without the plant passes and
/// counts. A judgment that asked the engine's request census and not its
/// reservations would pass the probe.
#[test]
fn a_fragment_lease_kept_behind_a_retired_request_fails_the_resource_rule() {
    static LEASED: Shape = Shape {
        name: "cluster-kept-lease",
        phases: 1,
        plant: Plant::KeptLease,
        minima: super::NO_MINIMA,
        ..super::BROAD
    };
    static PLAIN: Shape = Shape {
        plant: Plant::None,
        ..LEASED
    };
    let (root, ran) = first_root(40, "holds the lease of a retired request", |root| {
        let ran = run_root(&LEASED, root);
        ran.kept.is_some().then_some(ran)
    });
    assert!(
        ran.acted,
        "root {root}: premise: a healed probe judged the owner whose engine holds the lease"
    );
    assert_eq!(
        ran.kept,
        Some(super::Released {
            live: 0,
            reserved: 1,
            returned: 0
        }),
        "root {root}: no live request, one reservation, and its room back behind the drop"
    );
    assert_eq!(
        (ended_as(&ran), ran.failure),
        (
            Some(Outcome::Unsuccessful),
            Some(super::Failure::Unsuccessful(super::KEPT_RESOURCES))
        ),
        "root {root}: the end that a bundle's judge gives the run, and its first failure"
    );
    let plain = run_root(&PLAIN, root);
    assert_eq!(
        (&plain.failure, plain.report.end),
        (&None, crate::sim::turn::End::Done),
        "root {root}: the sibling finished"
    );
    assert!(plain.judged().counts(), "root {root}: {:?}", plain.judged());
}

/// The kept-lease plant marks itself acted only where it holds its lease,
/// and a get of the plant that ends with no fragment is no leak of
/// another kind. The wrong forms are a mark made where the plant asked
/// for its get, and a fixture that leaves its own ended get unretired,
/// which the probe's judgment then finds as kept work where no lease is
/// held. Owner 0 publishes key 0's object and client 1 reads it complete.
/// The plant asks at the collection of that read, and owner 0's links
/// lose every datagram from then on, so the plant's get is never handed a
/// fragment. While that get stands unfinished the judgment of owner 0's
/// probe waits, over the wait of an unretired request and past it: it
/// names no kept work, and the plant's mark does not stand. The get ends
/// at its deadline with no fragment and the plant retires its request,
/// and the judgment then finds nothing that the owner kept: the probe
/// passes on to owner 1 with no failure, no lease held and no mark. A
/// mark made at the asking would name this run the lease's, and a plant
/// that never retired its ended get would end the run under the resource
/// rule for a request of the fixture's own.
#[test]
fn the_kept_lease_plants_mark_stands_only_where_its_lease_is_held() {
    static LEASED: Shape = Shape {
        name: "cluster-kept-lease",
        phases: 1,
        plant: Plant::KeptLease,
        minima: super::NO_MINIMA,
        ..super::BROAD
    };
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut judged = None;
    super::partitioned(
        (&setups[..2], &draws, false),
        (4096, crate::net::link::UNBOUNDED),
        crate::net::driver::key_number,
        &mut |mut cells, mut clients| {
            let mut checker = checker(2, 2);
            let mut now = 0;
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| cells[0].active(0) && cells[0].active(1),
            );
            let put = cells[0].put(0, 0, content(0, 0, 0, 2000), false, now);
            assert_eq!(put, super::APPLIED);
            checker.invoked(0, 0, 2000);
            let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
            cells[0].apply(&collection, now, &mut checker, Plant::None);
            checker.planted = true;
            let get = cells[0].get(1, 0, (0, 0), false, now);
            assert_eq!(get, super::APPLIED);
            driven_to(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                (u64::MAX, Plant::KeptLease),
                |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
            );
            assert_eq!(
                (checker.leaked, checker.first.get(), checker.reached.hits),
                (Some(0), None, 1),
                "the premise: the plant asked for its get at the collection of a complete read of owner 0"
            );
            cells[0].set_faults(
                super::link_faults(100, 0, 0, 0),
                super::SOUND,
                crate::net::link::TxRelease::AtDelivery,
            );
            let until = now + super::RETIRE_WAIT_US;
            driven_to(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                (until, Plant::None),
                |_, _, _| false,
            );
            let topology = Topology {
                owners: 2,
                keys: 2,
                hot: 0,
            };
            let reading = super::Phase::Probing {
                owner: 0,
                attempt: 0,
                probe: super::Probe::Reading(Some(0)),
            };
            let mut world = world(&LEASED, topology, cells, checker, reading);
            world.clients = clients;
            world.checker.last = Some((0, 0, 0));
            world.settle(now);
            world.settle(now + super::RETIRE_WAIT_US);
            let waiting = (
                world.phase,
                world.checker.first.get(),
                world.clients.asking(0),
                world.checker.acted,
            );
            // The plant's get ends at its deadline, and the plant retires
            // its request in a turn of its driver.
            let ends = now + 2 * super::WAIT_US;
            while world.clients.asking(0) && now < ends {
                let (from, step) = (now, now + super::LINK_TURN_US);
                driven_to(
                    (&mut world.cells[..], &mut *world.clients),
                    &mut world.checker,
                    &mut now,
                    (step, Plant::None),
                    |_, _, _| false,
                );
                if now == from {
                    break;
                }
            }
            world.settle(now);
            judged = Some((
                waiting,
                (
                    world.phase,
                    world.checker.first.get(),
                    world.clients.asking(0) || world.clients.holds_lease(0),
                    world.checker.acted,
                ),
            ));
        },
    );
    let (waiting, passed) = judged.expect("the partitions ran");
    let reading = super::Phase::Probing {
        owner: 0,
        attempt: 0,
        probe: super::Probe::Reading(Some(0)),
    };
    assert_eq!(
        waiting,
        (reading, None, true, false),
        "the judgment waits while the plant's own get stands unfinished, with no failure and no mark"
    );
    assert_eq!(
        passed,
        (PASSED_ON, None, false, false),
        "behind the plant's retired get the probe passes: no failure, no get asked, no lease and no mark"
    );
}

/// While the kept-lease plant's own get stands unfinished at owner 0, the
/// judgment of owner 0's probe leaves that one request of the fixture out
/// of its count and judges everything else that the owner keeps, on the
/// clock that stands for it. The wrong form is a judgment that waits for
/// the plant ahead of every reading, and so reads nothing of the owner
/// while the plant asks. The history is that of
/// [`the_kept_lease_plants_mark_stands_only_where_its_lease_is_held`]:
/// owner 0 publishes key 0's object, client 1 reads it complete, the plant
/// asks at that read's collection, and owner 0's links lose every datagram
/// from then on, so the plant's get stands with no fragment. Beside it,
/// owner 0 keeps one of two things:
///
/// 1. an upload that client 0's engine of owner 0 holds with every request
///    of a driver's table retired, which the leak plant leaves at the
///    collection of key 0's upload: no turn of a driver frees it, and the
///    first settlement ends the run under the resource rule;
/// 2. the entry of an invalidate that ended unsent, ahead of client 0's
///    session, and that its driver never frees: the judgment waits
///    [`super::RETIRE_WAIT_US`] of the run's clock for a driver's turn to
///    retire it, and then ends the run under the resource rule.
///
/// A judgment that returned while the plant asked would leave the world at
/// the probe's read with no failure in both rows for as long as the
/// plant's get stands.
#[test]
fn work_kept_beside_the_kept_lease_plants_own_get_fails_the_resource_rule() {
    static LEASED: Shape = Shape {
        name: "cluster-kept-lease",
        phases: 1,
        plant: Plant::KeptLease,
        minima: super::NO_MINIMA,
        ..super::BROAD
    };
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut judged = Vec::new();
    for entry in [false, true] {
        let _keeping = entry.then(super::clients::keeping);
        super::partitioned(
            (&setups[..2], &draws, entry),
            (4096, crate::net::link::UNBOUNDED),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 2);
                let mut now = 0;
                if entry {
                    // Key 0 took the versions below 3, so its invalidate
                    // names an interval. Client 0 holds no session yet,
                    // and the invalidate ends unsent.
                    checker.keys[0].next = Some(3);
                    let invalidate = cells[0].invalidate(0, now, &mut checker, Plant::None);
                    assert_eq!(invalidate, super::APPLIED);
                }
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0) && cells[0].active(1) && cells[0].idle(),
                );
                let version = checker.next_version(0).unwrap();
                let put = cells[0].put(0, version, content(0, version, 0, 2000), false, now);
                assert_eq!(put, super::APPLIED);
                checker.invoked(0, 0, 2000);
                let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                if !entry {
                    cells[0].leak();
                }
                cells[0].apply(&collection, now, &mut checker, Plant::None);
                assert_eq!(
                    (checker.leaked, checker.first.get()),
                    ((!entry).then_some(0), None),
                    "entry {entry}: the premise: the leak plant left its upload at client 0's engine of owner 0, where it was armed"
                );
                // The kept-lease plant asks once, while no plant has left
                // a request.
                checker.leaked = None;
                checker.planted = true;
                let get = cells[0].get(1, 0, (0, 0), false, now);
                assert_eq!(get, super::APPLIED);
                driven_to(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    (u64::MAX, Plant::KeptLease),
                    |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
                );
                assert_eq!(
                    (checker.leaked, checker.first.get(), checker.reached.hits),
                    (Some(0), None, 1),
                    "entry {entry}: the premise: the plant asked for its get at the collection of a complete read of owner 0"
                );
                cells[0].set_faults(
                    super::link_faults(100, 0, 0, 0),
                    super::SOUND,
                    crate::net::link::TxRelease::AtDelivery,
                );
                let until = now + super::RETIRE_WAIT_US;
                driven_to(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    (until, Plant::None),
                    |_, _, _| false,
                );
                let topology = Topology {
                    owners: 2,
                    keys: 2,
                    hot: 0,
                };
                let reading = super::Phase::Probing {
                    owner: 0,
                    attempt: 0,
                    probe: super::Probe::Reading(Some(version)),
                };
                let mut world = world(&LEASED, topology, cells, checker, reading);
                world.clients = clients;
                world.checker.last = Some((0, 0, version));
                let mut settled = Vec::new();
                for at in [now, now + super::RETIRE_WAIT_US] {
                    world.settle(at);
                    settled.push((
                        world.phase == reading,
                        world.checker.first.get(),
                        world.clients.asking(0),
                    ));
                }
                judged.push(settled);
            },
        );
    }
    let waits = (true, None, true);
    let kept = (false, kept_resources(), true);
    assert_eq!(
        judged,
        [vec![kept.clone(), kept.clone()], vec![waits, kept]],
        "for the kept upload and for the kept entry, at the first settlement and one wait of an unretired request behind it: whether the world stands at the probe's read, the first failure, and whether the plant's get stands"
    );
}

/// A world of two stand-in owners that keep nothing of finished work, at
/// the read of owner 0's probe with no fresh version to read: owner 0
/// refused the probe's upload under storage pressure.
fn refused_probe_world() -> super::Cluster<'static> {
    let topology = Topology {
        owners: 2,
        keys: 2,
        hot: 0,
    };
    let reading = super::Phase::Probing {
        owner: 0,
        attempt: 0,
        probe: super::Probe::Reading(None),
    };
    let clear = || -> Box<dyn super::Cell> {
        Box::new(Held {
            retired: true,
            reclaimed: true,
            returning: false,
            late: false,
        })
    };
    let cells = vec![clear(), clear()];
    world(
        shape("cluster-broad").unwrap(),
        topology,
        cells,
        checker(2, 2),
        reading,
    )
}

/// The probe of owner 0 passed on to owner 1.
const PASSED_ON: super::Phase = super::Phase::Probing {
    owner: 1,
    attempt: 0,
    probe: super::Probe::Start,
};

/// The probe of owner 0 started over, on its second attempt.
const STARTED_OVER: super::Phase = super::Phase::Probing {
    owner: 0,
    attempt: 1,
    probe: super::Probe::Start,
};

/// A probe whose upload its owner refused under storage pressure reads
/// with no fresh version, and the read's answer counts for the probed
/// owner only where that owner gave it. The wrong form is a judgment that
/// takes any miss of the probe's read as the probed owner's answer. The
/// probed owner's own miss passes the probe on to the next owner, and so
/// does a complete read of its own object; a read that ended under
/// pressure or failed starts the probe over. A miss that owner 1 gave for
/// key 0, which the contract gives owner 0, is the routing rule's
/// violation, and the probe stays at owner 0. A judgment that read the
/// outcome alone would pass the probe on to owner 1 with no failure,
/// though no read established owner 0's state.
#[test]
fn a_probes_miss_counts_for_the_probed_owner_only_where_that_owner_gave_it() {
    let probe = |owner: u8| Judged {
        client: 1,
        owner: Some(owner),
        key: 0,
        floor: 0,
        probe: true,
        endpoint: Some(u32::from(owner)),
    };
    let settled = |mut world: super::Cluster<'static>| {
        world.settle(0);
        (world.phase, world.checker.first.get())
    };
    let mut world = refused_probe_world();
    world.checker.decided(probe(0), Fetched::Missing, &[]);
    assert_eq!(settled(world), (PASSED_ON, None), "owner 0's own miss");
    let mut world = refused_probe_world();
    let version = published(&mut world.checker, 0, 2000);
    let object = content(0, version, 0, 2000);
    world.checker.decided(probe(0), Fetched::Complete, &object);
    assert_eq!(
        settled(world),
        (PASSED_ON, None),
        "a complete read of owner 0's own object"
    );
    for ended in [
        Fetched::Pressure(Status::StoragePressure),
        Fetched::Failed(Status::DeviceError),
    ] {
        let mut world = refused_probe_world();
        world.checker.decided(probe(0), ended, &[]);
        assert_eq!(settled(world), (STARTED_OVER, None), "{ended:?}");
    }
    let mut world = refused_probe_world();
    world.checker.decided(probe(1), Fetched::Missing, &[]);
    assert_eq!(
        settled(world),
        (STARTED_OVER, off_its_route()),
        "a miss that owner 1 gave for key 0"
    );
}

/// With no fresh version to read, a complete read credits the probe only
/// where it passed its judgment. The wrong form is a probe that takes the
/// outcome `Complete` for an answer whatever the judge made of the bytes.
/// The probe's read of key 0 ends complete with the object of a version
/// that owner 0 reported as not published: the judge refuses it, and the
/// probe starts over at owner 0. A probe that read the outcome alone
/// would pass on to owner 1 behind the refused read.
#[test]
fn a_complete_read_that_the_judge_refused_answers_no_probe() {
    let mut world = refused_probe_world();
    let version = world.checker.next_version(0).unwrap();
    world.checker.invoked(0, 0, 2000);
    world.checker.unpublished(0, version, None);
    let read = Judged {
        client: 1,
        owner: Some(0),
        key: 0,
        floor: 0,
        probe: true,
        endpoint: Some(0),
    };
    let object = content(0, version, 0, 2000);
    world.checker.decided(read, Fetched::Complete, &object);
    world.settle(0);
    let refused = super::Failure::Violation(
        Obligation::History,
        rule!("a GET returned a version its owner reported as not published"),
    );
    assert_eq!(
        (world.phase, world.checker.first.get()),
        (STARTED_OVER, Some(refused))
    );
}

/// A probe's miss whose terminal names no endpoint is no owner's answer.
/// The wrong form is a judgment that credits the partition that tracks
/// the read where no endpoint decided it. Owner 0 holds no object of key
/// 0 and answers the probe's read of it with a miss, and the clients hand
/// the partition that terminal, as they collect it from the driver, under
/// no endpoint. The partition judges it under its own owner, owner 0,
/// which the contract names for the key, and the checker keeps no miss
/// of an owner: with what the collection left, the probe starts over at
/// owner 0 and nothing fails. A partition that put its own owner in the
/// place of the missing endpoint, and a judgment that took the tracking
/// partition for the deciding owner, would each pass the probe on to
/// owner 1.
#[test]
fn a_probes_miss_that_no_endpoint_decided_credits_nothing() {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut collected = None;
    super::partitioned(
        (&setups[..2], &draws, false),
        (4096, crate::net::link::UNBOUNDED),
        crate::net::driver::key_number,
        &mut |mut cells, mut clients| {
            let mut checker = checker(2, 1);
            let mut now = 0;
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| cells[0].active(1),
            );
            let _witness = super::clients::witnessing();
            let get = cells[0].get(1, 0, (0, 0), true, now);
            assert_eq!(get, super::APPLIED);
            let _named = super::clients::naming(None);
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
            );
            assert_eq!(
                super::clients::witnessed(),
                vec![(Ended::Missing, Some(0))],
                "the premise: owner 0's reply decided the probe's read with a miss"
            );
            collected = Some((checker.first.get(), checker.last, checker.missed));
        },
    );
    let (failure, last, missed) = collected.expect("the partitions ran");
    let mut world = refused_probe_world();
    (world.checker.last, world.checker.missed) = (last, missed);
    world.settle(0);
    assert_eq!(
        (failure, world.phase, world.checker.first.get()),
        (None, STARTED_OVER, None)
    );
}

/// The probe's read is held to the contract's owner by the endpoint its
/// terminal names, which the partition takes from the driver. The wrong
/// form is a partition that reports a miss under its own owner whatever
/// endpoint decided it. On the stands of
/// `a_read_another_owner_served_fails_the_routing_rule_by_its_deciding_endpoint`
/// the drivers route key 0 to the next owner, and a probe's read of key 0
/// is issued at partition 0: owner 1, which holds no object of the key,
/// answers with a miss, the clients hand partition 0 that terminal,
/// `Missing` under endpoint 1, and the routing rule fails where it is
/// collected. A partition that judged the miss under its own owner, and a
/// checker that read no owner of a miss, would each take it as owner 0's
/// answer. The miss is collected under the armed wrong-owner plant, whose
/// key function these drivers hold, and the plant's mark stands at it,
/// with no publication collected before: the routing rule forbids a
/// probe's miss that the planted owner gave, as it forbids that owner's
/// complete read. A mark made at complete reads alone would leave this
/// run's plant with no effect.
#[test]
fn a_probe_read_that_the_next_owner_answered_with_a_miss_fails_the_routing_rule() {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut judged = false;
    super::partitioned(
        (&setups[..2], &draws, false),
        (4096, crate::net::link::UNBOUNDED),
        super::next_owner_for_key_zero,
        &mut |mut cells, mut clients| {
            let mut checker = checker(2, 1);
            let mut now = 0;
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| cells[1].active(1),
            );
            let _witness = super::clients::witnessing();
            let get = cells[0].get(1, 0, (0, 0), true, now);
            assert_eq!(get, super::APPLIED);
            driven_to(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                (u64::MAX, Plant::WrongOwner),
                |cells, checker, _| checker.first.get().is_some() || cells[0].pending(1) == 0,
            );
            assert_eq!(
                super::clients::witnessed(),
                vec![(Ended::Missing, Some(1))],
                "the premise: owner 1 answered the probe's read with a miss"
            );
            assert_eq!(
                (checker.first.get(), checker.reached.misses),
                (off_its_route(), 0),
                "the miss owner 1 gave is judged by its deciding endpoint"
            );
            assert!(
                checker.acted,
                "the wrong-owner plant's mark stands at the miss that the planted owner gave"
            );
            judged = true;
        },
    );
    assert!(judged);
}

/// The judgment of owner 0's probe behind one invalidate of key 0 whose
/// terminal partition 0 collected, over two versioned partitions under the
/// contract's key function: the world's phase and first failure at three
/// settlements of the probe's read, at the time the terminal was
/// collected, one tick short of [`super::RETIRE_WAIT_US`] behind it and at
/// that wait's end, while the clients name a turn at every instant. The
/// invalidate is the one
/// operation the partitions were given, so no GET and no upload stands
/// unretired. With `sent`, client 0 holds its session with owner 0, which
/// acknowledges; without, the invalidate is submitted ahead of that
/// session and ends unsent, `OwnerUnavailable`. With `kept`, the driver
/// keeps the invalidate's entry of its table
/// ([`keeping`](super::clients::keeping)).
fn probed_behind_a_collected_invalidate(
    sent: bool,
    kept: bool,
) -> Vec<(super::Phase, Option<super::Failure>)> {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut judged = None;
    super::partitioned(
        (&setups[..2], &draws, true),
        (4096, crate::net::link::UNBOUNDED),
        crate::net::driver::key_number,
        &mut |mut cells, mut clients| {
            let mut checker = checker(2, 2);
            // Key 0 took the versions below 3, so its invalidate names an
            // interval.
            checker.keys[0].next = Some(3);
            let mut now = 0;
            let _keeping = kept.then(super::clients::keeping);
            let _witness = super::clients::witnessing();
            if sent {
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0),
                );
            }
            let invalidate = cells[0].invalidate(0, now, &mut checker, Plant::None);
            assert_eq!(invalidate, super::APPLIED);
            driven_together(
                (&mut cells[..], &mut *clients),
                &mut checker,
                &mut now,
                |cells, _, _| !super::clients::witnessed().is_empty() && !cells[0].returning(),
            );
            let ended = if sent {
                Ended::Acknowledged
            } else {
                Ended::OwnerUnavailable
            };
            let handed: Vec<_> = (super::clients::witnessed().into_iter())
                .map(|(outcome, _)| outcome)
                .collect();
            assert_eq!(
                (handed, cells[0].idle(), checker.first.get()),
                (vec![ended], true, None),
                "the premise: partition 0 collected the invalidate's terminal and stands idle"
            );
            let topology = Topology {
                owners: 2,
                keys: 2,
                hot: 0,
            };
            let reading = super::Phase::Probing {
                owner: 0,
                attempt: 0,
                probe: super::Probe::Reading(Some(0)),
            };
            let broad = shape("cluster-broad").unwrap();
            let mut world = world(broad, topology, cells, checker, reading);
            // The clients name a turn at every instant, as a driver does
            // while an ended request waits to retire, so a kept entry gets
            // the wait of an unretired request. The partitions ask the
            // drivers themselves whether an entry left its table.
            drop(clients);
            world.clients = Box::new(Turning);
            // The probe's read is recorded as read, as `held_world` records
            // it: the resources alone are judged.
            world.checker.last = Some((0, 0, 0));
            let mut settled = Vec::new();
            for at in [
                now,
                now + super::RETIRE_WAIT_US - 1,
                now + super::RETIRE_WAIT_US,
            ] {
                world.settle(at);
                settled.push((world.phase, world.checker.first.get()));
            }
            judged = Some(settled);
        },
    );
    judged.expect("the partitions ran")
}

/// The probe of owner 0 at its read of version 0, where
/// [`probed_behind_a_collected_invalidate`] starts its judgment.
const AT_ITS_READ: super::Phase = super::Phase::Probing {
    owner: 0,
    attempt: 0,
    probe: super::Probe::Reading(Some(0)),
};

/// The resource rule's failure, as a run's first failure.
fn kept_resources() -> Option<super::Failure> {
    Some(super::Failure::Unsuccessful(super::KEPT_RESOURCES))
}

/// A collected invalidate is judged where a collected GET is: its handle
/// is held for its owner's judgment, which asks the driver whether the
/// entry left its table. The wrong form is a driver that returns an
/// acknowledged invalidate's terminal and keeps its entry. The invalidate
/// uses no slot of an engine and no receive reservation, so the entry is
/// all that is kept: with it kept, the probed owner's judgment ends the
/// run under the resource rule once the wait of an unretired request has
/// passed, and without the plant the same history passes the probe on. A
/// partition that dropped the handle where it took the terminal would
/// pass the probe on with the entry kept. The clients name a turn at
/// every instant, and the judgment is read three times: it waits where
/// the terminal was collected and one tick short of the wait's end, with
/// no failure, and fails at the end. A judgment that failed a kept
/// invalidate at once, where a kept get has its wait, would fail at the
/// first reading.
#[test]
fn an_acknowledged_invalidate_whose_entry_the_driver_keeps_fails_the_resource_rule() {
    assert_eq!(
        probed_behind_a_collected_invalidate(true, false),
        vec![(PASSED_ON, None); 3],
        "the invalidate's entry left the table"
    );
    assert_eq!(
        probed_behind_a_collected_invalidate(true, true),
        vec![
            (AT_ITS_READ, None),
            (AT_ITS_READ, None),
            (super::Phase::Done, kept_resources())
        ],
        "the invalidate's entry is kept: the judgment waits, and fails at the wait's end"
    );
}

/// A collected invalidate is held for its owner's judgment whatever its
/// outcome. The wrong form is a partition that keeps the handle of an
/// acknowledged invalidate alone. The invalidate is submitted ahead of
/// client 0's session with its owner, so it ends unsent,
/// `OwnerUnavailable`, and the driver keeps its entry: the probed owner's
/// judgment ends the run under the resource rule, and without the plant
/// the same history passes the probe on. A partition that kept the handle
/// behind its branch on the outcome would pass the probe on with the
/// entry kept. The judgment is read three times, as for the acknowledged
/// invalidate: it waits twice with no failure and fails at the wait's
/// end.
#[test]
fn an_unsent_invalidate_whose_entry_the_driver_keeps_fails_the_resource_rule() {
    assert_eq!(
        probed_behind_a_collected_invalidate(false, false),
        vec![(PASSED_ON, None); 3],
        "the invalidate's entry left the table"
    );
    assert_eq!(
        probed_behind_a_collected_invalidate(false, true),
        vec![
            (AT_ITS_READ, None),
            (AT_ITS_READ, None),
            (super::Phase::Done, kept_resources())
        ],
        "the invalidate's entry is kept: the judgment waits, and fails at the wait's end"
    );
}

/// A probe's upload that ended refused under storage pressure is the
/// probed owner's answer only where the endpoint whose reply decided it
/// is that owner. The wrong form is a probe that reads the upload's
/// outcome and not who gave it. Owner 0's storage stops its fills behind
/// writes its device failed, and owner 0 then refuses the probe's upload
/// of key 0 under storage pressure. Handed to the partition as the driver
/// wrote it, under endpoint 0, the refusal passes the probe on to its
/// read with no fresh version. Handed under endpoint 1, or under no
/// endpoint, it credits nothing: the probe starts over and nothing fails.
/// A probe that read the outcome alone would take another owner's
/// refusal for the probed owner's and go on to its read.
#[test]
fn a_probe_upload_that_another_endpoint_refused_starts_the_probe_over() {
    const FAILING: super::DeviceFaults = super::DeviceFaults {
        write_error: 100,
        ..super::SOUND
    };
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let refused = super::super::upload_code(UploadOutcome::Failed(Status::StoragePressure));
    let to_its_read = super::Phase::Probing {
        owner: 0,
        attempt: 0,
        probe: super::Probe::Decided(None),
    };
    for (named, passed) in [
        (None, to_its_read),
        (Some(Some(1)), STARTED_OVER),
        (Some(None), STARTED_OVER),
    ] {
        let mut judged = false;
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, crate::net::link::UNBOUNDED),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 2);
                let mut now = 0;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0),
                );
                let links = crate::net::link::Faults::default();
                let release = crate::net::link::TxRelease::AtDelivery;
                cells[0].set_faults(links, FAILING, release);
                let mut failed = 0;
                while !cells[0].fills_stopped() {
                    assert!(
                        failed < 256 && checker.first.get().is_none(),
                        "the premise: owner 0's storage stops its fills behind failed writes"
                    );
                    let version = checker.next_version(0).unwrap();
                    let object = content(0, version, 0, 2000);
                    assert_eq!(cells[0].put(0, version, object, false, now), super::APPLIED);
                    checker.invoked(0, 0, 2000);
                    let collection =
                        upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                    cells[0].apply(&collection, now, &mut checker, Plant::None);
                    failed += 1;
                }
                cells[0].set_faults(links, super::SOUND, release);
                let version = checker.next_version(0).unwrap();
                let object = content(0, version, 0, 2000);
                assert_eq!(cells[0].put(0, version, object, true, now), super::APPLIED);
                checker.invoked(0, 0, 2000);
                let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                // The record of the turn that collects the probe's upload
                // holds that collection alone, with the status the owner
                // gave: the outcome's code is one for every failure.
                let _earlier = cells[0].take_collected();
                let planted = named.map(super::clients::naming);
                let outcome = cells[0].apply(&collection, now, &mut checker, Plant::None);
                drop(planted);
                let status = match cells[0].take_collected() {
                    super::Collected::Put(0, _, UploadOutcome::Failed(status)) => Some(status),
                    _ => None,
                };
                assert_eq!(
                    (outcome, status, checker.first.get()),
                    (refused, Some(Status::StoragePressure), None),
                    "the premise: owner 0 refused the probe's upload under storage pressure"
                );
                let topology = Topology {
                    owners: 2,
                    keys: 2,
                    hot: 0,
                };
                let uploading = super::Phase::Probing {
                    owner: 0,
                    attempt: 0,
                    probe: super::Probe::Uploading(version),
                };
                let broad = shape("cluster-broad").unwrap();
                let mut world = world(broad, topology, cells, checker, uploading);
                world.clients = clients;
                world.settle(now);
                assert_eq!(
                    (world.phase, world.checker.first.get()),
                    (passed, None),
                    "the refusal handed out under {named:?}"
                );
                judged = true;
            },
        );
        assert!(judged, "{named:?}");
    }
}

/// A complete read counts only under a terminal that names the contract's
/// owner as it stands: an endpoint is present, and its whole number is the
/// owner's. The wrong form is a terminal of a complete read of key 0,
/// which owner 0 holds and serves, that names no endpoint, and one that
/// names endpoint 256, whose low eight bits read 0. Owner 0 publishes key
/// 0's upload and serves client 1's read of it complete, and the clients
/// hand the partition that terminal under the planted endpoint: under
/// none and under 256 the read fails the routing rule, counts as no hit
/// and leaves no exact read; under endpoint 0 it counts. A judge that put
/// the endpoint whose engine handed the bytes, or the tracking partition,
/// in the place of a missing endpoint, or narrowed the endpoint to eight
/// bits, would count all three.
#[test]
fn a_complete_read_counts_under_no_missing_endpoint_and_under_no_number_above_the_owners() {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    for (named, counts) in [(None, false), (Some(256), false), (Some(0), true)] {
        let mut judged = false;
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, crate::net::link::UNBOUNDED),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 1);
                let mut now = 0;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0) && cells[0].active(1),
                );
                let put = cells[0].put(0, 0, content(0, 0, 0, 2000), false, now);
                assert_eq!(put, super::APPLIED);
                checker.invoked(0, 0, 2000);
                let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                cells[0].apply(&collection, now, &mut checker, Plant::None);
                assert!(
                    checker.keys[0].uploads[&0].published && checker.first.get().is_none(),
                    "the premise: owner 0 published key 0's upload"
                );
                let get = cells[0].get(1, 0, (checker.floor(0), 0), false, now);
                assert_eq!(get, super::APPLIED);
                let reads = |event: &super::Candidate| {
                    event.0[0] == crate::sim::choice::Domain::Workload as u8
                        && event.0[1] == super::READ
                        && event.0[2] == 0
                };
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |_, _, runnable| runnable.iter().any(reads),
                );
                let mut runnable = Vec::new();
                cells[0].runnable(now, &mut runnable);
                let read = (runnable.into_iter().find(reads)).expect("the read has its terminal");
                let _witness = super::clients::witnessing();
                let planted = super::clients::naming(named);
                cells[0].apply(&read, now, &mut checker, Plant::None);
                drop(planted);
                assert_eq!(
                    super::clients::witnessed(),
                    vec![(Ended::Complete, Some(0))],
                    "the premise: owner 0 served the read complete"
                );
                assert_eq!(
                    (checker.first.get(), checker.reached.hits, checker.last),
                    if counts {
                        (None, 1, Some((0, 0, 0)))
                    } else {
                        (off_its_route(), 0, None)
                    },
                    "a complete read under endpoint {named:?}"
                );
                judged = true;
            },
        );
        assert!(judged, "endpoint {named:?}");
    }
}

/// The world issues a read under the floor its key has where the read is
/// issued, whoever issues it and whatever became of its session, and the
/// judge holds the read to that floor: neither keeps a clock of a client
/// from that client's last read. The wrong forms are a judge that holds
/// the first read of a client that came back to the floor of that
/// client's last read ahead of its fall, and a world that issues that
/// read under such a floor. Client 0 publishes version 0 of key 0 and the
/// reader, client 1, reads it exactly. The reader's link to owner 0, and
/// no other link, then loses every datagram: a GET of the reader ends in
/// silence, and its session with owner 0 no longer stands, while client
/// 0's does. With the reader's link still down client 0 publishes version
/// 1 and the publication is collected, which raises the key's floor to 1.
/// The link is sound again, and once the reader holds its next session
/// its first GET is issued by the world's own issue of a generated GET,
/// which reads the floor itself, and owner 0 serves it complete. With the
/// catalog's stale-read plant the judge is handed, in the place of that
/// read's bytes, the object of version 0, which the reader held when it
/// went down: the read fails the rule on a version older than one
/// collected before it. The same history with the read as owner 0 served
/// it passes with a second hit. A judge that kept the reader's floor of 0
/// across the fall, and a world that issued the read under it, would
/// each take version 0.
#[test]
fn the_first_read_of_a_client_that_came_back_is_held_to_the_floor_at_its_issue() {
    /// Client 0 publishes `version` of key 0 at owner 0, and the
    /// publication is collected, which raises the key's floor to it.
    fn told(
        cells: &mut [Box<dyn super::Cell + '_>],
        clients: &mut (dyn super::Logical + '_),
        checker: &mut Checker,
        now: &mut u64,
        version: u32,
    ) {
        let object = content(0, version, 0, 2000);
        assert_eq!(
            cells[0].put(0, version, object, false, *now),
            super::APPLIED
        );
        checker.invoked(0, 0, 2000);
        let collection = upload_ended(cells, clients, checker, now, 0);
        cells[0].apply(&collection, *now, checker, Plant::None);
        assert_eq!(
            (checker.floor(0), checker.first.get()),
            (version, None),
            "version {version} is published and its publication collected"
        );
    }
    const READER: usize = 1;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    for late in [true, false] {
        let mut judged = false;
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, crate::net::link::UNBOUNDED),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 1);
                let mut now = 0;
                let reads = |event: &super::Candidate| {
                    event.0[0] == crate::sim::choice::Domain::Workload as u8
                        && event.0[1] == super::READ
                        && event.0[2] == 0
                };
                let sound = crate::net::link::Faults::default();
                let release = crate::net::link::TxRelease::AtDelivery;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0) && cells[0].active(READER),
                );
                told(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                // The reader's last read ahead of its fall: version 0,
                // exactly.
                let get = cells[0].get(READER, 0, (checker.floor(0), 0), false, now);
                assert_eq!(get, super::APPLIED);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].pending(READER) == 0,
                );
                assert_eq!(
                    (checker.last, checker.reached.hits, checker.first.get()),
                    (Some((0, 0, 0)), 1, None),
                    "the reader read version 0 exactly"
                );
                // The reader's link to owner 0 loses every datagram: its
                // next GET ends in silence, and its session falls.
                let silent = super::silenced_toward(0, READER);
                cells[0].set_faults(sound, super::SOUND, release);
                let get = cells[0].get(READER, 0, (checker.floor(0), 0), false, now);
                assert_eq!(get, super::APPLIED);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].pending(READER) == 0 && !cells[0].active(READER),
                );
                assert_eq!(
                    (
                        cells[0].active(READER),
                        cells[0].active(0),
                        checker.reached.refused,
                        checker.first.get()
                    ),
                    (false, true, 1, None),
                    "the premise: the silent GET counts as refused, the reader is down and client 0's session stands"
                );
                // Version 1 is told while the reader's link is down.
                told(&mut cells, &mut *clients, &mut checker, &mut now, 1);
                assert!(
                    !cells[0].active(READER),
                    "the premise: version 1 is told while the reader is down"
                );
                drop(silent);
                cells[0].set_faults(sound, super::SOUND, release);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(READER),
                );
                assert!(cells[0].active(READER), "the reader's session came back");
                // The reader's first read since it came back, issued as
                // the world issues a generated GET: the world reads the
                // key's floor, and the case hands it none.
                let topology = Topology {
                    owners: 2,
                    keys: 1,
                    hot: 0,
                };
                let broad = shape("cluster-broad").unwrap();
                let mut world = world(broad, topology, cells, checker, super::Phase::Done);
                world.clients = clients;
                let get = world.workload(super::GET, 0, (READER, 0, 0), now);
                assert_eq!(
                    (get, world.checker.floor(0)),
                    (super::APPLIED, 1),
                    "the world issued the reader's GET, at a floor of 1"
                );
                driven_together(
                    (&mut world.cells[..], &mut *world.clients),
                    &mut world.checker,
                    &mut now,
                    |_, _, runnable| runnable.iter().any(reads),
                );
                let mut runnable = Vec::new();
                world.cells[0].runnable(now, &mut runnable);
                let read = (runnable.into_iter().find(reads)).expect("the read has its terminal");
                assert_eq!(
                    world.checker.first.get(),
                    None,
                    "no failure ahead of the read"
                );
                let plant = if late { Plant::StaleRead } else { Plant::None };
                world.cells[0].apply(&read, now, &mut world.checker, plant);
                let checker = &world.checker;
                let stale = super::Failure::Violation(
                    Obligation::History,
                    cataloged(
                        "a GET returned a version older than one collected or removed before it",
                    ),
                );
                assert_eq!(
                    (
                        checker.acted,
                        checker.first.get(),
                        checker.reached.hits,
                        checker.last
                    ),
                    if late {
                        (true, Some(stale), 1, None)
                    } else {
                        (false, None, 2, Some((0, 0, 1)))
                    },
                    "late {late}"
                );
                judged = true;
            },
        );
        assert!(judged, "late {late}");
    }
}

/// Whether `event` collects a decided GET of `client` at partition `cell`.
fn collects_a_read_of(cell: u8, client: usize, event: &super::Candidate) -> bool {
    event.0[0] == crate::sim::choice::Domain::Workload as u8
        && event.0[1] == super::READ
        && event.0[2] == cell
        && usize::from(event.0[3]) == client
}

/// A driver ends a get that no endpoint of its slot admitted in the turn
/// of the refusal, ahead of the get's deadline: at or behind the deadline
/// it writes `Expired`, whatever the get waited for. The wrong form is a
/// driver that reports `OwnerUnavailable` for a get that waited for its
/// engine's room to its deadline. Client 1 holds its session with owner
/// 0, whose links lose every datagram, and submits in one instant more
/// gets than its engine of owner 0 holds requests. The engine admits in
/// submit order, so the last get waits for room and ends at its deadline
/// with the others, `Expired`, with no admission and no endpoint.
///
/// 1. under the driver's own terminal that get counts as refused;
/// 2. reported `OwnerUnavailable`, it was taken at its deadline, and is no
///    get that an endpoint refused ahead of it: the run ends unsuccessful
///    under the text of an ending whose cause does not stand, and the get
///    counts nowhere.
///
/// A judge that held a get with no admission and no endpoint to nothing
/// more counts row 2 as refused, as it counts row 1.
#[test]
fn an_expiry_with_no_admission_told_as_unadmitted_earns_no_refusal() {
    use crate::net::driver::Outcome as Ended;
    /// The gets of one instant, above the requests that one engine holds.
    const GETS: usize = 12;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let mut judged = Vec::new();
    for planted in [false, true] {
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, crate::net::link::UNBOUNDED),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 1);
                let mut now = 0;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0) && cells[0].active(1),
                );
                let _witness = super::clients::witnessing();
                cells[0].set_faults(
                    super::link_faults(100, 0, 0, 0),
                    super::SOUND,
                    crate::net::link::TxRelease::AtDelivery,
                );
                let deadline = now + super::super::WAIT_US;
                for _ in 0..GETS {
                    assert_eq!(cells[0].get(1, 0, (0, 0), false, now), super::APPLIED);
                }
                let decided = |runnable: &[super::Candidate]| {
                    let reads = runnable.iter();
                    reads
                        .filter(|event| collects_a_read_of(0, 1, event))
                        .count()
                };
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |_, _, runnable| decided(runnable) == GETS,
                );
                assert_eq!(
                    (cells[0].pending(1), checker.first.get(), now >= deadline),
                    (GETS, None, true),
                    "the premise: every get ended at the deadline, and none is collected"
                );
                let last = super::candidate(super::READ, 0, 1, GETS as u32 - 1, 0, 0);
                let _told = planted
                    .then(|| super::clients::reporting(Ended::Expired, Ended::OwnerUnavailable));
                cells[0].apply(&last, now, &mut checker, Plant::None);
                assert_eq!(
                    super::clients::witnessed_admissions(),
                    [false],
                    "the premise: no engine admitted the get that is collected"
                );
                judged.push((
                    super::clients::witnessed(),
                    checker.first.get(),
                    checker.reached.refused,
                ));
            },
        );
    }
    let wrote = vec![(Ended::Expired, None)];
    assert_eq!(
        judged,
        [
            (wrote.clone(), None, 1),
            (
                wrote,
                Some(super::Failure::Unsuccessful(super::UNCAUSED)),
                0
            ),
        ],
        "the two rows: the terminal the driver wrote, the first failure and the refused gets"
    );
}

/// A get whose bytes break a rule of the cache fails for that rule,
/// whatever its terminal says of its ending. The wrong form is a judge
/// that names an ending whose cause does not stand ahead of the bytes,
/// and so ends a run unsuccessful, under no rule, where a get exposed
/// bytes that no upload wrote. Owner 0 holds an object of key 0 of three
/// fragments, each link holds one transmit reference at a time, and
/// client 1's get of it is cancelled behind the first fragment a step of
/// it took. The planted driver reports the get `Expired`, which its
/// deadline does not bear out. With the record of its bytes as the driver
/// kept it, the bytes are a prefix of the upload, and the run ends
/// unsuccessful under the text of an ending whose cause does not stand.
/// Under a record whose entry holds another first byte, the bytes are a
/// prefix of no upload, and the run's first failure is the rule on bytes
/// that no one upload of the get's key wrote. Neither get counts as
/// refused.
#[test]
fn a_get_told_as_expired_ahead_of_its_deadline_fails_for_its_bytes_first() {
    use crate::net::driver::Outcome as Ended;
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let len = 3 * crate::net::geometry::FRAGMENT_LEN - 100;
    let one_by_one = crate::net::link::LinkLimits {
        tx_slots: 1,
        ..crate::net::link::UNBOUNDED
    };
    let mut judged = Vec::new();
    for garbled in [false, true] {
        super::partitioned(
            (&setups[..2], &draws, false),
            (4096, one_by_one),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 1);
                let mut now = 0;
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].active(0) && cells[0].active(1),
                );
                let put = cells[0].put(0, 0, content(0, 0, 0, len), false, now);
                assert_eq!(put, super::APPLIED);
                checker.invoked(0, 0, len);
                let collection = upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                cells[0].apply(&collection, now, &mut checker, Plant::None);
                assert!(
                    checker.keys[0].uploads[&0].published && checker.first.get().is_none(),
                    "the premise: owner 0 published key 0's upload"
                );
                let _witness = super::clients::witnessing();
                let deadline = now + super::super::WAIT_US;
                let get = cells[0].get(1, 0, (0, 0), false, now);
                assert_eq!(get, super::APPLIED);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| crate::net::driver::handed_any() || cells[0].pending(1) == 0,
                );
                assert!(
                    crate::net::driver::handed_any() && cells[0].cancellable(1, 0),
                    "the premise: a step took a fragment, and the get stands undecided"
                );
                assert_eq!(cells[0].cancel(1, 0, now), super::APPLIED);
                let _told = super::clients::reporting(Ended::Cancelled, Ended::Expired);
                let _garbled = garbled.then(super::clients::garbled);
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| cells[0].pending(1) == 0,
                );
                assert!(
                    now < deadline,
                    "the premise: the get is collected ahead of its deadline"
                );
                judged.push((
                    super::clients::witnessed(),
                    checker.first.get(),
                    checker.reached.refused,
                ));
            },
        );
    }
    let wrote = vec![(Ended::Cancelled, None)];
    let bytes = super::Failure::Violation(
        Obligation::Bytes,
        cataloged("an incomplete GET exposed bytes no one upload of its key wrote"),
    );
    assert_eq!(
        judged,
        [
            (
                wrote.clone(),
                Some(super::Failure::Unsuccessful(super::UNCAUSED)),
                0
            ),
            (wrote, Some(bytes), 0),
        ],
        "the get with its record as the driver kept it, and with another first byte: the terminal the driver wrote, the first failure and the refused gets"
    );
}

/// An acknowledgment and a publication count only under a terminal that a
/// driver writes for them. A driver ends an invalidate `Acknowledged`
/// behind the turn in which a transport took its INVALIDATE, and a put
/// `Published` on the reply of the owner that an engine's admission sent
/// it to, so either terminal holds an admission, and a published put's
/// carries no status, which a failed put's alone does. The wrong forms
/// are a driver that reports `Acknowledged` for an invalidate it never
/// sent, `Published` for a put its owner refused, and `Published` for a
/// put that no endpoint admitted. Each is handed out under endpoint 0,
/// which the contract names for key 0.
///
/// 1. The invalidate of key 0 is submitted ahead of client 0's session
///    with owner 0 and ends unsent, `OwnerUnavailable`, with no admission
///    and no endpoint. Reported `Acknowledged`, its terminal still holds
///    no admission.
/// 2. Owner 0's device fails every write, so the upload of key 0 ends
///    `Failed` under the owner's status. Reported `Published`, its
///    terminal still carries that status.
/// 3. The upload of key 0 is submitted ahead of client 0's session with
///    owner 0 and ends `OwnerUnavailable`, with no admission and no
///    endpoint. Reported `Published`, its terminal still holds no
///    admission.
///
/// Under the driver's own terminal each operation earns nothing and fails
/// nothing. Under the planted one each still earns nothing, no floor, no
/// count of acknowledgments, no count of publications and no published
/// mark, and ends the run unsuccessful under the text of a terminal that
/// its record does not show. A judge that read the outcome alone would
/// raise key 0's floor past versions that no owner was asked to remove,
/// and would count a publication that no owner made.
#[test]
fn an_acknowledgment_with_no_send_and_a_publication_with_a_status_earn_nothing() {
    use crate::net::driver::Outcome as Ended;
    const FAILING: super::DeviceFaults = super::DeviceFaults {
        write_error: 100,
        ..super::SOUND
    };
    let (draws, _, setups) = drawn_at(shape("cluster-broad").unwrap(), 1);
    let unshown = Some(super::Failure::Unsuccessful(
        "a put's or an invalidate's terminal names an ending that its record does not show",
    ));
    for planted in [false, true] {
        let failure = planted.then(|| unshown.clone()).flatten();
        let told = |from: Ended, to: Ended| planted.then(|| super::clients::reporting(from, to));
        let named = || planted.then(|| super::clients::naming(Some(0)));
        let mut acknowledged = None;
        super::partitioned(
            (&setups[..2], &draws, true),
            (4096, crate::net::link::UNBOUNDED),
            crate::net::driver::key_number,
            &mut |mut cells, mut clients| {
                let mut checker = checker(2, 2);
                // Key 0 took the versions below 3, so its invalidate names
                // an interval.
                checker.keys[0].next = Some(3);
                let mut now = 0;
                let _witness = super::clients::witnessing();
                let invalidate = cells[0].invalidate(0, now, &mut checker, Plant::None);
                assert_eq!(invalidate, super::APPLIED);
                let (_told, _named) = (told(Ended::OwnerUnavailable, Ended::Acknowledged), named());
                driven_together(
                    (&mut cells[..], &mut *clients),
                    &mut checker,
                    &mut now,
                    |cells, _, _| !super::clients::witnessed().is_empty() && !cells[0].returning(),
                );
                assert_eq!(
                    (
                        super::clients::witnessed(),
                        super::clients::witnessed_admissions()
                    ),
                    (vec![(Ended::OwnerUnavailable, None)], vec![false]),
                    "planted {planted}: the premise: the driver ended the invalidate unsent, with no admission and no endpoint"
                );
                acknowledged = Some((
                    checker.floor(0),
                    checker.reached.invalidated,
                    checker.first.get(),
                ));
            },
        );
        let mut published = Vec::new();
        for sent in [true, false] {
            super::partitioned(
                (&setups[..2], &draws, false),
                (4096, crate::net::link::UNBOUNDED),
                crate::net::driver::key_number,
                &mut |mut cells, mut clients| {
                    let mut checker = checker(2, 1);
                    let mut now = 0;
                    if sent {
                        driven_together(
                            (&mut cells[..], &mut *clients),
                            &mut checker,
                            &mut now,
                            |cells, _, _| cells[0].active(0),
                        );
                        cells[0].set_faults(
                            crate::net::link::Faults::default(),
                            FAILING,
                            crate::net::link::TxRelease::AtDelivery,
                        );
                    }
                    let put = cells[0].put(0, 0, content(0, 0, 0, 2000), false, now);
                    assert_eq!(put, super::APPLIED);
                    checker.invoked(0, 0, 2000);
                    let collection =
                        upload_ended(&mut cells, &mut *clients, &mut checker, &mut now, 0);
                    let _witness = super::clients::witnessing();
                    let wrote = if sent {
                        (Ended::Failed, Some(0))
                    } else {
                        (Ended::OwnerUnavailable, None)
                    };
                    let (_told, _named) = (told(wrote.0, Ended::Published), named());
                    cells[0].apply(&collection, now, &mut checker, Plant::None);
                    assert_eq!(
                        (
                            super::clients::witnessed(),
                            super::clients::witnessed_admissions()
                        ),
                        (vec![wrote], vec![sent]),
                        "planted {planted}: the premise: the driver ended the upload as its owner's refusal, or the want of a session, ended it"
                    );
                    let upload = checker.keys[0].uploads[&0];
                    published.push((
                        checker.reached.published,
                        checker.keys[0].published,
                        upload.published,
                        checker.first.get(),
                    ));
                },
            );
        }
        let none = (0, false, false, failure.clone());
        assert_eq!(
            (acknowledged, published),
            (Some((0, 0, failure.clone())), vec![none.clone(), none]),
            "planted {planted}: key 0's floor, the count of acknowledged invalidates and the first failure; then for the refused upload and for the unsent one the count of publications, whether key 0 holds one, whether the upload reads published, and the first failure"
        );
    }
}
