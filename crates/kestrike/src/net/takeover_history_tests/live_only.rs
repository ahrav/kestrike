//! A takeover history with one live-only member, judged by the history oracle on the script's own witness, and its
//! two controls.
//!
//! The property is the retention the takeover histories judge by the oracle's restart obligation, for the class the
//! retention module states, in the one case of it that this history runs: a captured entry is live-only at an
//! activation when one publication or more of its key
//! and label may take hold below the activated tenure and each of them carries the script's provider witness. No
//! load can honor the deadline of such an entry, since its publication stored no portable expiry, and the warm
//! load's rule RETAINED-OR-REFUSED omits it at every reading the load accepts. The oracle leaves a live-only entry
//! out of the set a successor must restore, passes its omission, and fails a successor that restores it by the rule
//! "a recovery restored a live-only entry".
//!
//! The history. Tenure A publishes objects 1 to 3 under a trusted reading of its scripted provider and object 4, a
//! millisecond of its monotonic clock later, under one untrusted reading, captures the four and writes its
//! checkpoint, whose row of object 4 holds the absent pair. A is lost. C takes the shard over, loads warm under a
//! trusted provider and reads every object. The history holds the witness as [`Event::Untrusted`] ahead of object
//! 4's publication: the test records it from the reading it queued, and no report, counter, stored pair or omitted
//! count of the product feeds it.
//!
//! It is one seeded takeover over the simulated device and the store double. The test steps the two tenures
//! serially with the recovery helper pool's jobs inline, while the successor's warm load starts and joins scoped
//! workers for its busy shares. It shows no planned handoff and no expiry across the host loss.

use super::*;
use crate::storage::warm_sim::{RETAIN_ABSENT, tenure_a_unpaired, tenure_a_untrusted};

/// The objects tenure A publishes.
const COUNT: u8 = 4;
/// The object A publishes last, under the untrusted reading.
pub(super) const LIVE_ONLY: u8 = COUNT;

/// What one run of the history saw behind tenure A.
pub(super) struct Seen {
    /// The entries the successor's load installed and the entries it omitted, by its owner's report.
    load: (u64, u64),
    /// The objects the successor restored, ascending.
    restored: Vec<u8>,
    /// Each complete read's object and the bytes the client received, ascending by object.
    hits: Vec<(u8, Vec<u8>)>,
    /// Whether the GET of [`LIVE_ONLY`] answered missing.
    missed: bool,
    /// The oracle's verdict on the history.
    judged: Result<Vec<Preserved>, Verdict>,
    /// The world behind the successor's end, for the cycles' judgment of the same history.
    pub(super) world: World,
}

/// The objects A published under the trusted reading, each with the bytes its label names.
fn trusted() -> Vec<(u8, Vec<u8>)> {
    (1..LIVE_ONLY).map(|n| (n, content(n, first(n)))).collect()
}

/// Disarms the plant `RETAIN_ABSENT` of its thread when dropped, so a bring-up that unwinds leaves no later load
/// of the thread planted.
struct Disarm;

impl Drop for Disarm {
    fn drop(&mut self) {
        RETAIN_ABSENT.with(|armed| armed.set(false));
    }
}

/// Runs the module's history: with the witness in the history when `witness`, and with the warm load's plant
/// `RETAIN_ABSENT` armed around the successor's bring-up when `plant`.
///
/// # Panics
///
/// When A's checkpoint does not hold the absent pair in the row of [`LIVE_ONLY`] and a present pair in every other
/// row, when A's volume counted other than one publication with no pair, and when the successor's load does not
/// open: each is a premise of every arm.
pub(super) fn run(witness: bool, plant: bool) -> Seen {
    let a = tenure_a_untrusted(COUNT, LIVE_ONLY, |n| content(n, first(n)));
    assert_eq!(
        a.absent, 1,
        "premise: the writer counted one publication with no portable pair"
    );
    let records = shard_store(a.named, false);
    let mut world = World::over(a, records, false, |_| None);
    // Zero in both fields is the absent pair; a present pair holds zero in neither.
    let rows = checkpoint_entries(&storage(1), &world.a.media, (world.shard, world.a.named));
    let mut pairs: Vec<(u8, bool, bool)> = (rows.iter())
        .map(|row| {
            let n = (1..=COUNT).find(|&n| object_key(n) == row.key);
            let n = n.expect("premise: a row of an object A published");
            (n, row.deadline_ns == 0, row.lifetime_ms == 0)
        })
        .collect();
    pairs.sort_unstable();
    let stored: Vec<(u8, bool, bool)> = (1..=COUNT)
        .map(|n| (n, n == LIVE_ONLY, n == LIVE_ONLY))
        .collect();
    assert_eq!(
        pairs, stored,
        "premise: the checkpoint's row of object {LIVE_ONLY} alone holds the absent pair"
    );
    if witness {
        let published =
            |event: &Event| matches!(event, Event::Publish { n, .. } if *n == LIVE_ONLY);
        let at = world.events.iter().position(published);
        let at = at.expect("premise: the object's publication");
        world.events.insert(at, Event::Untrusted { n: LIVE_ONLY });
    }
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    RETAIN_ABSENT.with(|armed| armed.set(plant));
    let _disarm = Disarm;
    let load = serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            // The bring-up has ended: no later load of this thread reads the plant.
            RETAIN_ABSENT.with(|armed| armed.set(false));
            assert_eq!(
                outcome,
                MetadataOutcome::Open,
                "premise: the successor's load installs"
            );
            serving.read_all(world);
            let account = owner_entry(world, serving).retention;
            let account = account.expect("premise: the owner reports its load's account");
            let counted = account.installed.zip(account.omitted);
            counted.expect("premise: the account counts its entries")
        },
    );
    let mut hits: Vec<(u8, Vec<u8>)> = (world.events.iter())
        .filter_map(|event| match event {
            Event::Read {
                n,
                answer: Answer::Hit(_, bytes),
                ..
            } => Some((*n, bytes.clone())),
            _ => None,
        })
        .collect();
    hits.sort_unstable();
    Seen {
        load,
        restored: world.restored(),
        hits,
        missed: world.missed(LIVE_ONLY),
        judged: world.judged(),
        world,
    }
}

/// The successor of a takeover serves the members of the trusted publications and omits the live-only one. Its
/// load installs three entries and omits one, it restores and serves objects 1 to 3, each with its exact bytes, and
/// object 4 answers missing. With the witness in the history the oracle passes: its account reads three members,
/// all served and none excused, so the omitted object is no member of the retained set.
#[test]
fn a_takeover_omits_a_live_only_member_and_serves_the_trusted_publications_exactly() {
    let seen = run(true, false);
    let members = usize::from(LIVE_ONLY - 1);
    assert_eq!(
        seen.load,
        (members as u64, 1),
        "the load installs all but one and omits one"
    );
    let published: Vec<u8> = trusted().into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        seen.restored, published,
        "the restored set is the trusted publications"
    );
    assert_eq!(
        seen.hits,
        trusted(),
        "each trusted publication is served its exact bytes, and no other object is served"
    );
    assert!(seen.missed, "the live-only object answers missing");
    let account = account(seen.judged);
    assert_eq!(
        (account.members as usize, account.served as usize),
        (members, members)
    );
    assert_eq!(account.served_bytes, bytes_of(members));
    assert!(account.excused.is_empty(), "{:?}", account.excused);
}

/// Control: a successor that serves the live-only member fails the restart obligation. The same run with the
/// standing test-only plant `RETAIN_ABSENT` armed around the successor's bring-up, under which the load restores
/// an entry whose pair is absent as a member whose deadline lies far past every reading of the run. The successor
/// serves object 4, which shows that its load read the plant, and the oracle fails the restore of the object by
/// its rule for a live-only entry.
#[test]
fn control_a_successor_that_serves_a_live_only_member_fails_the_restart_obligation() {
    let seen = run(true, true);
    assert!(
        seen.restored.contains(&LIVE_ONLY),
        "the history records the planted load's restore of the live-only object: {:?}",
        seen.restored
    );
    assert!(
        (seen.hits.iter()).any(|(n, bytes)| *n == LIVE_ONLY && *bytes == content(*n, first(*n))),
        "the planted load restores and serves the live-only object: {:?}",
        seen.restored
    );
    assert_eq!(
        violated(seen.judged),
        (Obligation::Restart, "a recovery restored a live-only entry")
    );
}

/// Control: an omission with no witness fails as lost. The same run with the witness left out of the history, so
/// the oracle holds object 4 to the rules of every other captured entry: the successor restores and serves objects
/// 1 to 3 as in the passing run and omits object 4, the one captured entry it leaves out, and the restart
/// obligation fails. The failure is the plain loss text and not the text of a stale refusal standing in for a
/// recorded eviction, since the history records no eviction and no visibility end of the object in the successor's
/// tenure.
#[test]
fn control_an_omitted_member_with_no_witness_fails_as_lost_on_host_loss() {
    let seen = run(false, false);
    let published: Vec<u8> = trusted().into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        seen.restored, published,
        "the successor restores the trusted publications, as in the passing run"
    );
    assert_eq!(
        seen.hits,
        trusted(),
        "each trusted publication is served its exact bytes, so object 4 is the one captured entry left out"
    );
    assert!(seen.missed, "the object with no witness answers missing");
    assert_eq!(
        violated(seen.judged),
        (
            Obligation::Restart,
            "a retained entry outside every damage set was lost on host loss"
        )
    );
}

const FILLED: u8 = COUNT + 1;

fn witness(world: &mut World, n: u8) {
    let published = |event: &Event| matches!(event, Event::Publish { n: of, .. } if *of == n);
    let at = world.events.iter().rposition(published);
    let at = at.expect("premise: the object's publication");
    world.events.insert(at, Event::Untrusted { n });
}

/// A logical eviction of a live-only entry behind the tenure's first restore from its cut shows that the tenure held
/// the entry, also where that restore is of an object of another key group. The world lists two key groups of two
/// objects, and the publication of object 4 carries the witness. The tenure restores the two objects of the other
/// group and then the one of object 4's own. Evicted behind the first restore, object 4 passes in its own group and
/// fails the whole-history judgment. The control evicts it behind the third, and its own group fails. An eviction
/// ahead of every restore is the recovery's refusal and passes, and the summed account counts each of the three
/// members once. An eviction whose row records none pairs no two groups.
#[test]
fn an_eviction_behind_the_first_restore_of_another_key_group_shows_a_held_live_only_entry() {
    let held = (Obligation::Restart, "a recovery restored a live-only entry");
    let tenure = Tenure { g: 3, a: 10 };
    for (ahead, durable, group_fails, whole_fails) in [
        (0, true, false, false),
        (1, true, false, true),
        (1, false, false, false),
        (3, true, true, true),
    ] {
        let mut world = World::new(COUNT, false);
        witness(&mut world, LIVE_ONLY);
        let mut groups = world.key_groups();
        groups.sort_by_key(|group| group.contains(&LIVE_ONLY));
        let own = groups[1].clone();
        let mut restored = groups.concat();
        restored.retain(|&n| n != LIVE_ONLY);
        assert_eq!((groups.len(), restored.len()), (2, 3));
        let cut = Some(CUT);
        world.events.push(Event::Activate { tenure, cut });
        let from = world.events.len();
        world
            .events
            .extend(restored.iter().map(|&n| Event::Restore {
                n,
                label: first(n),
                tenure,
                cut: CUT,
            }));
        world.events.insert(
            from + ahead,
            Event::Evict {
                n: LIVE_ONLY,
                label: first(LIVE_ONLY),
                durable,
            },
        );
        for (n, bytes) in trusted() {
            world.events.push(Event::Read {
                n,
                tenure,
                high_water: Some(tenure),
                answer: Answer::Hit(first(n), bytes),
            });
        }
        for (judged, fails, members) in [
            (world.judged_group(&own), group_fails, 1),
            (world.judged_history(), whole_fails, 3),
        ] {
            if fails {
                assert_eq!(violated(judged), held, "behind {ahead} restores");
            } else {
                let kept = account(judged);
                assert_eq!((kept.members, kept.served), (members, members));
            }
        }
        if ahead != 1 {
            continue;
        }
        // Each group fits the bound of one history and the pair does not. Its reason is the verdict, and no pass.
        for n in [LIVE_ONLY, restored[0]].repeat(60) {
            world.events.push(Event::Read {
                n,
                tenure,
                high_water: Some(tenure),
                answer: Answer::Missing,
            });
        }
        assert!(groups.iter().all(|group| world.judged_group(group).is_ok()));
        let judged = world.judged_history();
        if !durable {
            assert!(judged.is_ok(), "{judged:?}");
            continue;
        }
        let Err(Verdict::Inconclusive(Inconclusive::HistoryBound { .. })) = judged else {
            panic!("{judged:?}");
        };
    }
}

/// A tenure's restores count for its own evictions alone. A second activation starts with none, from the cut or from no
/// cut, so an eviction ahead of its first restore is paired with no object that the tenure before it restored. The
/// control evicts the object under the first activation.
#[test]
fn an_eviction_ahead_of_its_tenures_first_restore_is_paired_with_no_restore_of_an_earlier_tenure() {
    let [earlier, later] = [10, 11].map(|a| Tenure { g: 3, a });
    for (second, paired) in [(None, true), (Some(Some(CUT)), false), (Some(None), false)] {
        let mut world = World::new(COUNT, false);
        let groups = world.key_groups();
        let other = groups.iter().find(|group| !group.contains(&LIVE_ONLY));
        let n = other.expect("premise: two key groups")[0];
        world.events.push(Event::Activate {
            tenure: earlier,
            cut: Some(CUT),
        });
        world.events.push(Event::Restore {
            n,
            label: first(n),
            tenure: earlier,
            cut: CUT,
        });
        let second = second.map(|cut| Event::Activate { tenure: later, cut });
        world.events.extend(second);
        world.events.push(Event::Evict {
            n: LIVE_ONLY,
            label: first(LIVE_ONLY),
            durable: true,
        });
        let pairs = world.evictions_behind_a_restore_of_another_group();
        assert_eq!(pairs, Vec::from_iter(paired.then_some([LIVE_ONLY, n])));
    }
}

fn unpaired_world() -> World {
    let a = tenure_a_unpaired(COUNT, |n| content(n, first(n)));
    assert_eq!(
        a.absent,
        u64::from(COUNT),
        "premise: the writer counted each publication with no portable pair"
    );
    let records = shard_store(a.named, false);
    let mut world = World::over(a, records, false, |_| None);
    let rows = checkpoint_entries(&storage(1), &world.a.media, (world.shard, world.a.named));
    let absent = |row: &&crate::storage::CaptureEntry| (row.deadline_ns, row.lifetime_ms) == (0, 0);
    assert_eq!(
        (rows.len(), rows.iter().filter(absent).count()),
        (usize::from(COUNT), usize::from(COUNT)),
        "premise: every row of the checkpoint holds the absent pair"
    );
    for n in 1..=COUNT {
        witness(&mut world, n);
    }
    world
}

type Clocked = (
    Option<crate::storage::LoadCause>,
    Option<crate::storage::portable::ClockReason>,
);

fn no_snapshot() -> Clocked {
    use crate::storage::portable::{ClockOther, ClockReason, ProviderCause, Untrusted};
    let provider = ProviderCause::new(Untrusted::NoSnapshot).expect("a provider cause");
    let reason = ClockReason::Other(ClockOther::Provider(provider));
    (Some(crate::storage::LoadCause::Clock), Some(reason))
}

#[test]
fn a_takeover_under_a_refused_clock_opens_a_checkpoint_of_absent_pairs_and_serves_misses() {
    let mut world = unpaired_world();
    world.untrusted = true;
    let load = serve_taken(&mut world, c_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "the successor's load opens");
        serving.read_all(world);
        let warm = serving.owner.recovery_report().warm;
        (warm.installed, warm.omitted, warm.cause)
    });
    assert_eq!(load, (0, u64::from(COUNT), None));
    assert_eq!(world.restored(), [0u8; 0], "the load restores no object");
    assert!((1..=COUNT).all(|n| world.missed(n)), "each object misses");
    let account = account(world.judged());
    assert_eq!((account.members, account.served), (0, 0));
    assert!(account.excused.is_empty(), "{:?}", account.excused);
}

#[test]
fn a_takeover_under_a_refused_clock_holds_a_checkpoint_that_stores_present_pairs() {
    let a = tenure_a_untrusted(COUNT, LIVE_ONLY, |n| content(n, first(n)));
    let records = shard_store(a.named, false);
    let mut world = World::over(a, records, false, |_| None);
    world.untrusted = true;
    let load = serve_taken(&mut world, c_host(), |_, serving, outcome| {
        let warm = serving.owner.recovery_report().warm;
        (outcome, (warm.cause, warm.reason), warm.installed)
    });
    let unrestorable = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
    assert_eq!(load, (unrestorable, no_snapshot(), 0));
    assert_eq!(
        world.restored(),
        [0u8; 0],
        "the refused load restores no object"
    );
}

fn refills_on_the_media(world: &World, serving: &Serving<'_>) -> Vec<bool> {
    use crate::storage::store::Key;
    use crate::storage::warm_sim::{SuffixRecord, range_records};
    let mut reads = store_client(&world.records);
    let record = reads.read::<ShardRecord>(Key::Shard(world.shard));
    let record = record.expect("the shard record");
    let (cut, ancestry) = (record.value().cut, record.value().ancestry.as_slice());
    let last = *ancestry
        .last()
        .expect("premise: the record holds C's suffix");
    let durable = serving.storage.with_suffix(|log| log.durable());
    let durable = durable.expect("premise: C's log is open");
    let from = last.start.max(cut).min(durable);
    let records = range_records(&world.a.media.borrow(), last.session, from..durable);
    let pairs = records.iter().filter_map(|record| match record {
        SuffixRecord::Insert(entry) if entry.key == object_key(FILLED) => {
            Some((entry.deadline_ns, entry.lifetime_ms) != (0, 0))
        }
        _ => None,
    });
    pairs.collect()
}

fn reused(present: bool, trusted: bool) -> (MetadataOutcome, Clocked, u64, Vec<(u8, Vec<u8>)>) {
    use crate::storage::portable::scripted::TEST_EARLIEST;
    let mut world = unpaired_world();
    world.untrusted = true;
    let units: Vec<u64> = (1..=COUNT).map(|n| u64::from(world.units(n).1)).collect();
    serve_taken(&mut world, c_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C's load opens");
        assert!(
            serving.open_suffix(&world.records),
            "premise: C's suffix opens"
        );
        if present {
            let readings = serving.readings.as_ref().expect("the successor's provider");
            readings.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
        }
        assert!(serving.fill(world, FILLED), "premise: C publishes the fill");
        if !present {
            witness(world, FILLED);
        }
        let route = serving.storage.fingerprint_of(&object_key(FILLED));
        let fingerprint = route.expect("premise: the key routes").2;
        let held = serving.resident();
        let held = held.iter().find(|(of, _)| *of == fingerprint);
        let unit = held.expect("premise: the fill is resident").1;
        assert!(
            !units.contains(&unit),
            "the fill took a payload unit outside the omitted entries', which C's load keeps until C's first Publish: {unit} of {units:?}"
        );
        serving.capture_pass();
        serving.run_until_quiet();
        assert_eq!(
            refills_on_the_media(world, serving),
            [present],
            "C's suffix on the media holds one INSERT of the fill, with the pair the fill stored"
        );
    });
    world.untrusted = !trusted;
    world.designate_fresh();
    serve_taken(&mut world, d_host(), |world, serving, outcome| {
        if outcome == MetadataOutcome::Open {
            serving.read_all(world);
            let missed = (1..=FILLED).filter(|&n| world.missed(n)).count();
            let expected = usize::from(COUNT) + usize::from(!present);
            assert_eq!(missed, expected, "each omitted object answers missing");
        }
        let hits = world.events.iter().filter_map(|event| match event {
            Event::Read {
                n,
                answer: Answer::Hit(_, bytes),
                ..
            } => Some((*n, bytes.clone())),
            _ => None,
        });
        let hits = hits.collect();
        let warm = serving.owner.recovery_report().warm;
        (outcome, (warm.cause, warm.reason), warm.installed, hits)
    })
}

#[test]
fn units_a_takeover_under_a_refused_clock_left_free_carry_a_fill_judged_by_its_own_pair() {
    let open = MetadataOutcome::Open;
    assert_eq!(reused(false, false), (open, (None, None), 0, vec![]));
    assert_eq!(reused(false, true), (open, (None, None), 0, vec![]));
    let refill = (FILLED, content(FILLED, first(FILLED)));
    assert_eq!(reused(true, true), (open, (None, None), 1, vec![refill]));
    let unrestorable = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
    assert_eq!(
        reused(true, false),
        (unrestorable, no_snapshot(), 0, vec![])
    );
}
