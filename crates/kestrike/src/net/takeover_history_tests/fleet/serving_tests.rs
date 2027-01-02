//! The serving phase of the fleet world under a store fault of every tenure's serving duties: an outage, a latency
//! charge and unknown write replies, each over one window of [`FAULT_ROUNDS`] rounds while every shard serves GETs,
//! publishes a FILL and holds two INVALIDATEs (`degraded::ServingLog`). Each cell is judged by its contract, the
//! requests each owner actor sent during the fault and in the first recovery window, and the release of the held
//! INVALIDATEs after the heal (`oracles::degraded`), with planted controls of the request bounds, of the count at
//! the store double, of the acknowledgment inside an unknown-reply window and of the release. Two further runs lose the
//! host of one shard inside the outage, with its INVALIDATEs held and their removal records on the media: a successor
//! that left their objects out passes, and one that serves them fails. The same loss with one held object filled again
//! behind its removal passes a successor that serves the later entry and fails one that drops it, and with the removal
//! records damaged it fails a successor that applies them.

use super::degraded::{FAULT_ROUNDS, GET_ROUNDS, LATENCY_ROUNDS, Mark, SETTLE_ROUNDS};
use super::degraded_tests::{failed_at, judged, unrun};
use super::faults::{Action, Close, Faults, OWNER_RECOVERY_ROUNDS, Window};
use super::host_tests::hosted_unstarted;
use super::hosts;
use super::oracles;
use super::repair_tests::planted;
use super::volume_tests::passing;
use super::*;
use crate::net::takeover_history_tests::{Answer, Event, readmitted, violated};
use crate::oracle::MAX_KEYS;
use crate::storage::owner_fixture::{
    admit_by_magic, missummed, set_clock, suffix_blocks, suffix_pad, whole_suffix_records,
};
use crate::storage::store::Key;
use crate::storage::store::sim::Sent;
use crate::storage::warm_sim::{block_unit, checkpoint_entries, invalidation_of};
use crate::storage::{DELTA_REPLAY_PLANT, DeltaReplayPlant};

/// Each serving scenario scripts one store window, over the serving duties of every cell.
fn window(report: &Report) -> &Window {
    match report.degraded.windows.as_slice() {
        [window] => window,
        windows => panic!("one store window, not {windows:?}"),
    }
}

fn sent_by(sent: &[((u32, Key), Sent)], actor: u32) -> Vec<(Key, Sent)> {
    let of_actor = sent.iter().filter(|((of, _), _)| *of == actor);
    of_actor.map(|((_, key), sent)| (*key, *sent)).collect()
}

/// The checks every serving cell shares: the window healed after [`FAULT_ROUNDS`]; every cell's tenure kept
/// serving with no duty exit; inside the window each shard served at least one GET of an object it holds every four
/// GET rounds and missed each GET of a held object; every other GET of the phase was served its exact bytes within
/// [`SETTLE_ROUNDS`] rounds and every FILL published; each shard held two INVALIDATEs on one coverage page, the one
/// with the higher key first, and the duties acknowledged both, in the order held, each after an acknowledged commit
/// of that page since the hold whose version carries the entry; and the first recovery window lasts one record view
/// period.
fn serving_cell(config: &Config) -> Report {
    let report = passing(config);
    let window = window(&report);
    assert_eq!(window.healed(), Some(window.fired + FAULT_ROUNDS));
    assert_eq!(report.duties.exits, []);
    let serving = &report.degraded.serving;
    for shard in &report.shards {
        let shard = shard.placement.shard.get();
        let gets = serving.gets.iter().filter(|get| get.shard == shard);
        let inside = gets.clone().filter(|get| get.inside && !get.held);
        assert!(
            inside.count() as u64 >= FAULT_ROUNDS / GET_ROUNDS / 4,
            "shard {shard}"
        );
        let held = gets.clone().filter(|get| get.held);
        assert!(held.clone().count() >= 1, "shard {shard}");
        assert!(
            held.clone()
                .all(|get| get.inside && get.served == Some(false) && get.missing),
            "shard {shard}"
        );
        for get in gets.filter(|get| !get.held) {
            assert_eq!(get.served, Some(true), "{get:?}");
            let settled = get.settled.expect("a settled GET");
            assert!(settled <= get.round + SETTLE_ROUNDS, "{get:?}");
        }
    }
    assert_eq!(serving.fills.len(), report.shards.len());
    assert!(serving.fills.iter().all(|fill| fill.published));
    // Each FILL is the phase's own: object 10 of the eight-object layout, in the round the window fired.
    let scripted = |fill: &super::degraded::Fill| (fill.n, fill.round) == (10, window.fired);
    assert!(serving.fills.iter().all(scripted), "{:?}", serving.fills);
    assert_eq!(serving.holds.len(), 2 * report.shards.len());
    for pair in serving.holds.chunks(2) {
        let [first, second] = pair else {
            unreachable!("pairs of holds");
        };
        assert_eq!((first.shard, first.page), (second.shard, second.page));
        let key = crate::storage::warm_sim::object_key;
        assert!(key(first.n) > key(second.n), "held against key order");
        assert!(first.order < second.order && first.released < second.released);
        for held in pair {
            let asked = serving
                .gets
                .iter()
                .filter(|get| get.held && get.inside && (get.shard, get.n) == (held.shard, held.n));
            assert!(
                asked.count() >= 1,
                "a GET of each held object inside the window: {held:?}"
            );
            let acknowledged = held.acknowledged.expect("an acknowledged INVALIDATE");
            assert!(acknowledged.replied > held.held.replied, "{held:?}");
            assert!(acknowledged.carries && !held.held.carries, "{held:?}");
            // The page's last version at the acknowledgment covers the entry, and its own write was acknowledged.
            assert_eq!(acknowledged.acked, Some(acknowledged.commits), "{held:?}");
            assert_eq!(
                (held.held.acked, held.held.unacked),
                (None, None),
                "{held:?}"
            );
        }
    }
    let (rounds, _) = window.first().expect("a closed first recovery window");
    assert_eq!(rounds.end - rounds.start, OWNER_RECOVERY_ROUNDS);
    report
}

/// Root 1 of [`serving_outage_on`].
#[test]
fn a_store_outage_of_the_serving_duties_keeps_every_hit_store_free_and_releases_the_held_invalidates_after_the_heal()
 {
    serving_outage_on(1);
}

/// Through a store outage of every tenure's serving duties on `root`, each shard serves every GET of an object it
/// holds and publishes its FILL, and the store double counts no request on its records from the firing to the heal.
/// Each owner actor's requests during the outage are its record views alone, one volume-record and one shard-record
/// read a view period, and coverage writes of its held page, all stopped and none a page read, so no hit adds one.
/// Both INVALIDATEs stay held and unacknowledged through the outage; after the heal one acknowledged write of their
/// page releases them in the order held, and each owner sends exactly one request of each record it touches in the
/// first recovery window.
pub(super) fn serving_outage_on(root: u64) {
    let report = serving_cell(&Config::serving_outage(root));
    let window = window(&report);
    let healed = window.healed().expect("a heal");
    let serving = &report.degraded.serving;
    let (_, during) = window.during().expect("a closed fault span");
    for count in &serving.store {
        let closed = count.closed.expect("a count at the heal");
        assert_eq!(
            closed.0 - count.fired.0,
            closed.1 - count.fired.1,
            "every request at the double passed a counted reach: {count:?}"
        );
        let shard = crate::net::ownership::Shard::new(count.shard).expect("a shard");
        let standby = (during.iter())
            .filter(|((actor, key), _)| *actor < super::DUTY_ACTORS && *key == Key::Shard(shard));
        let (reads, writes) = standby.fold((0, 0), |(r, w), (_, sent)| {
            (r + sent.reads - sent.stopped, w + sent.writes)
        });
        assert_eq!(writes, 0, "a standby's wait writes nothing: {count:?}");
        assert!(
            closed.0 - count.fired.0 >= reads,
            "the standbys' role reads of the shard record reach the double: {count:?}"
        );
    }
    let periods = FAULT_ROUNDS.div_ceil(oracles::VIEW_ROUNDS);
    for at in 0..report.shards.len() {
        let sent = sent_by(&during, duty_actor(at));
        let reads: Vec<u64> = (sent.iter())
            .filter(|(key, _)| matches!(key, Key::Shard(_) | Key::Volume(_)))
            .map(|(_, sent)| sent.reads)
            .collect();
        // An owner views once a period from its own first view, which is the window's first round or the one after
        // it, so the window holds one view for each of its periods or one fewer.
        let viewed = reads[0];
        assert!(
            reads == [viewed, viewed] && (periods - 1..=periods).contains(&viewed),
            "one view a period: {sent:?}"
        );
        assert!(
            (sent.iter()).all(|(_, sent)| sent.stopped == sent.reads + sent.writes),
            "the outage stopped every request: {sent:?}"
        );
        let pages = sent.iter().filter(|(key, _)| matches!(key, Key::Page(..)));
        let (reads, writes) = pages.fold((0, 0), |(r, w), (_, sent)| {
            (r + sent.reads, w + sent.writes)
        });
        assert_eq!(reads, 0, "{sent:?}");
        assert!(writes >= 1, "{sent:?}");
    }
    for held in &serving.holds {
        let acknowledged = held.acknowledged.expect("an acknowledged INVALIDATE");
        let heal = held.at_heal.expect("a heal mark");
        assert_eq!(
            (heal.commits, heal.replied),
            (held.held.commits, held.held.replied)
        );
        assert!(acknowledged.round >= healed, "{held:?}");
        assert_eq!(acknowledged.replied, heal.replied + 1, "{held:?}");
    }
    let (_, first) = window.first().expect("a closed first recovery window");
    for at in 0..report.shards.len() {
        let sent = sent_by(&first, duty_actor(at));
        assert!(!sent.is_empty());
        assert!(
            (sent.iter()).all(|(_, sent)| sent.reads + sent.writes == 1),
            "{sent:?}"
        );
    }
}

/// The cell of `small` whose owner is lost inside the outage: s5, the one shard that H4 holds.
const LOST: usize = 5;

/// The run of [`lost_behind`]: its report, the two objects whose INVALIDATEs the lost tenure held, the object of each
/// GET that a later tenure of the shard answered with the exact bytes of one of the object's labels, the object of each
/// GET that it answered with a miss, what each recorded read of it gave, each object that such a tenure's index restored
/// with the label of its entry, and the history oracle's verdict on the shard over the objects that the checkpoint its
/// record named at the loss lists, both held ones among them. The shard's other objects are the two FILLs of the lost
/// tenure.
struct Lost {
    report: Report,
    held: Vec<u8>,
    hits: Vec<u8>,
    /// The object of each read that `Event::record` records as a complete delivery, whatever its bytes: a hit, or a GET
    /// that was cut behind as many bytes as the object has.
    delivered: Vec<u8>,
    missed: Vec<u8>,
    /// The object of each recorded read, the label whose exact bytes the read gave, if any, and whether it was a miss. A
    /// GET that the client refused locally leaves no row, and the owner's receipt behind a cut delivery is no read.
    gave: BTreeSet<(u8, Option<u64>, bool)>,
    restored: Vec<(u8, crate::oracle::Label)>,
    listed: Result<(), crate::oracle::Verdict>,
}

impl Lost {
    /// The successor dropped object `n`: it restored no entry of it, answers its GET with a miss and completes no delivery
    /// for it, of its bytes or of any other. An entry that was restored and does not read leaves the sweep as short.
    fn dropped(&self, n: u8) {
        let Self {
            restored,
            missed,
            hits,
            delivered,
            ..
        } = self;
        assert!(restored.iter().all(|(of, _)| *of != n), "{n}: {restored:?}");
        assert!(missed.contains(&n), "{n}: {missed:?}");
        assert!(!hits.contains(&n), "{n}: {hits:?}");
        assert!(!delivered.contains(&n), "{n}: delivered {delivered:?}");
    }
}

/// The FILLs of the lost tenure: the boot workload's and the phase's.
const FILLS: [u8; 2] = [9, 10];

/// [`lost_behind`] with nothing done ahead of the loss.
fn lost_inside_the_outage(plant: Option<DeltaReplayPlant>) -> Lost {
    lost_behind(plant, |_, _, _| {})
}

/// [`lost_and_settled`] with nothing done to the media behind the loss.
fn lost_behind(
    plant: Option<DeltaReplayPlant>,
    ahead: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &[u8]),
) -> Lost {
    lost_and_settled(plant, ahead, |_| {})
}

/// The store outage of [`serving_outage_on`] on root 1 with the host of cell [`LOST`] lost inside it. Each tenure's
/// storage clock follows the round, so the removal records of the phase's INVALIDATEs become durable, and the host is
/// lost in the first round that finds the lost tenure's suffix log with no record pending. `ahead` runs in such a round,
/// with the two held objects, and the loss waits for the records that it leaves pending. No coverage write of the
/// held page committed by then, and the duties acknowledged neither INVALIDATE. The outage lasts twice its rounds, past
/// the takeover's sweep: at the heal each other owner writes the page of the INVALIDATEs it holds, which the watch of
/// an untouched shard refuses while the loss is open. `behind` gets the shard's world once the loss closed the lost
/// tenure, which settles its INVALIDATEs by the media, and ahead of the successor's load. `plant` is armed from the loss
/// to the end of the host loop, in which the successor's load is the one load.
fn lost_and_settled(
    plant: Option<DeltaReplayPlant>,
    ahead: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &[u8]),
    behind: impl FnOnce(&super::super::World),
) -> Lost {
    let config = Config::serving_outage(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    let mut script = config.scenario.episodes(false);
    script[0].heal = Some(2 * FAULT_ROUNDS);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let (mut held, mut hits, mut listed) = (Vec::new(), Vec::new(), Ok(()));
    let (mut delivered, mut missed, mut restored) = (Vec::new(), Vec::new(), Vec::new());
    let mut gave = BTreeSet::new();
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        let pending = |live: &Live<'_>| {
            let serving = live[LOST].as_ref().expect("the lost shard's tenure");
            serving.storage.with_suffix(|log| log.pending_records())
        };
        let mut ahead = Some(ahead);
        loop {
            while fleet.degraded.serving.holds.is_empty() || pending(live) != Ok(0) {
                let since = fleet.round - fleet.host_start;
                assert!(since < FAULT_ROUNDS, "premise: the records are durable");
                fleet.episodes(live, slots)?;
                let now_ns = fleet.round * ROUND_US * 1_000;
                for serving in live.iter().flatten() {
                    set_clock(serving.storage, &[Some(now_ns)]);
                }
                fleet.turn(live);
            }
            let Some(ahead) = ahead.take() else {
                break;
            };
            let shard = fleet.cells[LOST].placement.shard.get();
            let holds = fleet.degraded.serving.holds.iter();
            held.extend(holds.filter(|hold| hold.shard == shard).map(|hold| hold.n));
            ahead(fleet, live, &held);
        }
        let shard = fleet.cells[LOST].placement.shard.get();
        let holds = fleet.degraded.serving.holds.iter();
        for hold in holds.filter(|hold| hold.shard == shard) {
            let commits = fleet.store.0.borrow().commit_count(&hold.page);
            assert_eq!(commits, hold.held.commits, "premise: no coverage write");
            assert_eq!(hold.acknowledged, None, "premise: no acknowledgment");
        }
        let world = &fleet.cells[LOST].world;
        let named = world.checkpoint_named().expect("a named checkpoint");
        let serving = live[LOST].as_ref().expect("the lost shard's tenure");
        let list = checkpoint_entries(serving.storage, &world.a.media, (world.shard, named));
        let lost = fleet.lose_host(live, fleet.cells[LOST].holder, hosts::Up::Down)?;
        assert_eq!(lost, [LOST], "premise: the host held one shard");
        behind(&fleet.cells[LOST].world);
        fleet.open_loss(live, lost, hosts::Ends::Hosts)?;
        let from = fleet.cells[LOST].world.events.len();
        DELTA_REPLAY_PLANT.with(|cell| cell.set(plant));
        let ran = fleet.run_hosts(live, slots);
        DELTA_REPLAY_PLANT.with(|cell| cell.set(None));
        let world = &fleet.cells[LOST].world;
        for event in &world.events[from..] {
            match event {
                Event::Read {
                    answer: Answer::Receipt,
                    ..
                } => {}
                Event::Read { n, answer, .. } => {
                    let delivery = match answer {
                        Answer::Hit(label, bytes) => Some((label, bytes)),
                        Answer::Cut(label, bytes) if bytes.len() == content(*n, *label).len() => {
                            Some((label, bytes))
                        }
                        _ => None,
                    };
                    let exact = delivery
                        .filter(|(label, bytes)| **bytes == content(*n, **label))
                        .map(|(label, _)| label.0);
                    let hit = exact.is_some() && matches!(answer, Answer::Hit(..));
                    let miss = matches!(answer, Answer::Missing);
                    hits.extend(hit.then_some(*n));
                    delivered.extend(delivery.map(|_| *n));
                    missed.extend(miss.then_some(*n));
                    gave.insert((*n, exact, miss));
                }
                Event::Restore { n, label, .. } => restored.push((*n, *label)),
                _ => {}
            }
        }
        let numbers = world.objects.iter().map(|object| object.n);
        let (on_list, beside): (Vec<u8>, Vec<u8>) =
            numbers.partition(|&n| list.iter().any(|entry| entry.key == object_key(n)));
        let both = held.iter().all(|n| on_list.contains(n));
        assert!(both, "premise: the checkpoint lists both held objects");
        assert_eq!(beside, FILLS, "premise: the boot FILL and the phase's");
        let mut groups = on_list.chunks(MAX_KEYS);
        listed = groups.try_for_each(|group| world.judged_group(group).map(drop));
        ran
    });
    let report = played.expect("a run inside the limits");
    assert_eq!(
        held.len(),
        2,
        "premise: the lost tenure held both INVALIDATEs"
    );
    println!(
        "held {held:?}, hits {hits:?}, listed {listed:?}: {}",
        report.summary()
    );
    Lost {
        report,
        held,
        hits,
        delivered,
        missed,
        gave,
        restored,
        listed,
    }
}

/// A host lost with two INVALIDATEs held, no coverage write of them committed and both removal records whole on the
/// media: the successor's replay leaves the two objects out, and the retained set passes over the objects that the
/// checkpoint lists. The sweep counts five of them, the eight less the boot workload's INVALIDATE and the two held
/// ones. It counts neither FILL of the lost tenure, so the case asks for an exact hit of each.
///
/// The retained set over every object stays red, by "a recovery restored an entry its cut never captured": the two
/// FILLs of the lost tenure stand whole on its journal, the successor serves them, and the fleet joins no such FILL to
/// a cut. The case can read the whole set where the loss of a host joins the durable FILLs of its tenures to the cut
/// that their shard's record names, and the sweep counts each object that the cut captured.
#[test]
fn a_successor_that_read_the_removal_records_of_two_held_invalidates_passes_without_their_objects()
{
    let Lost {
        report,
        held,
        hits,
        listed,
        ..
    } = lost_inside_the_outage(None);
    let red = "a recovery restored an entry its cut never captured";
    let (red, pass) = (Verdict::Fail(red, "shard 6".into()), Verdict::Pass);
    let unrun = Verdict::Unrun(oracles::NO_RECONCILER);
    let verdicts = [
        ("one owner per tenure", &pass),
        ("volume kept", &pass),
        ("retained set", &red),
        ("settle or blocker", &unrun),
        ("host share", &pass),
        ("untouched shards", &pass),
    ];
    assert_eq!(report.verdicts.named(), verdicts);
    assert_eq!(listed, Ok(()));
    let last = report.shards[LOST].recoveries.last().expect("a takeover");
    assert_eq!(last.sweep, Some((5, 5)));
    assert_eq!(report.hosts.stale_hits, 0);
    assert!(held.iter().all(|n| !hits.contains(n)), "{held:?}: {hits:?}");
    for n in FILLS {
        assert!(hits.contains(&n), "object {n}: {hits:?}");
    }
}

/// The same history with a successor whose replay applies no exclusion, so that it serves both objects: the fleet
/// counts each as a stale hit, and the shard's history fails as an exclusion revived after the restart.
#[test]
fn control_a_successor_that_serves_the_objects_of_two_held_invalidates_past_their_removal_records_fails()
 {
    let Lost {
        report,
        held,
        hits,
        listed,
        ..
    } = lost_inside_the_outage(Some(DeltaReplayPlant::NoExclusion));
    assert!(held.iter().all(|n| hits.contains(n)), "{held:?}: {hits:?}");
    assert_eq!(report.hosts.stale_hits, 2);
    assert_eq!(hosts::expected(&report).rule(), Some(hosts::STALE_HIT));
    let revived = "a recovery-safe exclusion was revived after restart";
    assert_eq!(violated(listed).1, revived);
    assert_eq!(report.verdicts.retained.rule(), Some(revived));
}

/// The run of [`lost_behind`] with the first held object filled again at a later version behind its removal record, and
/// the run's first held object. The later INSERT is durable ahead of the loss, and the history joins it to the cut that
/// the shard record names, since loading that checkpoint replays the INSERT's block.
fn lost_behind_a_refill(plant: Option<DeltaReplayPlant>) -> (Lost, u8) {
    let lost = lost_behind(plant, |fleet, live, held| {
        let (n, version) = (held[0], 1);
        let label = readmitted::relabelled(n, version);
        let serving = live[LOST].as_mut().expect("the lost shard's tenure");
        let world = &mut fleet.cells[LOST].world;
        assert!(
            removal(world, serving.tenure, n).is_some(),
            "premise: the removal stands on the media"
        );
        assert!(
            readmitted::fill_as(world, serving, n, version, label),
            "premise: the refill published"
        );
        let named = world.checkpoint_named().expect("a named checkpoint");
        let cut = world.cuts.iter().find(|(of, _)| *of == named);
        let (_, cut) = *cut.expect("the named checkpoint's cut");
        let object = world.objects.iter().find(|object| object.n == n);
        let (_, unit) = object.and_then(|o| o.later).expect("the refill's unit");
        world.events.push(Event::Captured {
            n,
            label,
            units: (unit, unit),
            cut,
            version,
        });
    });
    let n = lost.held[0];
    (lost, n)
}

/// A held object filled again behind its removal record, with the later INSERT durable: the removal ends the entry that
/// the checkpoint lists and not the object's last one, so the object stays in the retained set. The successor restores
/// the later entry alone and serves its exact bytes, and the sweep counts six objects. It counts neither FILL of the lost
/// tenure, so the case asks what the recorded reads gave: the exact bytes of one label for every object but the two removed
/// ones, which missed.
#[test]
fn a_successor_that_serves_a_held_object_filled_again_behind_its_removal_record_passes() {
    let (lost, n) = lost_behind_a_refill(None);
    assert_eq!(lost.listed, Ok(()));
    let recoveries = &lost.report.shards[LOST].recoveries;
    assert_eq!(recoveries.last().expect("a takeover").sweep, Some((6, 6)));
    assert_eq!(lost.report.hosts.stale_hits, 0);
    assert!(lost.hits.contains(&n), "{n}: {:?}", lost.hits);
    let of_n = lost.restored.iter().filter(|(of, _)| *of == n);
    let refill = (n, readmitted::relabelled(n, 1));
    assert!(of_n.eq([&refill]), "{:?}", lost.restored);
    let gave = (1..=FILLS[1]).map(|m| match m {
        _ if m == n => (m, Some(refill.1.0), false),
        _ if m == BOOT_INVALIDATE || m == lost.held[1] => (m, None, true),
        _ => (m, Some(first(m).0), false),
    });
    assert!(gave.eq(lost.gave.iter().copied()), "{:?}", lost.gave);
}

/// The same history with a successor whose replay applies no INSERT, so that it drops the later entry: the sweep asks for
/// the object and is served five of six.
#[test]
fn control_a_successor_that_drops_a_held_object_filled_again_behind_its_removal_record_fails() {
    let (lost, n) = lost_behind_a_refill(Some(DeltaReplayPlant::DropInserts));
    lost.dropped(n);
    let short = Verdict::Fail(oracles::UNSERVED, "shard 6 served 5 of 6".into());
    assert_eq!(lost.report.verdicts.retained, short);
}

/// [`lost_behind`] over a damaged tail: ahead of the loss, each block of the lost tenure's suffix above its certified end
/// gets another payload's checksum, the two removal records' blocks among them. With `by_magic`, each decoder of a
/// suffix's block admits it by its magic alone from then on, the successor's among them.
fn lost_over_a_damaged_tail(by_magic: bool) -> Lost {
    let mut wrong = None;
    let lost = lost_behind(None, |fleet, live, held| {
        let tenure = live[LOST].as_ref().expect("the lost shard's tenure").tenure;
        let cell = &fleet.cells[LOST];
        let (world, record) = (&cell.world, cell.record_read());
        let whole = |n: &u8| removal(world, tenure, *n).is_some();
        assert!(held.iter().all(whole), "premise: both removals land whole");
        let suffix = record.ancestry.as_slice().last();
        let suffix = suffix.expect("the lost tenure's suffix");
        for lsn in suffix.certified..suffix.end {
            let (unit, block) = (block_unit(lsn), (world.shard, suffix.session, lsn));
            if let Some(damaged) = missummed(block, &world.unit(unit)) {
                world.land(unit, &damaged[..]);
            }
        }
        wrong = by_magic.then(admit_by_magic);
    });
    drop(wrong);
    lost
}

/// A successor whose decoder passes over a block's checksum applies the removal records of a damaged tail and drops two
/// objects that the checkpoint holds: the sweep asks for both and is served five of seven. A successor that reads the
/// checksum ends its replay at the damage, restores both objects and passes.
#[test]
fn control_a_successor_that_applies_the_removal_records_of_a_damaged_tail_fails() {
    let lost = lost_over_a_damaged_tail(true);
    let short = Verdict::Fail(oracles::UNSERVED, "shard 6 served 5 of 7".into());
    assert_eq!(lost.report.verdicts.retained, short);
    lost.held.iter().for_each(|&n| lost.dropped(n));
    let right = lost_over_a_damaged_tail(false);
    assert_eq!(right.report.verdicts.retained, Verdict::Pass);
    let recoveries = &right.report.shards[LOST].recoveries;
    assert_eq!(recoveries.last().expect("a takeover").sweep, Some((7, 7)));
    let served = |n: &u8| right.hits.contains(n);
    assert!(right.held.iter().all(served), "{:?}", right.hits);
}

/// What the lost tenure's journal holds behind the block with the first held object's whole removal record.
#[derive(Debug, Clone, Copy)]
enum Second {
    /// A valid pad, and the second object's whole removal record in the block behind it.
    BehindAPad,
    /// The second object's whole removal record, in a block that ends inside another record.
    AheadOfAPart,
    /// No block: the second object's removal was never written.
    Unwritten,
}

/// [`lost_and_settled`] over a journal that holds, above its certified end, the first held object's removal record whole
/// in a block of its own, then what `second` says, and no block more. [`removal`] reads the first record and gives `None`
/// for the second. With `stops`, the blocks behind the first are cleared once the lost tenure is settled, so the
/// successor's replay ends where that of a reader ends that takes such a block for the journal's end.
fn lost_over_two_removals(second: Second, stops: bool) -> Lost {
    let cleared = std::cell::RefCell::new(Vec::new());
    let ahead = |fleet: &mut Fleet<'_>, live: &mut Live<'_>, held: &[u8]| {
        let tenure = live[LOST].as_ref().expect("the lost shard's tenure").tenure;
        let cell = &fleet.cells[LOST];
        let (world, record) = (&cell.world, cell.record_read());
        let suffix = record.ancestry.as_slice().last();
        let suffix = suffix.expect("the lost tenure's suffix");
        let at = |lsn: u64| (world.shard, suffix.session, lsn);
        let removed = |n: u8| {
            let entry = (world.a.entries.iter()).find(|entry| entry.key == object_key(n));
            invalidation_of(entry.expect("a captured object"))
        };
        let mut read = whole_suffix_records((world.shard, suffix.session));
        let certified = (suffix.start..suffix.certified)
            .map(|lsn| read(lsn, &world.unit(block_unit(lsn))).expect("a certified block"));
        let seq: u64 = certified.map(|records| records.len() as u64).sum();
        let first = suffix.certified;
        let mut blocks = suffix_blocks(at(first), seq, &[removed(held[0])]);
        match second {
            Second::BehindAPad => {
                blocks.push(suffix_pad(at(first + 1)));
                blocks.extend(suffix_blocks(at(first + 2), seq + 1, &[removed(held[1])]));
            }
            Second::AheadOfAPart => {
                // The boot workload's removed object is removed again, as often as fills the block past its end.
                let again = std::iter::repeat_with(|| removed(BOOT_INVALIDATE)).take(100);
                let records: Vec<_> = [removed(held[1])].into_iter().chain(again).collect();
                let packed = suffix_blocks(at(first + 1), seq + 1, &records);
                assert_eq!(packed.len(), 2, "premise: a record runs across the end");
                blocks.extend(packed);
            }
            Second::Unwritten => {}
        }
        let units: Vec<u32> = (first..suffix.end).map(block_unit).collect();
        assert!(blocks.len() <= units.len(), "premise: the suffix has room");
        let none = Box::new([0; crate::storage::IO_UNIT]);
        for (&unit, block) in units
            .iter()
            .zip(blocks.iter().chain(std::iter::repeat(&none)))
        {
            world.land(unit, &block[..]);
        }
        let read = [held[0], held[1]].map(|n| removal(world, tenure, n).is_some());
        assert_eq!(
            read,
            [true, false],
            "premise: the read meets the first alone"
        );
        cleared.borrow_mut().extend_from_slice(&units[1..]);
    };
    lost_and_settled(None, ahead, |world| {
        for &unit in cleared.borrow().iter().filter(|_| stops) {
            world.land(unit, &[0; crate::storage::IO_UNIT]);
        }
    })
}

/// Two held INVALIDATEs of which the read of the journal meets the first one's record alone settle neither: the sweep asks
/// for both objects, and a successor that leaves out the first fails, whatever it makes of the second. So a successor
/// that ends its replay behind the first record and serves the second object is served six of seven, where a set that
/// asked for the second object alone would pass it with that hit.
///
/// The right successor fails as well, as it does where the fleet settles nothing by the media: it applies the second
/// record behind the pad or ahead of the part, leaves both objects out and is served five of seven. Where the second
/// removal was never written, the right successor is the one that serves the second object.
#[test]
fn control_a_successor_that_leaves_out_the_first_of_two_held_objects_alone_fails() {
    let rows = [
        (Second::BehindAPad, true, 6),
        (Second::BehindAPad, false, 5),
        (Second::AheadOfAPart, true, 6),
        (Second::AheadOfAPart, false, 5),
        (Second::Unwritten, false, 6),
    ];
    let judged = rows.map(|(second, stops, _)| {
        let lost = lost_over_two_removals(second, stops);
        let hits = [lost.held[0], lost.held[1]].map(|n| lost.hits.contains(&n));
        (hits, lost.report.verdicts.retained)
    });
    let due = rows.map(|(.., served)| {
        let short = format!("shard 6 served {served} of 7");
        (
            [false, served == 6],
            Verdict::Fail(oracles::UNSERVED, short),
        )
    });
    assert_eq!(judged, due, "{rows:?}");
}

/// Root 1 of [`serving_latency_on`].
#[test]
fn a_store_latency_of_the_serving_duties_defers_its_turns_and_acknowledges_inside_the_window() {
    serving_latency_on(1);
}

/// Under store latency on `root`, each request of every tenure's serving duties is charged [`LATENCY_ROUNDS`]
/// rounds, which the duties' next turn waits while the owner keeps serving. Every GET of an object a shard holds is
/// served, and each INVALIDATE is acknowledged inside the window, after an acknowledged commit of its page and at
/// least [`LATENCY_ROUNDS`] rounds after its hold; the deferred duty turns send fewer record views than one a period.
pub(super) fn serving_latency_on(root: u64) {
    let report = serving_cell(&Config::serving_latency(root));
    let window = window(&report);
    let healed = window.healed().expect("a heal");
    let serving = &report.degraded.serving;
    assert!(serving.deferred >= 1 && serving.charged >= LATENCY_ROUNDS);
    for held in &serving.holds {
        let acknowledged = held.acknowledged.expect("an acknowledged INVALIDATE");
        assert!(
            acknowledged.round >= held.held.round + LATENCY_ROUNDS,
            "{held:?}"
        );
        assert!(acknowledged.round < healed, "{held:?}");
        assert!(acknowledged.commits > held.held.commits, "{held:?}");
    }
    let (_, during) = window.during().expect("a closed fault span");
    let periods = FAULT_ROUNDS.div_ceil(oracles::VIEW_ROUNDS);
    for at in 0..report.shards.len() {
        let sent = sent_by(&during, duty_actor(at));
        let views = sent.iter().find(|(key, _)| matches!(key, Key::Shard(_)));
        let views = views.map_or(0, |(_, sent)| sent.reads);
        assert!((1..periods).contains(&views), "{sent:?}");
    }
}

/// Root 1 of [`serving_unknown_on`].
#[test]
fn an_unknown_page_write_is_not_adopted_and_its_invalidates_wait_for_an_acknowledged_write() {
    serving_unknown_on(1);
}

/// With unknown replies on `root`, every write of every tenure's serving duties times out with its commit. The first
/// coverage write of each held page commits during the window while its reply stays unknown, so the page's last
/// version carries both INVALIDATEs, yet the duties acknowledge neither through the window. After the heal the owner
/// reads the page again before it acknowledges, and one acknowledged write of the page releases both in the order
/// held: the outcome is not adopted from the page's later state.
pub(super) fn serving_unknown_on(root: u64) {
    let report = serving_cell(&Config::serving_unknown(root));
    let healed = window(&report).healed().expect("a heal");
    for held in &report.degraded.serving.holds {
        let heal = held.at_heal.expect("a heal mark");
        let acknowledged = held.acknowledged.expect("an acknowledged INVALIDATE");
        assert!(
            heal.commits > held.held.commits && heal.carries,
            "a commit with an unknown reply: {held:?}"
        );
        assert_eq!(
            (heal.acked, heal.unacked),
            (None, Some(heal.commits)),
            "the covering versions of the window took no acknowledged reply: {held:?}"
        );
        assert_eq!(heal.replied, held.held.replied, "{held:?}");
        assert!(
            acknowledged.reads > heal.reads,
            "a read of the page after the heal: {held:?}"
        );
        assert!(acknowledged.round >= healed, "{held:?}");
        assert_eq!(acknowledged.replied, heal.replied + 1, "{held:?}");
    }
}

/// A serving hit that reads its shard record through the duties' store during the outage fails the fault bound, and
/// one that reads it through the shared store fails the count at the double; three reads of the shard record in the
/// first recovery window fail the heal bound; writes that pass inside an unknown-reply window let the duties
/// acknowledge inside it, which fails its contract; and an outage that never heals leaves the held INVALIDATEs
/// unreleased.
#[test]
fn a_store_read_on_a_hit_a_heal_burst_an_acknowledged_reply_or_an_unhealed_outage_fails_its_owner_rule()
 {
    let at = hosts::DUTY_CELL as u32;
    let controls = [
        (
            Config::serving_outage(1),
            Plant::HitRead,
            at,
            "a faulted owner sent requests other than one record view and one coverage read and write a view period during its store fault",
        ),
        (
            Config::serving_outage(1),
            Plant::HitDirect,
            at,
            "the store double counted a request on a shard's records that no actor's reach passed, or that a faulted owner passed during its store outage",
        ),
        (
            Config::serving_outage(1),
            Plant::OwnerBurst,
            at,
            "a faulted owner sent more than one request of a record, or a request other than its record views and coverage requests, in the first recovery window",
        ),
        (
            Config::serving_unknown(1),
            Plant::AckUnknown,
            at,
            "an owner acknowledged an INVALIDATE while a store outage or unknown-reply window of its serving duties was open",
        ),
        (
            Config::serving_outage(1),
            Plant::Unhealed,
            0,
            "a held INVALIDATE was not acknowledged after the heal by one acknowledged commit of its coverage page within the release periods",
        ),
    ];
    for (config, plant, at, rule) in controls {
        let report = planted(config, plant, at);
        assert_eq!(judged(&report), Some(rule), "{}", report.summary());
        let holds = report.degraded.serving.holds.iter();
        let unreleased = holds.clone().all(|held| held.acknowledged.is_none());
        assert!(
            plant != Plant::Unhealed || unreleased,
            "held to the end of the run"
        );
    }
}

/// The owner-burst and acknowledged-reply plants at an index past the last cell plant nothing, as `Profile` states for
/// an indexed plant: each run completes with `planted` false on `root`.
pub(super) fn plants_past_the_last_cell_plant_nothing_on(root: u64) {
    let cells = Placing::SMALL.len() as u32;
    let runs = [
        (Config::serving_outage(root), Plant::OwnerBurst),
        (Config::serving_unknown(root), Plant::AckUnknown),
    ];
    for (config, plant) in runs {
        for at in [cells, u32::MAX] {
            let report = run(&config.hostile(plant, at)).expect("a run inside the limits");
            assert!(!report.planted, "{plant:?} at {at}");
        }
    }
}

/// A serving hit that reads its shard record through the duties' store on `root` fails the fault bound under latency
/// and under unknown replies too, where the duties' reach passes the read to the store.
pub(super) fn hit_read_controls_on(root: u64) {
    let at = hosts::DUTY_CELL as u32;
    for config in [Config::serving_latency(root), Config::serving_unknown(root)] {
        let report = planted(config, Plant::HitRead, at);
        assert_eq!(
            judged(&report),
            Some(oracles::OWNER_BOUND),
            "{}",
            report.summary()
        );
    }
}

/// A legal report, an alteration of it and the rule or witness the altered report reads.
type Case<'r> = (&'r Report, &'r dyn Fn(&mut Report), &'static str);

/// Reads and writes to add to an owner's counts of each key.
type Changes<'c> = &'c [(Key, i64, i64)];

/// Reads and writes owner 0 sends more on a key in a round of its store fault: the round, the key, the reads and
/// the writes.
type Added = (u64, Key, u64, u64);

/// The rounds of the store fault in which owner 0 sent a request on `key`, in order.
fn rounds_of(report: &Report, key: Key) -> Vec<u64> {
    let sent = report.degraded.serving.sent.iter();
    let of_key = sent.filter(|requested| (requested.actor, requested.key) == (duty_actor(0), key));
    of_key.map(|requested| requested.round).collect()
}

/// `report` with `more` added to owner 0's requests of the store fault, in the window's counts at the heal and
/// after it, which are cumulative, and in the requests by round; an outage stops each added request.
fn added(report: &Report, more: &[Added]) -> Report {
    edited(report, &|r: &mut Report| {
        let outage = r.degraded.windows[0].action == Action::Outage;
        let Close::Healed { counts, after, .. } = &mut r.degraded.windows[0].close else {
            panic!("a healed window");
        };
        for &(round, key, reads, writes) in more {
            let stopped = if outage { reads + writes } else { 0 };
            for snapshot in [Some(&mut *counts), after.as_mut()].into_iter().flatten() {
                let total = snapshot.entry((duty_actor(0), key)).or_default();
                total.reads += reads;
                total.writes += writes;
                total.stopped += stopped;
            }
            let requested = super::degraded::Requested {
                round,
                actor: duty_actor(0),
                key,
                sent: Sent {
                    reads,
                    writes,
                    stopped,
                },
            };
            r.degraded.serving.sent.push(requested);
        }
    })
}

fn edited(report: &Report, change: &dyn Fn(&mut Report)) -> Report {
    let mut report = report.clone();
    change(&mut report);
    report
}

fn acknowledged(report: &mut Report, at: usize) -> &mut Mark {
    let held = &mut report.degraded.serving.holds[at];
    held.acknowledged.as_mut().expect("an acknowledgment")
}

/// Each owner rule fails on a legal report altered to break it. Each clause of the fault bound fails alone: a read
/// of another key, one more shard-record read, one more volume-record read, one more record view than the view
/// periods, a record write, coverage reads and coverage writes above one a view period. Coverage writes up to one
/// for each hold of an unresolved write pass, and one more fails the rewrite rule under an outage and under unknown
/// replies. In the first recovery window a second shard-record read, a read of another key and a volume-record
/// write in place of its read each fail the heal bound. An acknowledgment whose covering versions took no
/// acknowledged reply of their own, or whose acknowledged covering version is the page's state at the hold, fails
/// the commit rule, and one whose acknowledged covering version is not the page's one commit after the heal fails
/// the release rule. The unjudged rule fails a store window with any of four scopes: a host's index, that index
/// and an owner's duty actor, every actor, and a duty actor past the last cell. It also fails a shard whose two
/// holds name one object, lie in key order or lie on two coverage pages. A GET of a held object that the log marks
/// as one of a served object, and that was served, fails the held-object rule, since the hold records class it.
/// The requests by round fail the fault bound when a round holds two views or the two reads of a view in two
/// rounds, when a view follows the view before it by fewer rounds than a view period, and when a coverage read or
/// write does so under an outage or unknown replies or shares a round with another under latency, each within the
/// totals; and rounds that do not sum to the window's counts fail the unjudged rule. A shard's FILL a round after
/// the firing, of a held object or of another new object than the phase's fails the unjudged rule, and coverage
/// writes of another page of the shard than the page of its holds fail the fault bound. An acknowledgment with
/// no place in the order fails the order rule, and a window of a store arm or of another latency charge than the
/// scenario's, a window over one cell's duties and a shard's counts below its counts at the firing fail the
/// unjudged rule.
#[test]
fn each_owner_rule_fails_on_its_altered_report() {
    use super::faults::Reach;
    let outage = passing(&Config::serving_outage(1));
    let latency = passing(&Config::serving_latency(1));
    let unknown = passing(&Config::serving_unknown(1));
    for report in [&outage, &latency, &unknown] {
        assert_eq!(judged(report), None);
        assert_eq!(unrun(report), None);
    }
    let withdrawn = crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn);
    let exit = |r: &mut Report| {
        let tenure = r.degraded.serving.holds[0].tenure;
        let records = super::ExitRecords {
            named: None,
            held_by_other: false,
            version: None,
            closed: (tenure.g, tenure.a),
            roll_due: false,
            fenced: None,
            withdrawal: None,
            lapse_verified: false,
        };
        r.duties.exits.push((1, tenure, withdrawn.clone(), records));
    };
    let swapped = |r: &mut Report| {
        let holds = &mut r.degraded.serving.holds;
        let (one, two) = (holds[0].released, holds[1].released);
        (holds[0].released, holds[1].released) = (two, one);
    };
    let unreplied = |r: &mut Report| {
        let replied = r.degraded.serving.holds[0].held.replied;
        acknowledged(r, 0).replied = replied;
    };
    let hit = |r: &mut Report| {
        let gets = r.degraded.serving.gets.iter_mut();
        let get = gets.into_iter().find(|get| !get.held).expect("a hit");
        get.served = Some(false);
    };
    let slow = |r: &mut Report| {
        let gets = r.degraded.serving.gets.iter_mut();
        let get = gets.into_iter().find(|get| !get.held).expect("a hit");
        get.settled = Some(get.round + SETTLE_ROUNDS + 1);
    };
    let served = |r: &mut Report| {
        let gets = r.degraded.serving.gets.iter_mut();
        let get = gets
            .into_iter()
            .find(|get| get.held)
            .expect("a GET of a held object");
        get.served = Some(true);
    };
    let counted = |r: &mut Report| {
        let count = &mut r.degraded.serving.store[0];
        count.closed = count.closed.map(|(counted, passed)| (counted + 1, passed));
    };
    let passed = |r: &mut Report| {
        let Close::Healed { counts, .. } = &mut r.degraded.windows[0].close else {
            panic!("a healed window");
        };
        let shard = Key::Shard(r.shards[0].placement.shard);
        counts.entry((duty_actor(0), shard)).or_default().reads += 1;
    };
    let late = |r: &mut Report| {
        acknowledged(r, 0).round += oracles::VIEW_ROUNDS * super::degraded::RELEASE_PERIODS;
    };
    let uncarried = |r: &mut Report| acknowledged(r, 0).carries = false;
    let uncommitted = |r: &mut Report| {
        let commits = r.degraded.serving.holds[0].held.commits;
        acknowledged(r, 0).commits = commits;
    };
    let swapped_last = |r: &mut Report| {
        let holds = &mut r.degraded.serving.holds;
        let last = holds.len() - 1;
        let (one, two) = (holds[last - 1].released, holds[last].released);
        (holds[last - 1].released, holds[last].released) = (two, one);
    };
    let refused = |r: &mut Report| {
        let gets = r.degraded.serving.gets.iter_mut();
        let get = gets
            .into_iter()
            .find(|get| get.held)
            .expect("a GET of a held object");
        get.missing = false;
    };
    // The reply and the covering bytes come from different writes: no covering version's own write was acknowledged.
    let unreceipted = |r: &mut Report| {
        let mark = acknowledged(r, 0);
        (mark.acked, mark.unacked) = (None, Some(mark.commits));
    };
    // The one acknowledged covering version is the page's state at the hold or before it.
    let stale = |r: &mut Report| {
        let commits = r.degraded.serving.holds[0].held.commits;
        acknowledged(r, 0).acked = Some(commits);
    };
    // The acknowledged covering version is one the window committed, not the page's one commit after the heal.
    let earlier = |r: &mut Report| {
        let mark = acknowledged(r, 0);
        mark.acked = Some(mark.commits - 1);
    };
    // A GET of a held object that the log marks as one of an object the shard serves, and that was served.
    let mislabeled = |r: &mut Report| {
        let gets = r.degraded.serving.gets.iter_mut();
        let get = gets
            .into_iter()
            .find(|get| get.held)
            .expect("a GET of a held object");
        (get.held, get.served, get.missing) = (false, Some(true), false);
    };
    // The shard's second hold names the object of its first.
    let twice = |r: &mut Report| {
        let holds = &mut r.degraded.serving.holds;
        holds[1].n = holds[0].n;
    };
    // The shard's two holds in key order: the lower key first.
    let key_order = |r: &mut Report| {
        let holds = &mut r.degraded.serving.holds;
        (holds[0].n, holds[1].n) = (holds[1].n, holds[0].n);
    };
    // The shard's second hold lies on another coverage page than its first.
    let apart = |r: &mut Report| {
        let Key::Page(shard, page) = r.degraded.serving.holds[1].page else {
            panic!("a coverage page");
        };
        r.degraded.serving.holds[1].page = Key::Page(shard, page + 1);
    };
    // The shard's second hold, and the GETs of its object, name a lower-key object of another coverage page, while
    // the hold keeps the first object's page.
    let off_page = |r: &mut Report| {
        let key = crate::storage::warm_sim::object_key;
        let (first, second) = {
            let holds = &r.degraded.serving.holds;
            (holds[0].clone(), holds[1].clone())
        };
        let mut histories = r.evidence.histories.iter();
        let (_, versions) = histories
            .find(|(of, _)| of.get() == first.shard)
            .expect("the shard's record");
        let other = (0..=u8::MAX).find(|n| {
            let elsewhere = versions.iter().all(|version| {
                let page = crate::storage::page_coverage::page_of(&key(*n), version.pages);
                Key::Page(version.shard, page) != first.page
            });
            *n != second.n && key(*n) < key(first.n) && elsewhere
        });
        let other = other.expect("a lower-key object of another page");
        let serving = &mut r.degraded.serving;
        serving.holds[1].n = other;
        let gets = serving.gets.iter_mut();
        gets.filter(|get| (get.shard, get.n) == (second.shard, second.n))
            .for_each(|get| get.n = other);
    };
    // Both holds of the shard stand under a tenure the shard never activated, and the second alone does.
    let foreign = |r: &mut Report| {
        let holds = r.degraded.serving.holds.iter_mut();
        holds.take(2).for_each(|hold| hold.tenure.a += 7);
    };
    let split = |r: &mut Report| r.degraded.serving.holds[1].tenure.a += 7;
    // The shard's FILL in the round after the firing, of an object the shard holds an INVALIDATE of, and of another
    // new object than the phase's.
    let late_fill = |r: &mut Report| r.degraded.serving.fills[0].round += 1;
    let held_fill = |r: &mut Report| {
        let serving = &mut r.degraded.serving;
        serving.fills[0].n = serving.holds[0].n;
    };
    let other_fill = |r: &mut Report| r.degraded.serving.fills[0].n += 1;
    // The first hold's acknowledgment has no place in the order of acknowledgments.
    let unplaced = |r: &mut Report| r.degraded.serving.holds[0].released = None;
    // The window carries another fault than the scenario scripts: a store arm, and a latency of another charge.
    let rearmed = |r: &mut Report| {
        let pass = crate::storage::store::sim::Arm::Pass;
        r.degraded.windows[0].action = Action::Store(pass);
    };
    let recharged = |r: &mut Report| {
        r.degraded.windows[0].action = Action::Latency(LATENCY_ROUNDS + 1);
    };
    // The window faults the serving duties of the first cell alone.
    let narrowed =
        |r: &mut Report| r.degraded.windows[0].reach = Reach::Listed(vec![duty_actor(0)]);
    // The shard's counts at the close lie below its counts at the firing, by the same amount.
    let regressed = |r: &mut Report| {
        let count = &mut r.degraded.serving.store[0];
        let (counted, passed) = count.fired;
        assert!(counted > 0 && passed > 0, "{count:?}");
        count.closed = Some((counted - 1, passed - 1));
    };
    // Owner 1 viewed no record during the outage: its stopped record reads leave the window's counts and the
    // rounds.
    let unviewed = |r: &mut Report| {
        let actor = duty_actor(1);
        let window = &mut r.degraded.windows[0];
        let fired = &window.at_fire;
        let Close::Healed { counts, after, .. } = &mut window.close else {
            panic!("a healed window");
        };
        let after = after.as_mut().expect("a closed first window");
        for ((of, key), sent) in counts.iter_mut() {
            if *of == actor && matches!(key, Key::Volume(_) | Key::Shard(_)) {
                let before = fired.get(&(*of, *key)).copied().unwrap_or_default();
                let read = sent.since(before);
                *sent = before;
                let later = after
                    .get_mut(&(*of, *key))
                    .expect("the record's later count");
                later.reads -= read.reads;
                later.stopped -= read.stopped;
            }
        }
        let sent = &mut r.degraded.serving.sent;
        sent.retain(|requested| requested.actor != actor || matches!(requested.key, Key::Page(..)));
    };
    // Both holds of one shard, and every count of their page, move to the shard's other coverage page.
    let repaged = |r: &mut Report| {
        let Key::Page(shard, page) = r.degraded.serving.holds[0].page else {
            panic!("a coverage page");
        };
        let (from, to) = (Key::Page(shard, page), Key::Page(shard, page ^ 1));
        let holds = r.degraded.serving.holds.iter_mut();
        holds
            .filter(|hold| hold.page == from)
            .for_each(|hold| hold.page = to);
        let super::faults::Window { at_fire, close, .. } = &mut r.degraded.windows[0];
        let Close::Healed { counts, after, .. } = close else {
            panic!("a healed window");
        };
        for map in [Some(at_fire), Some(counts), after.as_mut()]
            .into_iter()
            .flatten()
        {
            let rows: Vec<_> = (map.keys().filter(|(_, key)| *key == from).copied()).collect();
            for (actor, key) in rows {
                let moved = map.remove(&(actor, key)).expect("the page's count");
                let row = map.entry((actor, to)).or_default();
                row.reads += moved.reads;
                row.writes += moved.writes;
                row.stopped += moved.stopped;
            }
        }
        let sent = r.degraded.serving.sent.iter_mut();
        sent.filter(|requested| requested.key == from)
            .for_each(|requested| requested.key = to);
    };
    let cases: [Case<'_>; 47] = [
        (
            &outage,
            &foreign,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &split,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &off_page,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &latency,
            &|r| {
                let mark = acknowledged(r, 0);
                mark.acked = Some(mark.commits + 1);
            },
            oracles::OWNER_ACK_UNCOMMITTED,
        ),
        (
            &outage,
            &unviewed,
            "a faulted owner sent requests other than one record view and one coverage read and write a view period during its store fault",
        ),
        (
            &outage,
            &repaged,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &unplaced,
            "a shard's held INVALIDATEs were acknowledged out of the order they were held",
        ),
        (
            &outage,
            &rearmed,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &latency,
            &recharged,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &narrowed,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &regressed,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &late_fill,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &held_fill,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &other_fill,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &mislabeled,
            "a faulted owner served an object whose INVALIDATE it held during its store fault",
        ),
        (
            &outage,
            &twice,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &key_order,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &apart,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &refused,
            "a faulted owner served an object whose INVALIDATE it held during its store fault",
        ),
        (
            &outage,
            &|r| r.degraded.windows[0].reach = Reach::Listed(vec![0]),
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &|r| r.degraded.windows[0].reach = Reach::Listed(vec![0, duty_actor(0)]),
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &|r| r.degraded.windows[0].reach = Reach::Every,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &|r| r.degraded.windows[0].reach = Reach::Listed(vec![duty_actor(r.shards.len())]),
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &|r| r.degraded.serving.store[0].closed = None,
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &|r| {
                r.degraded.serving.holds.remove(0);
            },
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &|r| {
                r.degraded.serving.fills.clear();
            },
            "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads",
        ),
        (
            &outage,
            &exit,
            "a faulted owner's serving duties ended at an exit",
        ),
        (
            &outage,
            &served,
            "a faulted owner served an object whose INVALIDATE it held during its store fault",
        ),
        (
            &outage,
            &hit,
            "a faulted owner did not serve a GET of an object it holds with the object's exact bytes within the settle rounds",
        ),
        (
            &outage,
            &slow,
            "a faulted owner did not serve a GET of an object it holds with the object's exact bytes within the settle rounds",
        ),
        (
            &outage,
            &|r| r.degraded.serving.fills[0].published = false,
            "a faulted owner did not publish its FILL during its store fault",
        ),
        (
            &outage,
            &counted,
            "the store double counted a request on a shard's records that no actor's reach passed, or that a faulted owner passed during its store outage",
        ),
        (
            &outage,
            &passed,
            "the store double counted a request on a shard's records that no actor's reach passed, or that a faulted owner passed during its store outage",
        ),
        (
            &outage,
            &|r| acknowledged(r, 0).round = 0,
            "an owner acknowledged an INVALIDATE while a store outage or unknown-reply window of its serving duties was open",
        ),
        (
            &latency,
            &unreplied,
            "an owner acknowledged an INVALIDATE with no acknowledged commit of its coverage page after the hold that carries the entry",
        ),
        (
            &latency,
            &uncarried,
            "an owner acknowledged an INVALIDATE with no acknowledged commit of its coverage page after the hold that carries the entry",
        ),
        (
            &latency,
            &uncommitted,
            "an owner acknowledged an INVALIDATE with no acknowledged commit of its coverage page after the hold that carries the entry",
        ),
        (
            &latency,
            &unreceipted,
            "an owner acknowledged an INVALIDATE with no acknowledged commit of its coverage page after the hold that carries the entry",
        ),
        (
            &latency,
            &stale,
            "an owner acknowledged an INVALIDATE with no acknowledged commit of its coverage page after the hold that carries the entry",
        ),
        (
            &unknown,
            &earlier,
            "a held INVALIDATE was not acknowledged after the heal by one acknowledged commit of its coverage page within the release periods",
        ),
        (
            &unknown,
            &|r| acknowledged(r, 0).commits += 1,
            "a held INVALIDATE was not acknowledged after the heal by one acknowledged commit of its coverage page within the release periods",
        ),
        (
            &outage,
            &late,
            "a held INVALIDATE was not acknowledged after the heal by one acknowledged commit of its coverage page within the release periods",
        ),
        (
            &outage,
            &|r| r.degraded.serving.holds[0].acknowledged = None,
            "a held INVALIDATE was not acknowledged after the heal by one acknowledged commit of its coverage page within the release periods",
        ),
        (
            &outage,
            &swapped,
            "a shard's held INVALIDATEs were acknowledged out of the order they were held",
        ),
        (
            &outage,
            &swapped_last,
            "a shard's held INVALIDATEs were acknowledged out of the order they were held",
        ),
        (
            &outage,
            &|r| {
                let later = acknowledged(r, 1).round + 1;
                acknowledged(r, 0).round = later;
            },
            "a shard's held INVALIDATEs were acknowledged out of the order they were held",
        ),
        (
            &outage,
            &|r| r.degraded.windows[0].close = Close::Open,
            "a dependency-fault window lacks the counts its judgment reads",
        ),
    ];
    for (report, change, rule) in cases {
        assert_eq!(judged(&edited(report, change)), Some(rule), "{rule}");
    }
    let census = Key::Standbys(crate::failover::standbys::Zone(1));
    let shard = Key::Shard(outage.shards[0].placement.shard);
    let volume = Key::Volume(outage.shards[0].placement.volume);
    let page = outage.degraded.serving.holds[0].page;
    let during = "a faulted owner sent requests other than one record view and one coverage read and write a view period during its store fault";
    let rewrite = "a faulted owner sent more coverage writes during its store outage or unknown-reply window than one for each hold of an unresolved write";
    let healing = "a faulted owner sent more than one request of a record, or a request other than its record views and coverage requests, in the first recovery window";
    assert_eq!(
        (during, rewrite, healing),
        (
            oracles::OWNER_BOUND,
            oracles::OWNER_REWRITE,
            oracles::OWNER_HEAL_BOUND
        )
    );
    // Owner 0's counts with `changes` added to its reads and writes of each key: in the first recovery window when
    // `first`, and otherwise in the fault, where the outage stops each added request.
    let sent = |report: &Report, first: bool, changes: Changes<'_>| {
        let altered = edited(report, &|r: &mut Report| {
            let outage = r.degraded.windows[0].action == Action::Outage;
            let Close::Healed { counts, after, .. } = &mut r.degraded.windows[0].close else {
                panic!("a healed window");
            };
            // The snapshots are cumulative: a request of the fault counts at the heal and after it, and one of the
            // first recovery window after it alone.
            let after = after.as_mut().expect("a closed first window");
            let snapshots = match first {
                true => vec![after],
                false => vec![counts, after],
            };
            for counts in snapshots {
                for (key, reads, writes) in changes {
                    let sent = counts.entry((duty_actor(0), *key)).or_default();
                    sent.reads = sent.reads.checked_add_signed(*reads).expect("a count");
                    sent.writes = sent.writes.checked_add_signed(*writes).expect("a count");
                    if !first && outage {
                        let stopped = sent.stopped.checked_add_signed(reads + writes);
                        sent.stopped = stopped.expect("a count");
                    }
                }
            }
        });
        judged(&altered)
    };
    let periods = FAULT_ROUNDS.div_ceil(oracles::VIEW_ROUNDS) as i64;
    let holds = FAULT_ROUNDS.div_ceil(oracles::VIEW_ROUNDS + 1) as i64;
    let bounds: [(Changes<'_>, &str); 7] = [
        (&[(census, 1, 0)], during),
        (&[(shard, 1, 0)], during),
        (&[(volume, 1, 0)], during),
        (&[(volume, 1, 0), (shard, 1, 0)], during),
        (&[(shard, 0, 1)], during),
        (&[(page, FAULT_ROUNDS as i64, 0)], during),
        (&[(page, 0, periods)], during),
    ];
    for (changes, rule) in bounds {
        assert_eq!(sent(&outage, false, changes), Some(rule), "{changes:?}");
    }
    for report in [&outage, &unknown] {
        let (_, counted) = window(report).during().expect("a closed fault span");
        let pages = sent_by(&counted, duty_actor(0)).into_iter();
        let written: u64 = pages
            .filter(|(key, _)| *key == page)
            .map(|(_, sent)| sent.writes)
            .sum();
        let spare = holds - written as i64;
        assert!(
            written >= 1 && spare >= 0,
            "{written} writes of {holds} holds"
        );
        // Each added write goes out one view period after a write of the legal run, which the next one follows by
        // two view periods or more, so the added writes keep the spacing the rounds are judged by.
        let rounds = rounds_of(report, page);
        let apart = rounds
            .windows(2)
            .filter(|pair| pair[1] - pair[0] >= 2 * oracles::VIEW_ROUNDS);
        let free: Vec<Added> = apart
            .map(|pair| (pair[0] + oracles::VIEW_ROUNDS, page, 0, 1))
            .collect();
        let spare = spare as usize;
        assert!(free.len() > spare, "{rounds:?}");
        assert_eq!(judged(&added(report, &free[..spare])), None);
        assert_eq!(
            judged(&added(report, &free[..spare + 1])),
            Some(rewrite),
            "one coverage write more than the holds"
        );
    }
    // The requests by round. Under latency the totals leave room below one a view period: a second view in the
    // round of a view, a volume-record read and a shard-record read in two rounds with no view, and a second
    // coverage write in the round of one each stay within the totals and fail by their round.
    let view = rounds_of(&latency, shard)[0];
    let write = rounds_of(&latency, page)[0];
    let bursts: [&[Added]; 3] = [
        &[(view, volume, 1, 0), (view, shard, 1, 0)],
        &[(view + 1, volume, 1, 0), (view + 2, shard, 1, 0)],
        &[(write, page, 0, 1)],
    ];
    for burst in bursts {
        assert_eq!(judged(&added(&latency, burst)), Some(during), "{burst:?}");
    }
    // With the totals unchanged: a view one round nearer the view before it, a view whose volume-record read goes
    // out a round after its shard-record read, and under an outage a coverage write fewer than a view period after
    // the write before it.
    let views = rounds_of(&outage, shard);
    let writes = rounds_of(&outage, page);
    assert_eq!(views[1] - views[0], oracles::VIEW_ROUNDS);
    let moves: [(&[Key], u64, u64); 3] = [
        (&[volume, shard], views[1], views[1] - 1),
        (&[volume], views[1], views[1] + 1),
        (&[page], writes[1], writes[0] + oracles::VIEW_ROUNDS - 1),
    ];
    for (keys, from, to) in moves {
        let moved = edited(&outage, &|r: &mut Report| {
            let sent = r.degraded.serving.sent.iter_mut();
            sent.filter(|requested| requested.actor == duty_actor(0))
                .filter(|requested| requested.round == from && keys.contains(&requested.key))
                .for_each(|requested| requested.round = to);
        });
        assert_eq!(judged(&moved), Some(during), "{keys:?} from {from} to {to}");
    }
    // Owner 0's coverage writes of the outage go to another page of its shard than the page of its holds, in the
    // window's counts and in the rounds.
    let Key::Page(of_shard, held_page) = page else {
        panic!("a coverage page");
    };
    let other = Key::Page(of_shard, held_page + 1);
    let elsewhere = edited(&outage, &|r: &mut Report| {
        let window = &mut r.degraded.windows[0];
        let at_fire = |key: Key| window.at_fire.get(&(duty_actor(0), key)).copied();
        let (before, mut moved) = (
            at_fire(page).unwrap_or_default(),
            at_fire(other).unwrap_or_default(),
        );
        let Close::Healed { counts, after, .. } = &mut window.close else {
            panic!("a healed window");
        };
        let written = counts
            .insert((duty_actor(0), page), before)
            .expect("coverage writes");
        let written = written.since(before);
        moved.writes += written.writes;
        moved.stopped += written.stopped;
        counts.insert((duty_actor(0), other), moved);
        // The counts one view period after the heal keep the first recovery window's own requests.
        let after = after.as_mut().expect("a closed first window");
        let later = after
            .get_mut(&(duty_actor(0), page))
            .expect("coverage writes");
        later.writes -= written.writes;
        later.stopped -= written.stopped;
        after.insert((duty_actor(0), other), moved);
        let sent = r.degraded.serving.sent.iter_mut();
        sent.filter(|requested| (requested.actor, requested.key) == (duty_actor(0), page))
            .for_each(|requested| requested.key = other);
    });
    assert_eq!(judged(&elsewhere), Some(during), "writes of another page");
    // Two coverage reads under unknown replies: a view period apart they pass, and a round nearer they fail.
    let fired = window(&unknown).fired;
    let reads = |gap: u64| [(fired + 1, page, 1, 0), (fired + 1 + gap, page, 1, 0)];
    let spaced = added(&unknown, &reads(oracles::VIEW_ROUNDS));
    assert_eq!(judged(&spaced), None);
    let near = added(&unknown, &reads(oracles::VIEW_ROUNDS - 1));
    assert_eq!(judged(&near), Some(during));
    // Rounds whose requests do not sum to the window's counts: one round's requests removed, and no round logged.
    let unjudged = "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads";
    let unlogged = edited(&outage, &|r: &mut Report| {
        let sent = &mut r.degraded.serving.sent;
        let at = sent
            .iter()
            .position(|requested| requested.actor == duty_actor(0));
        sent.remove(at.expect("a logged request"));
    });
    assert_eq!(judged(&unlogged), Some(unjudged));
    let unsampled = edited(&outage, &|r: &mut Report| r.degraded.serving.sent.clear());
    assert_eq!(judged(&unsampled), Some(unjudged));
    let recovering: [Changes<'_>; 3] = [&[(shard, 1, 0)], &[(census, 1, 0)], &[(volume, -1, 1)]];
    for changes in recovering {
        assert_eq!(sent(&outage, true, changes), Some(healing), "{changes:?}");
    }
}

/// Each witness of the serving cells reads `Unrun` when its event is removed from a legal report: the unknown
/// commit when its reply was acknowledged, its page version lacks the entry, every covering version of the window
/// took an acknowledged reply or the page covered the entry at the hold, and the latency acknowledgment when
/// it falls sooner than the charge after its hold or at the heal.
/// The held-object witness needs a missed GET for each of a shard's two held objects, so it reads `Unrun` when a
/// shard's held GETs all request one object. The hit witness needs, for each faulted shard, a served GET of an
/// object it serves that went out inside the window, under an outage, latency and unknown replies alike, and the
/// unknown commit one for every held INVALIDATE, so one page with no unknown commit reads `Unrun`. The latency
/// witness needs a deferred duty turn of every owner, and under an outage every owner needs a stopped write of its
/// held page. The witnesses read a GET as sent inside the window by its round, so GETs that went out after the
/// heal count for none of them, whatever their own mark says.
#[test]
fn each_serving_witness_reads_unrun_without_its_event() {
    let outage = passing(&Config::serving_outage(1));
    let latency = passing(&Config::serving_latency(1));
    let unknown = passing(&Config::serving_unknown(1));
    // Every GET of a held object went out after the heal, each still marked as sent inside the window.
    let unheld = |r: &mut Report| {
        let healed = r.degraded.windows[0].healed().expect("a heal");
        let gets = r.degraded.serving.gets.iter_mut();
        for get in gets.filter(|get| get.held) {
            (get.round, get.settled) = (healed + 1, Some(healed + 1));
        }
    };
    let first_only = |r: &mut Report| {
        let serving = &mut r.degraded.serving;
        for get in serving.gets.iter_mut().filter(|get| get.held) {
            let mut holds = serving.holds.iter();
            let first = holds.find(|held| held.shard == get.shard);
            get.n = first.expect("a hold of the shard").n;
        }
    };
    let unmarked = |r: &mut Report| {
        let holds = r.degraded.serving.holds.iter_mut();
        holds.for_each(|held| held.held.commits = held.at_heal.expect("a heal mark").commits);
    };
    let unread = |r: &mut Report| {
        let holds = r.degraded.serving.holds.iter_mut();
        holds.for_each(|held| held.acknowledged.as_mut().expect("an acknowledgment").reads = 0);
    };
    let quiet = |r: &mut Report| {
        let Close::Healed { counts, after, .. } = &mut r.degraded.windows[0].close else {
            panic!("a healed window");
        };
        *after = Some(counts.clone());
    };
    // Each page's first commit of the window takes an acknowledged reply, and the release after the heal a second.
    let replied = |r: &mut Report| {
        for held in &mut r.degraded.serving.holds {
            held.at_heal.as_mut().expect("a heal mark").replied += 1;
            held.acknowledged
                .as_mut()
                .expect("an acknowledgment")
                .replied += 1;
        }
    };
    let uncarried = |r: &mut Report| {
        let holds = r.degraded.serving.holds.iter_mut();
        holds.for_each(|held| held.at_heal.as_mut().expect("a heal mark").carries = false);
    };
    // Each of the two moves both holds of the shard, so their acknowledgments keep the holds' order.
    let prompt = |r: &mut Report| {
        let round = r.degraded.serving.holds[0].held.round + LATENCY_ROUNDS - 1;
        for at in [0, 1] {
            acknowledged(r, at).round = round;
        }
    };
    let after_heal = |r: &mut Report| {
        let healed = r.degraded.windows[0].healed().expect("a heal");
        for at in [0, 1] {
            acknowledged(r, at).round = healed;
        }
    };
    // Every covering version of the window is among the acknowledged ones.
    let receipted = |r: &mut Report| {
        for held in &mut r.degraded.serving.holds {
            let heal = held.at_heal.as_mut().expect("a heal mark");
            (heal.acked, heal.unacked) = (heal.unacked, None);
        }
    };
    // The page covered the entry at the hold already.
    let covered = |r: &mut Report| {
        let holds = r.degraded.serving.holds.iter_mut();
        holds.for_each(|held| held.held.carries = true);
    };
    // Shard 1's page alone shows a commit of the window with an unknown reply: every other page takes its one
    // commit after the heal, acknowledged.
    let one_page = |r: &mut Report| {
        let first = r.degraded.serving.holds[0].shard;
        let holds = r.degraded.serving.holds.iter_mut();
        for held in holds.filter(|held| held.shard != first) {
            let commits = held.held.commits;
            let heal = held.at_heal.as_mut().expect("a heal mark");
            (heal.commits, heal.carries, heal.unacked) = (commits, false, None);
            let replied = heal.replied;
            let mark = held.acknowledged.as_mut().expect("an acknowledgment");
            (mark.commits, mark.replied, mark.acked) =
                (commits + 1, replied + 1, Some(commits + 1));
        }
    };
    // One shard has no GET of an object it serves that went out inside the window; its GETs of held objects and
    // its hits after the heal stay, as do the other shards' hits.
    let unoffered = |r: &mut Report| {
        let shard = r.shards[1].placement.shard.get();
        let gets = &mut r.degraded.serving.gets;
        gets.retain(|get| get.shard != shard || get.held || !get.inside);
    };
    // Owner 0's duties alone deferred a turn.
    let one_deferred = |r: &mut Report| {
        let deferrals = &mut r.degraded.serving.deferrals;
        deferrals.retain(|actor, _| *actor == duty_actor(0));
    };
    // Owner 1 sent no coverage write during the outage: its writes leave the window's counts and the rounds.
    let unwritten = |r: &mut Report| {
        let actor = duty_actor(1);
        let window = &mut r.degraded.windows[0];
        let fired = &window.at_fire;
        let Close::Healed { counts, after, .. } = &mut window.close else {
            panic!("a healed window");
        };
        let after = after.as_mut().expect("a closed first window");
        for ((of, key), sent) in counts.iter_mut() {
            if *of == actor && matches!(key, Key::Page(..)) {
                let before = fired.get(&(*of, *key)).copied().unwrap_or_default();
                let written = sent.since(before);
                *sent = before;
                // The counts one view period after the heal keep the first recovery window's own requests.
                let later = after.get_mut(&(*of, *key)).expect("the page's later count");
                later.writes -= written.writes;
                later.stopped -= written.stopped;
            }
        }
        let sent = &mut r.degraded.serving.sent;
        sent.retain(|requested| {
            requested.actor != actor || !matches!(requested.key, Key::Page(..))
        });
    };
    // One shard's GETs of objects it serves all went out after the heal, each still marked as sent inside the
    // window.
    let after_window = |r: &mut Report| {
        let healed = r.degraded.windows[0].healed().expect("a heal");
        let shard = r.shards[1].placement.shard.get();
        let gets = r.degraded.serving.gets.iter_mut();
        for get in gets.filter(|get| get.shard == shard && !get.held && get.inside) {
            (get.round, get.settled) = (healed + 1, Some(healed + 1));
        }
    };
    // No GET of an object a shard serves went out before the heal, and those sent after it carry the mark of the
    // window.
    let marked = |r: &mut Report| {
        let healed = r.degraded.windows[0].healed().expect("a heal");
        let gets = &mut r.degraded.serving.gets;
        gets.retain(|get| get.held || get.round >= healed);
        gets.iter_mut().for_each(|get| get.inside = true);
    };
    let witnesses: [Case<'_>; 23] = [
        (
            &latency,
            &|r| (r.degraded.serving.charged, r.degraded.serving.deferred) = (0, 0),
            hosts::LATENCY_ACK,
        ),
        (&outage, &marked, hosts::HIT_DURING_OUTAGE),
        (&outage, &after_window, hosts::HIT_DURING_OUTAGE),
        (&latency, &after_window, hosts::HIT_DURING_FAULT),
        (&unknown, &after_window, hosts::HIT_DURING_FAULT),
        (&latency, &one_deferred, hosts::LATENCY_ACK),
        (&outage, &unwritten, hosts::HELD_PAGE_STOPPED),
        (&outage, &unoffered, hosts::HIT_DURING_OUTAGE),
        (&latency, &unoffered, hosts::HIT_DURING_FAULT),
        (&unknown, &unoffered, hosts::HIT_DURING_FAULT),
        (&unknown, &one_page, hosts::UNKNOWN_COMMIT),
        (&outage, &unheld, hosts::HELD_MISSED),
        (&outage, &first_only, hosts::HELD_MISSED),
        (&unknown, &unmarked, hosts::UNKNOWN_COMMIT),
        (&unknown, &replied, hosts::UNKNOWN_COMMIT),
        (&unknown, &uncarried, hosts::UNKNOWN_COMMIT),
        (&unknown, &receipted, hosts::UNKNOWN_COMMIT),
        (&unknown, &covered, hosts::UNKNOWN_COMMIT),
        (&unknown, &unread, hosts::UNKNOWN_REREAD),
        (
            &latency,
            &|r| r.degraded.serving.deferrals.clear(),
            hosts::LATENCY_ACK,
        ),
        (&latency, &prompt, hosts::LATENCY_ACK),
        (&latency, &after_heal, hosts::LATENCY_ACK),
        (&outage, &quiet, hosts::FIRST_OWNER_REQUEST),
    ];
    for (report, change, witness) in witnesses {
        let altered = edited(report, change);
        assert_eq!(
            hosts::expected(&altered),
            Verdict::Unrun(witness),
            "{witness}"
        );
    }
}

/// An unknown-reply window is a legal store arm, reaches every actor with an empty scope, and its first recovery
/// window lasts one record view period when it faults serving duties alone and one reconciler tick otherwise.
#[test]
fn an_unknown_reply_window_is_a_legal_store_arm_with_an_owner_recovery_of_one_view_period() {
    use super::faults::{Episode, Faults, Kind, RECOVERY_ROUNDS, Reach, Trigger};
    let episode = |scope: Vec<usize>| Episode {
        trigger: Trigger::AtTime(0),
        scope,
        action: Action::Unknown { commit: true },
        heal: Some(4),
    };
    assert_eq!(Kind::of(&episode(vec![1])), Kind::StoreArm);
    let owner = duty_actor(2);
    let script = vec![
        episode(vec![owner as usize]),
        episode(Vec::new()),
        episode(vec![owner as usize, 6]),
    ];
    let mut faults = Faults::new(script, 6);
    assert!(faults.step(0, |_| true).is_empty());
    let [owned, every, mixed] = faults.windows.as_slice() else {
        panic!("three windows");
    };
    assert_eq!(owned.reach, Reach::Listed(vec![owner]));
    assert_eq!(owned.recovery(), OWNER_RECOVERY_ROUNDS);
    assert_eq!(
        (&every.reach, every.recovery()),
        (&Reach::Every, RECOVERY_ROUNDS)
    );
    assert_eq!(
        mixed.recovery(),
        RECOVERY_ROUNDS,
        "a scope with a reconciler"
    );
    faults.round(4);
    assert!(
        faults
            .windows
            .iter()
            .all(|window| window.healed() == Some(4))
    );
}

/// The coverage mark reads the stored page: a version covers a held entry when it carries the holding tenure's fence
/// and holds an entry of the key whose interval contains the held one, or is saturated under that fence. The held
/// key over a disjoint interval, another key over the held interval, the held entry or a saturated page under
/// another tenure's fence, and bytes that decode to no page cover nothing. Over a page's versions the mark names the
/// last covering version whose own write returned an acknowledged commit and the last one whose write did not: a
/// first write acknowledged with no entry and a second that carries the entry with an unknown reply give no
/// acknowledged covering version, and the same versions with the second write acknowledged give the second.
#[test]
fn the_coverage_mark_reads_the_stored_interval_the_fence_and_the_write_each_reply_acknowledged() {
    use super::degraded::{carried, covers, fence_of};
    use crate::failover::records::{CoveragePage, Record};
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Entry, Interval, encode_entries};
    use crate::storage::store::{Item, Version};
    let key = crate::storage::warm_sim::object_key;
    let over =
        |low, high| Interval::new(CacheVersion(low), CacheVersion(high)).expect("an interval");
    let held: Entry = (key(2), over(0, 0));
    let tenure = Tenure { g: 1, a: 4 };
    let fence = fence_of(tenure);
    let later = fence_of(Tenure { g: 1, a: 6 });
    assert_ne!(fence, later);
    let page = |fence: u64, saturated: bool, entries: &[Entry]| {
        let page = CoveragePage {
            fence,
            saturated,
            entries: encode_entries(entries),
            ..CoveragePage::default()
        };
        page.encode()
    };
    assert!(covers(&page(fence, false, &[held]), fence, &held));
    assert!(covers(
        &page(fence, false, &[(key(3), over(0, 0)), (key(2), over(0, 3))]),
        fence,
        &held
    ));
    assert!(covers(&page(fence, true, &[]), fence, &held));
    assert!(!covers(
        &page(fence, false, &[(key(2), over(1, 1))]),
        fence,
        &held
    ));
    assert!(!covers(
        &page(fence, false, &[(key(3), over(0, 0))]),
        fence,
        &held
    ));
    assert!(!covers(&page(fence, false, &[]), fence, &held));
    assert!(!covers(&page(later, false, &[held]), fence, &held));
    assert!(!covers(&page(later, true, &[]), fence, &held));
    assert!(!covers(&[1, 2, 3], fence, &held));
    let wide: Entry = (key(2), over(0, 3));
    assert!(!covers(&page(fence, false, &[held]), fence, &wide));
    let versions = |values: &[Vec<u8>]| {
        let mut version = Version::FIRST;
        let mut items = Vec::new();
        for value in values {
            items.push(Item {
                version,
                value: value.clone(),
            });
            version = version.next().expect("a next version");
        }
        items
    };
    let (empty, carrying) = (page(fence, false, &[]), page(fence, false, &[held]));
    let two = versions(&[empty.clone(), carrying.clone()]);
    assert_eq!(carried(&two, &[1], fence, &held), (true, None, Some(2)));
    assert_eq!(carried(&two, &[1, 2], fence, &held), (true, Some(2), None));
    assert_eq!(carried(&two, &[], fence, &held), (true, None, Some(2)));
    let shifted = versions(&[empty.clone(), page(fence, false, &[(key(2), over(1, 1))])]);
    assert_eq!(
        carried(&shifted, &[1, 2], fence, &held),
        (false, None, None)
    );
    let fenced = versions(&[empty.clone(), page(later, false, &[held])]);
    assert_eq!(carried(&fenced, &[1, 2], fence, &held), (false, None, None));
    let succeeded = versions(&[carrying.clone(), carrying, page(later, false, &[held])]);
    assert_eq!(
        carried(&succeeded, &[2, 3], fence, &held),
        (false, Some(2), Some(1))
    );
    assert_eq!(carried(&[], &[], fence, &held), (false, None, None));
}

/// A duty acknowledgment answers a held INVALIDATE by its whole entry: the held key over the held interval, under
/// the hold's shard and tenure. The held key over another interval, another key, another tenure and another shard
/// answer none.
#[test]
fn a_duty_acknowledgment_answers_a_hold_by_its_key_its_interval_its_shard_and_its_tenure() {
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::Interval;
    let report = passing(&Config::serving_latency(1));
    let held = &report.degraded.serving.holds[0];
    let own = held.entry();
    let at = (held.shard, held.tenure);
    assert!(held.answers(at, &own));
    let above = Interval::new(CacheVersion(1), CacheVersion(1)).expect("an interval");
    assert_ne!(above, own.1);
    assert!(!held.answers(at, &(own.0, above)));
    let wide = Interval::new(CacheVersion(0), CacheVersion(1)).expect("an interval");
    assert!(!held.answers(at, &(own.0, wide)));
    let other = crate::storage::warm_sim::object_key(held.n + 1);
    assert!(!held.answers(at, &(other, own.1)));
    let next = Tenure {
        a: held.tenure.a + 2,
        ..held.tenure
    };
    assert!(!held.answers((held.shard, next), &own));
    assert!(!held.answers((held.shard + 1, held.tenure), &own));
}

/// The first-owner-request witness counts a read or a write of the owner in its first recovery window: with owner
/// 0's first window holding only a stopped count on one key, with no read or write, the witness is unreached. Such
/// a row holds more stopped requests than requests, so the judgment fails the report by the uncounted rule ahead
/// of the witness.
#[test]
fn a_first_owner_request_is_a_read_or_a_write_and_not_a_stopped_count_alone() {
    let outage = passing(&Config::serving_outage(1));
    let stopped_only = edited(&outage, &|r: &mut Report| {
        let Close::Healed { counts, after, .. } = &mut r.degraded.windows[0].close else {
            panic!("a healed window");
        };
        let after = after.as_mut().expect("a closed first window");
        let actor = duty_actor(0);
        let keys: Vec<_> = (after.keys())
            .filter(|(of, _)| *of == actor)
            .copied()
            .collect();
        for key in &keys {
            after.insert(*key, counts.get(key).copied().unwrap_or_default());
        }
        after.get_mut(&keys[0]).expect("a key of owner 0").stopped += 1;
    });
    assert_eq!(judged(&stopped_only), Some(oracles::UNCOUNTED));
    let witnesses = oracles::serving_witnesses(&stopped_only);
    assert!(witnesses.contains(&(false, hosts::FIRST_OWNER_REQUEST)));
    let unreached = witnesses.iter().filter(|(reached, _)| !reached);
    assert_eq!(unreached.count(), 1, "{witnesses:?}");
}

/// The release judgment reads a mark at the top of its range as a refusal: a hold whose commit count at the hold is
/// `usize::MAX` fails the commit rule, and a mark at the heal whose reply count or commit count is `usize::MAX`
/// fails the release rule, each with no arithmetic overflow.
#[test]
fn a_maximal_hold_or_heal_mark_fails_its_release_rule() {
    let unknown = passing(&Config::serving_unknown(1));
    let held = edited(&unknown, &|r| {
        r.degraded.serving.holds[0].held.commits = usize::MAX
    });
    assert_eq!(judged(&held), Some(oracles::OWNER_ACK_UNCOMMITTED));
    let heal = |r: &mut Report| {
        *r.degraded.serving.holds[0]
            .at_heal
            .as_mut()
            .expect("a heal mark")
    };
    let replied = edited(&unknown, &|r| {
        let mut mark = heal(r);
        mark.replied = usize::MAX;
        r.degraded.serving.holds[0].at_heal = Some(mark);
    });
    assert_eq!(judged(&replied), Some(oracles::OWNER_UNRELEASED));
    let committed = edited(&unknown, &|r| {
        let mut mark = heal(r);
        mark.commits = usize::MAX;
        r.degraded.serving.holds[0].at_heal = Some(mark);
    });
    assert_eq!(judged(&committed), Some(oracles::OWNER_UNRELEASED));
}

/// A shard's two holds stand in the round its window fired: both holds moved three rounds later fail the unjudged
/// rule.
#[test]
fn the_paired_holds_stand_in_the_round_the_window_fired() {
    let outage = passing(&Config::serving_outage(1));
    let later = edited(&outage, &|r| {
        let holds = r.degraded.serving.holds.iter_mut();
        holds.for_each(|hold| hold.held.round += 3);
    });
    assert_eq!(judged(&later), Some(oracles::OWNER_UNJUDGED));
}

/// A hold's mark at the heal stands in the round its window healed, where the fleet takes it. Under an outage and
/// under unknown replies, every heal mark moved to round 0, and every heal mark moved one round past its hold's
/// acknowledgment, each with its counts kept, fail the release rule; and the unknown-reply report so altered reads
/// the unknown-commit witness and the re-read witness unreached.
#[test]
fn a_heal_mark_of_another_round_than_the_heal_fails_the_release_rule_and_reaches_no_unknown_witness()
 {
    for (config, unknown) in [
        (Config::serving_outage(1), false),
        (Config::serving_unknown(1), true),
    ] {
        let live = passing(&config);
        let healed = window(&live).healed().expect("a heal");
        let marks = (live.degraded.serving.holds.iter()).map(|hold| hold.at_heal);
        let rounds: Vec<_> = marks.map(|heal| heal.map(|heal| heal.round)).collect();
        assert!(!rounds.is_empty() && rounds.iter().all(|round| *round == Some(healed)));
        let first = edited(&live, &|r| {
            for hold in &mut r.degraded.serving.holds {
                hold.at_heal.as_mut().expect("a heal mark").round = 0;
            }
        });
        let late = edited(&live, &|r| {
            for hold in &mut r.degraded.serving.holds {
                let acknowledged = hold.acknowledged.expect("an acknowledgment").round;
                hold.at_heal.as_mut().expect("a heal mark").round = acknowledged + 1;
            }
        });
        for (altered, case) in [(&first, "round 0"), (&late, "past the acknowledgment")] {
            let released = judged(altered);
            assert_eq!(released, Some(oracles::OWNER_UNRELEASED), "{case}");
            if unknown {
                let witnesses = oracles::serving_witnesses(altered);
                assert!(
                    witnesses.contains(&(false, hosts::UNKNOWN_COMMIT)),
                    "{case}"
                );
                assert!(
                    witnesses.contains(&(false, hosts::UNKNOWN_REREAD)),
                    "{case}"
                );
            }
        }
        if unknown {
            let witnesses = oracles::serving_witnesses(&live);
            assert!(witnesses.contains(&(true, hosts::UNKNOWN_COMMIT)));
            assert!(witnesses.contains(&(true, hosts::UNKNOWN_REREAD)));
        }
    }
}

/// The release bound is read at the top of the round range. Under an outage and under unknown replies, with every
/// hold acknowledged at `u64::MAX`, the last round a report can hold, the release rule passes a window healed one
/// round before and one healed one round less than [`RELEASE_PERIODS`](super::degraded::RELEASE_PERIODS) view
/// periods before, with no sum past that round, and fails one healed exactly those periods before.
#[test]
fn the_release_rule_holds_at_the_last_rounds_a_report_can_hold() {
    let bound = super::degraded::RELEASE_PERIODS * oracles::VIEW_ROUNDS;
    for config in [Config::serving_outage(1), Config::serving_unknown(1)] {
        let live = passing(&config);
        let shards = live.shards.iter().map(|cell| cell.placement.shard.get());
        let shards: BTreeSet<u32> = shards.collect();
        let released = |before: u64| {
            let healed = u64::MAX - before;
            let top = edited(&live, &|r| {
                let Close::Healed { round, .. } = &mut r.degraded.windows[0].close else {
                    panic!("a healed window");
                };
                *round = healed;
                for hold in &mut r.degraded.serving.holds {
                    hold.at_heal.as_mut().expect("a heal mark").round = healed;
                    hold.acknowledged.as_mut().expect("an acknowledgment").round = u64::MAX;
                }
            });
            let failed = oracles::owner_release(window(&top), &top, &shards, "the last rounds");
            failed.and_then(|verdict| verdict.rule())
        };
        assert_eq!(released(1), None, "{config:?}");
        assert_eq!(released(bound - 1), None, "{config:?}");
        assert_eq!(
            released(bound),
            Some(oracles::OWNER_UNRELEASED),
            "{config:?}"
        );
    }
}

/// A GET that settled in a round before it went out has no timely settlement: a served GET of an object its shard
/// serves, settled the round before it was sent, fails the missed rule.
#[test]
fn a_get_settled_before_it_went_out_fails_the_missed_rule() {
    let outage = passing(&Config::serving_outage(1));
    let early = edited(&outage, &|r| {
        let mut gets = r.degraded.serving.gets.iter_mut();
        let get = gets.find(|get| !get.held && get.round > 0);
        let get = get.expect("a GET of a served object after round 0");
        get.settled = Some(get.round - 1);
    });
    assert_eq!(judged(&early), Some(oracles::OWNER_MISSED));
}

/// The unknown commit lies among the page's commits at the heal: a mark at the heal whose unacknowledged covering
/// version sits past the page's commit count reads the unknown-commit witness `Unrun`.
#[test]
fn an_unknown_commit_past_the_heals_commits_reads_the_unknown_commit_witness_unrun() {
    let unknown = passing(&Config::serving_unknown(1));
    let beyond = edited(&unknown, &|r| {
        for hold in &mut r.degraded.serving.holds {
            let heal = hold.at_heal.as_mut().expect("a heal mark");
            heal.unacked = Some(heal.commits + 5);
        }
    });
    assert_eq!(judged(&beyond), None);
    assert_eq!(unrun(&beyond), Some(hosts::UNKNOWN_COMMIT));
}

/// The latency witness sums the deferrals and the charged requests with checked arithmetic, since it runs before
/// the judgment's count ceiling: a deferral of `u32::MAX` beside the other owners' turns, the log's sum of deferred
/// turns at `u32::MAX`, reads the witness `Unrun`, where a saturating sum would equal the log's; an owner count of
/// `u64::MAX` reads the run's count failure; and so does an owner count of half that, whose sum with the other
/// owners' requests fits and whose product with the latency's rounds does not; each with no overflow.
#[test]
fn the_latency_witness_refuses_sums_past_their_range() {
    let latency = passing(&Config::serving_latency(1));
    let turns = &latency.degraded.serving.deferrals;
    assert!(turns.len() >= 2 && turns.values().all(|turns| *turns >= 1));
    let deferred = edited(&latency, &|r| {
        let deferrals = &mut r.degraded.serving.deferrals;
        let first = *deferrals.keys().next().expect("a deferral");
        deferrals.insert(first, u32::MAX);
        r.degraded.serving.deferred = u32::MAX;
    });
    assert_eq!(unrun(&deferred), Some(hosts::LATENCY_ACK));
    let counted = edited(&latency, &|r| {
        let Close::Healed { counts, .. } = &mut r.degraded.windows[0].close else {
            panic!("a healed window");
        };
        let mut rows = counts.iter_mut();
        let (_, sent) = rows
            .find(|((of, _), _)| *of == duty_actor(0))
            .expect("an owner row");
        sent.reads = u64::MAX;
    });
    assert_eq!(hosts::expected(&counted).rule(), Some(oracles::UNCOUNTED));
    // Half the range: the sum over the owners' rows fits, and its product with the latency's rounds does not.
    let Action::Latency(rounds) = window(&latency).action else {
        panic!("a latency window");
    };
    assert!(rounds >= 3, "{rounds} rounds a request");
    let multiplied = edited(&latency, &|r| {
        let Close::Healed { counts, .. } = &mut r.degraded.windows[0].close else {
            panic!("a healed window");
        };
        let mut rows = counts.iter_mut();
        let (_, sent) = rows
            .find(|((of, _), _)| *of == duty_actor(0))
            .expect("an owner row");
        sent.reads = u64::MAX / 2;
    });
    assert_eq!(
        hosts::expected(&multiplied).rule(),
        Some(oracles::UNCOUNTED)
    );
}

/// The outage witnesses read a count row without adding its counts and sum a shard's held-page rows with checked
/// arithmetic, since they run before the judgment's count ceiling: an owner row of `u64::MAX` reads and writes in
/// the first recovery window, and two held pages of one shard at `u64::MAX` reads each during the outage, each
/// read the run's count failure, with no overflow.
#[test]
fn the_outage_witnesses_refuse_counts_past_their_range() {
    let outage = passing(&Config::serving_outage(1));
    let recovering = edited(&outage, &|r| {
        let Close::Healed { after, .. } = &mut r.degraded.windows[0].close else {
            panic!("a healed window");
        };
        let rows = after.as_mut().expect("a closed first recovery window");
        let mut rows = rows.iter_mut();
        let (_, sent) = rows
            .find(|((of, _), _)| *of == duty_actor(0))
            .expect("an owner row");
        (sent.reads, sent.writes) = (u64::MAX, u64::MAX);
    });
    assert_eq!(
        hosts::expected(&recovering).rule(),
        Some(oracles::UNCOUNTED)
    );
    let paged = edited(&outage, &|r| {
        let shard = r.shards[0].placement.shard;
        let pages = [Key::Page(shard, 0), Key::Page(shard, 1)];
        let holds = r.degraded.serving.holds.iter_mut();
        let mut holds = holds.filter(|hold| hold.shard == shard.get());
        let second = holds.nth(1).expect("the shard's second hold");
        assert_eq!(second.page, pages[0]);
        second.page = pages[1];
        let Close::Healed { counts, .. } = &mut r.degraded.windows[0].close else {
            panic!("a healed window");
        };
        for page in pages {
            counts.entry((duty_actor(0), page)).or_default().reads = u64::MAX;
        }
    });
    assert_eq!(hosts::expected(&paged).rule(), Some(oracles::UNCOUNTED));
}

/// The held-object witness counts a missed GET of a held object that settled within the settle rounds: with every
/// such GET still in flight, the witness reads `Unrun`.
#[test]
fn a_held_object_miss_in_flight_reads_the_held_object_witness_unrun() {
    let outage = passing(&Config::serving_outage(1));
    let unsettled = edited(&outage, &|r| {
        let gets = r.degraded.serving.gets.iter_mut();
        gets.filter(|get| get.held)
            .for_each(|get| get.settled = None);
    });
    assert_eq!(judged(&unsettled), None);
    assert_eq!(unrun(&unsettled), Some(hosts::HELD_MISSED));
}

/// A stopped request is one of its row's reads and writes, in the requests by round as in the window's counts. Two
/// rounds' rows of one owner's volume-record reads, one logged with a stopped request more and the other with one
/// fewer, sum to the window's count of the key, and the second then shows a read that passed the outage: the row
/// with more stopped requests than reads fails the unjudged rule.
#[test]
fn a_round_s_row_with_more_stopped_requests_than_reads_and_writes_fails_the_unjudged_rule() {
    let outage = passing(&Config::serving_outage(1));
    let volume = Key::Volume(outage.shards[0].placement.volume);
    let stopped = Sent {
        reads: 1,
        writes: 0,
        stopped: 1,
    };
    let view = (duty_actor(0), volume, stopped);
    let rows = outage.degraded.serving.sent.iter().enumerate();
    let rows = rows.filter(|(_, row)| (row.actor, row.key, row.sent) == view);
    let rows: Vec<usize> = rows.map(|(at, _)| at).collect();
    assert!(rows.len() >= 2, "{rows:?}");
    let masked = edited(&outage, &|r: &mut Report| {
        let sent = &mut r.degraded.serving.sent;
        sent[rows[0]].sent.stopped += 1;
        sent[rows[1]].sent.stopped -= 1;
    });
    let (rule, place) = failed_at(&masked);
    assert_eq!(rule, oracles::OWNER_UNJUDGED);
    let reason = "more stopped requests than reads and writes";
    assert!(place.ends_with(reason), "{place}");
}

/// The requests a shard's own duties passed inside the window reached the store, so the shard's passed count rose
/// by at least as many. Under latency and under unknown replies, where the duties' reach passes their requests, a
/// store count left at its count at the firing, and one that rose by one request fewer than its duties passed,
/// fail the unjudged rule, and one that rose by exactly those requests passes the count checks. The sum is of the
/// shard's own duty actor on the shard's own records: a host's passed read of the shard record is no part of it,
/// and a duty's read of another shard's record is none either, and fails the fault bound.
#[test]
fn a_store_count_that_rose_by_less_than_its_shard_s_duties_passed_fails_the_unjudged_rule() {
    let latency = passing(&Config::serving_latency(1));
    let unknown = passing(&Config::serving_unknown(1));
    // Shard 0's store count, with its counted and its passed requests risen by `by` from the firing to the close.
    let risen = |report: &Report, by: u64| {
        edited(report, &|r: &mut Report| {
            let shard = r.shards[0].placement.shard.get();
            let mut counts = r.degraded.serving.store.iter_mut();
            let count = counts.find(|count| count.shard == shard);
            let count = count.expect("the shard's store count");
            count.closed = Some((count.fired.0 + by, count.fired.1 + by));
        })
    };
    for report in [&latency, &unknown] {
        let (rounds, during) = window(report).during().expect("a closed fault span");
        let own = sent_by(&during, duty_actor(0));
        let own: u64 = own.iter().map(|(_, sent)| sent.passed()).sum();
        assert!(own >= 2, "the duties' reach passes their requests: {own}");
        for by in [0, own - 1] {
            let short = judged(&risen(report, by));
            assert_eq!(short, Some(oracles::OWNER_UNJUDGED), "{by} of {own}");
        }
        let exact = risen(report, own);
        assert_eq!(judged(&exact), None);
        // One more passed read of shard 0's record by a host, in the window's counts at the heal and after it.
        let record = Key::Shard(report.shards[0].placement.shard);
        let hosted = edited(&exact, &|r: &mut Report| {
            let Close::Healed { counts, after, .. } = &mut r.degraded.windows[0].close else {
                panic!("a healed window");
            };
            for snapshot in [Some(counts), after.as_mut()].into_iter().flatten() {
                snapshot.entry((0, record)).or_default().reads += 1;
            }
        });
        assert_eq!(judged(&hosted), None);
        // One more passed read of another shard's record by shard 0's duties.
        let other = Key::Shard(report.shards[1].placement.shard);
        let foreign = added(&exact, &[(rounds.start, other, 1, 0)]);
        assert_eq!(judged(&foreign), Some(oracles::OWNER_BOUND));
    }
}

/// Where no charge defers a turn, an owner views its records once in each whole view period of its fault span.
/// The outage's span of [`FAULT_ROUNDS`] rounds holds thirteen whole view periods and a part of one more, and an
/// owner with thirteen views passes its bound. Over a span one round shorter, which holds thirteen whole periods
/// and no part of another, thirteen views pass and twelve fail; under a latency charge, which defers turns, the
/// twelve pass.
#[test]
fn a_faulted_owner_views_its_records_in_each_whole_view_period_of_a_span_of_whole_periods() {
    let outage = passing(&Config::serving_outage(1));
    let (rounds, during) = window(&outage).during().expect("a closed fault span");
    let whole = FAULT_ROUNDS / oracles::VIEW_ROUNDS;
    assert_eq!(rounds.end - rounds.start, FAULT_ROUNDS);
    assert_eq!((whole, FAULT_ROUNDS % oracles::VIEW_ROUNDS), (13, 1));
    // Owner 0's requests of the span with `views` views: that many stopped reads of its volume record and of its
    // shard record.
    let viewed = |views: u64| {
        let mut sent = during.clone();
        let records = sent.iter_mut().filter(|((actor, key), _)| {
            *actor == duty_actor(0) && matches!(key, Key::Volume(_) | Key::Shard(_))
        });
        let mut rows = 0;
        for (_, sent) in records {
            assert_eq!(sent.reads, sent.stopped, "{sent:?}");
            (sent.reads, sent.stopped, rows) = (views, views, rows + 1);
        }
        assert_eq!(rows, 2, "a volume-record row and a shard-record row");
        sent
    };
    let over = |rounds: &std::ops::Range<u64>, views: u64, undeferred: bool| {
        let span = (rounds.clone(), viewed(views));
        oracles::owner_span(&outage, duty_actor(0), &span, undeferred)
    };
    assert_eq!(over(&rounds, whole, true), None);
    assert!(over(&rounds, whole - 1, true).is_some());
    let short = rounds.start..rounds.end - 1;
    assert_eq!(over(&short, whole, true), None);
    assert!(over(&short, whole - 1, true).is_some());
    assert_eq!(over(&short, whole - 1, false), None);
}

/// The latency witness sums the deferred turns of the duty actors the window charges. A turn logged under an actor
/// that is no cell's duty actor, and counted in the log's deferred turns, leaves the sum equal and reads the
/// witness unrun; one more turn of a charged owner, counted the same, keeps it.
#[test]
fn a_deferred_turn_under_an_actor_the_window_does_not_charge_reads_the_latency_witness_unrun() {
    let latency = passing(&Config::serving_latency(1));
    assert_eq!(hosts::expected(&latency), Verdict::Pass);
    let stray = duty_actor(latency.shards.len());
    let turn = |actor: u32| {
        edited(&latency, &|r: &mut Report| {
            *r.degraded.serving.deferrals.entry(actor).or_default() += 1;
            r.degraded.serving.deferred += 1;
        })
    };
    assert!(!latency.degraded.serving.deferrals.contains_key(&stray));
    assert_eq!(judged(&turn(stray)), None);
    assert_eq!(unrun(&turn(stray)), Some(hosts::LATENCY_ACK));
    assert_eq!(hosts::expected(&turn(duty_actor(0))), Verdict::Pass);
}
