//! Takeovers behind the loss of an owner that held INVALIDATEs which it never acknowledged, judged by its whole journal
//! (`Cell::settle_by_journal`).
//!
//! Each run is the store outage of the serving phase on root 1, which stops every coverage write, with the host of one
//! shard lost inside it. The lost tenure's suffix log writes each record of its journal. Where a case needs a block that
//! the log does not seal, or a block that never landed, the case changes the media ahead of the loss and says so. A
//! wrong successor is a plant in its replay: what it reads is the journal that the right one reads.

use super::degraded::FAULT_ROUNDS;
use super::faults::Faults;
use super::host_tests::hosted_unstarted;
use super::*;
use crate::net::takeover_history_tests::{Answer, Event, hold, readmitted};
use crate::oracle::Label;
use crate::storage::CaptureEntry;
use crate::storage::owner_fixture::{
    admit_by_magic, left_by, missummed, set_clock, suffix_blocks, suffix_command, suffix_pad,
    whole_suffix_records,
};
use crate::storage::warm_sim::{SuffixRecord, block_unit, checkpoint_entries, invalidation_of};
use crate::storage::{DELTA_REPLAY_PLANT, DeltaReplayPlant};

/// The cell of `small` whose owner is lost inside the outage: s5, the one shard that H4 holds.
pub(super) const LOST: usize = 5;
/// The FILLs of the lost tenure: the boot workload's and the serving phase's.
const FILLS: [u8; 2] = [9, 10];

/// One act on the lost tenure ahead of the loss, given the two objects that the serving phase holds.
pub(super) type Act<'a> = &'a dyn Fn(&mut Fleet<'_>, &mut Live<'_>, &[u8]);

/// The lost tenure's journal as the loss finds it.
pub(super) struct Journal {
    /// The lost tenure.
    pub(super) tenure: Tenure,
    /// The log's durable end behind the serving phase's records, and then behind those of each act.
    pub(super) ends: Vec<u64>,
    /// The entries of the named checkpoint and then, of a whole journal, each that one of its records inserts.
    pub(super) entries: Vec<CaptureEntry>,
    /// The first block of the lost tenure's suffix, and the end below which the record certifies it.
    start: u64,
    certified: u64,
}

impl Journal {
    /// The name that the journal's records give the entry of object `n` at `version`.
    fn name(&self, n: u8, version: u64) -> (u64, u64) {
        let of = |entry: &&CaptureEntry| (entry.key, entry.version) == (object_key(n), version);
        let entry = self
            .entries
            .iter()
            .rfind(of)
            .expect("an entry of the journal");
        (entry.allocation, entry.session)
    }
}

/// What a run of [`lost_behind`] shows.
pub(super) struct Lost {
    pub(super) report: Report,
    /// The two objects that the serving phase held.
    pub(super) held: Vec<u8>,
    /// Each entry that a later tenure of the shard restored, as its object and its label.
    restored: Vec<(u8, Label)>,
    /// Each object and label whose exact bytes a later tenure gave a GET, one that was cut behind them among them.
    pub(super) hits: Vec<(u8, Label)>,
    /// The object of each GET that a later tenure answered with a miss.
    missed: Vec<u8>,
}

impl Lost {
    /// The last sweep's count of objects asked for and of those served.
    fn sweep(&self) -> Option<(u32, u32)> {
        let recoveries = &self.report.shards[LOST].recoveries;
        recoveries.last().expect("a takeover").sweep
    }

    fn served(&self, n: u8) -> bool {
        self.hits.iter().any(|(of, _)| *of == n)
    }

    /// Holds that the run passes with every object of the shard served but the boot workload's removed one and those of
    /// `absent`: the successor restored one entry of each, under its first label or that of `refilled`, gave the exact
    /// bytes of that label alone, and was asked for no other object in the sweep's count. Each other object missed.
    #[track_caller]
    fn passes(&self, absent: &[u8], refilled: Option<(u8, Label)>) {
        let (gone, owed): (Vec<u8>, Vec<u8>) =
            (1..=FILLS[1]).partition(|n| *n == BOOT_INVALIDATE || absent.contains(n));
        let label = |n: u8| refilled.filter(|(of, _)| *of == n).unwrap_or((n, first(n)));
        let owed: Vec<_> = owed.into_iter().map(label).collect();
        assert_eq!(self.report.verdicts.retained, Verdict::Pass);
        let asked = owed.len() as u32;
        assert_eq!(self.sweep(), Some((asked, asked)));
        assert_eq!(self.report.hosts.stale_hits, 0);
        assert_eq!((&self.restored, &self.hits), (&owed, &owed));
        assert_eq!(self.missed, gone);
    }

    /// Holds that the successor dropped object `n`: it restored no entry of it and answered its GETs with a miss. An
    /// entry that was restored and does not read leaves the sweep as short.
    #[track_caller]
    fn dropped(&self, n: u8) {
        let restored = self.restored.iter().any(|(of, _)| *of == n);
        let seen = (restored, self.served(n), self.missed.contains(&n));
        assert_eq!(seen, (false, false, true), "object {n}");
    }

    /// Holds that the retained set fails with `served` of `asked` objects served, and with no stale hit.
    #[track_caller]
    pub(super) fn falls_short(&self, served: u32, asked: u32) {
        let short = format!("shard 6 served {served} of {asked}");
        let short = Verdict::Fail(oracles::UNSERVED, short);
        assert_eq!(self.report.verdicts.retained, short);
        assert_eq!(self.report.hosts.stale_hits, 0);
    }

    /// Holds that the run fails by the stale-hit rule and its retained set by `rule`, with one stale hit for each of
    /// `stale`.
    #[track_caller]
    fn revives(&self, rule: &'static str, stale: &[(u8, Label)]) {
        assert!(
            stale.iter().all(|hit| self.hits.contains(hit)),
            "{:?}",
            self.hits
        );
        assert_eq!(self.report.hosts.stale_hits as usize, stale.len());
        assert_eq!(hosts::expected(&self.report).rule(), Some(hosts::STALE_HIT));
        assert_eq!(self.report.verdicts.retained.rule(), Some(rule));
    }
}

/// The store outage of `Config::serving_outage` on root 1 with the host of cell [`LOST`] lost inside it. Each tenure's
/// storage clock follows the round, so the records of the lost tenure become durable, and the host is lost in the first
/// round that finds its suffix log with no record pending and no GET of the shard in flight. Each of `acts` runs in such
/// a round, behind the one ahead of it. By the loss no coverage write of a held page committed, and the duties
/// acknowledged no INVALIDATE. The outage lasts twice its rounds, past the takeover's sweep: at the heal each other
/// owner writes the page of the INVALIDATEs that it holds, which the watch of an untouched shard refuses while the loss
/// is open.
///
/// `media` changes the lost shard's world directly ahead of the loss. `plant` picks the replay's plant for the journal
/// that the loss finds, and it is armed from the loss to the end of the host loop, in which the successor's load is the
/// one load.
pub(super) fn lost_behind(
    acts: &[Act<'_>],
    media: impl FnOnce(&super::super::World, &Journal),
    plant: impl FnOnce(&Journal) -> Option<DeltaReplayPlant>,
) -> Lost {
    lost_pending(acts, &|_, _, _| (), media, plant)
}

/// [`lost_behind`], with `pending` run directly ahead of `media`, so that no write of a record that it journals is
/// submitted by the loss.
fn lost_pending(
    acts: &[Act<'_>],
    pending: Act<'_>,
    media: impl FnOnce(&super::super::World, &Journal),
    plant: impl FnOnce(&Journal) -> Option<DeltaReplayPlant>,
) -> Lost {
    let config = Config::serving_outage(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    let mut script = config.scenario.episodes(false);
    script[0].heal = Some(2 * FAULT_ROUNDS);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let (mut held, mut hits, mut missed) = (Vec::new(), Vec::new(), Vec::new());
    let mut restored = Vec::new();
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        let log = |live: &Live<'_>| {
            let serving = live[LOST].as_ref().expect("the lost shard's tenure");
            let log = (serving.storage).with_suffix(|log| (log.pending_records(), log.durable()));
            log.expect("the lost tenure's suffix log")
        };
        let (mut acts, mut ends) = (acts.iter(), Vec::new());
        loop {
            let busy = |fleet: &Fleet<'_>, live: &Live<'_>| {
                let flying = fleet.flights.iter().any(|flight| flight.at == LOST);
                fleet.degraded.serving.holds.is_empty() || log(live).0 > 0 || flying
            };
            while busy(fleet, live) {
                let since = fleet.round - fleet.host_start;
                assert!(since < FAULT_ROUNDS, "premise: the records are durable");
                fleet.episodes(live, slots)?;
                let now_ns = fleet.round * ROUND_US * 1_000;
                for serving in live.iter().flatten() {
                    set_clock(serving.storage, &[Some(now_ns)]);
                }
                fleet.turn(live);
            }
            ends.push(log(live).1);
            let shard = fleet.cells[LOST].placement.shard.get();
            let holds = fleet.degraded.serving.holds.iter();
            let holds = holds.filter(|hold| hold.shard == shard);
            held = holds.map(|hold| hold.n).collect();
            let Some(act) = acts.next() else {
                break;
            };
            act(fleet, live, &held);
        }
        let shard = fleet.cells[LOST].placement.shard.get();
        let holds = fleet.degraded.serving.holds.iter();
        for hold in holds.filter(|hold| hold.shard == shard) {
            let commits = fleet.store.0.borrow().commit_count(&hold.page);
            assert_eq!(commits, hold.held.commits, "premise: no coverage write");
            assert_eq!(hold.acknowledged, None, "premise: no acknowledgment");
        }
        pending(fleet, live, &held);
        let serving = live[LOST].as_ref().expect("the lost shard's tenure");
        let (world, record) = (&fleet.cells[LOST].world, fleet.cells[LOST].record_read());
        let named = record.checkpoint.expect("a named checkpoint");
        let suffix = record.ancestry.as_slice().last().expect("a suffix");
        let mut journal = Journal {
            tenure: serving.tenure,
            ends,
            entries: checkpoint_entries(serving.storage, &world.a.media, (world.shard, named)),
            start: suffix.start,
            certified: suffix.certified,
        };
        media(world, &journal);
        let chain = (record.cut, record.ancestry.as_slice());
        let unit = |lsn| world.unit(block_unit(lsn));
        if let Some(left) = left_by(world.shard, &journal.entries, chain, unit) {
            let inserted = left.gone.into_iter().chain(left.standing);
            let inserted = inserted.filter(|entry| !journal.entries.contains(entry));
            let inserted: Vec<_> = inserted.collect();
            journal.entries.extend(inserted);
        }
        let lost = fleet.lose_host(live, fleet.cells[LOST].holder, hosts::Up::Down)?;
        assert_eq!(lost, [LOST], "premise: the host held one shard");
        fleet.open_loss(live, lost, hosts::Ends::Hosts)?;
        let from = fleet.cells[LOST].world.events.len();
        DELTA_REPLAY_PLANT.with(|cell| cell.set(plant(&journal)));
        let ran = fleet.run_hosts(live, slots);
        DELTA_REPLAY_PLANT.with(|cell| cell.set(None));
        for event in &fleet.cells[LOST].world.events[from..] {
            match event {
                Event::Restore { n, label, .. } => restored.push((*n, *label)),
                Event::Read {
                    n,
                    answer: Answer::Hit(label, bytes) | Answer::Cut(label, bytes),
                    ..
                } if *bytes == content(*n, *label) => hits.push((*n, *label)),
                Event::Read {
                    n,
                    answer: Answer::Missing,
                    ..
                } => missed.push(*n),
                _ => {}
            }
        }
        ran
    });
    let report = played.expect("a run inside the limits");
    assert_eq!(held.len(), 2, "premise: the phase held both INVALIDATEs");
    for entries in [&mut restored, &mut hits] {
        entries.sort_unstable_by_key(|(n, label)| (*n, label.0));
        entries.dedup();
    }
    missed.sort_unstable();
    missed.dedup();
    println!("held {held:?}, hits {hits:?}: {}", report.summary());
    Lost {
        report,
        held,
        restored,
        hits,
        missed,
    }
}

/// The objects of the checkpoint beside `held`, the boot workload's removed one and the one that the phase's GETs ask
/// for, which is the first.
fn others(held: &[u8]) -> [u8; 4] {
    let mut others = (2..=8).filter(|n| !held.contains(n)).skip(1);
    [(); 4].map(|()| others.next().expect("a small shape of eight objects"))
}

/// The LSN and the records of the last block of `journal`, the one block of its last act, and the sequence of the first
/// of them.
fn last_block(world: &super::super::World, journal: &Journal) -> (u64, Vec<SuffixRecord>, u64) {
    let [.., before, end] = journal.ends[..] else {
        panic!("premise: an act behind the phase's records");
    };
    assert_eq!(end, before + 1, "premise: the act's records take one block");
    let session = super::degraded::fence_of(journal.tenure);
    let mut read = whole_suffix_records((world.shard, session));
    let blocks = (journal.start..end).map(|lsn| read(lsn, &world.unit(block_unit(lsn))));
    let mut blocks: Vec<_> = blocks.map(|block| block.expect("a whole block")).collect();
    let last = blocks.pop().expect("the act's block");
    (
        before,
        last,
        blocks.iter().map(|records| records.len() as u64).sum(),
    )
}

/// The lost tenure holds an INVALIDATE of object `n` as the boot workload does of an INVALIDATE that no turn
/// acknowledges: its record joins the journal, and the hold joins the cell's unsettled ones.
fn holds(fleet: &mut Fleet<'_>, live: &mut Live<'_>, n: u8) {
    let serving = live[LOST].as_mut().expect("the lost shard's tenure");
    assert_eq!(
        hold(serving, n),
        Ok(true),
        "premise: object {n} is resident"
    );
    let (page, tenure) = (fleet.cells[LOST].page_key(n), serving.tenure);
    fleet.cells[LOST].unsettled.push((n, page, tenure));
}

/// The lost tenure publishes object `n` again at `version` under `label`.
pub(super) fn refills(
    fleet: &mut Fleet<'_>,
    live: &mut Live<'_>,
    (n, version): (u8, u64),
    label: Label,
) {
    let serving = live[LOST].as_mut().expect("the lost shard's tenure");
    let world = &mut fleet.cells[LOST].world;
    let filled = readmitted::filled_as(world, serving, n, version, label);
    assert_eq!(filled, Ok(()), "premise: the refill published");
}

fn right(_: &Journal) -> Option<DeltaReplayPlant> {
    None
}

fn as_written(_: &super::super::World, _: &Journal) {}

/// A host lost with two INVALIDATEs held, no coverage write of them committed and both removal records whole in the
/// journal: a successor that leaves the two objects out and serves every other entry passes. The sweep asks for the
/// eight objects of the checkpoint less the boot workload's INVALIDATE and the two held ones, and for both FILLs of
/// the lost tenure, whose records stand in the same journal.
#[test]
fn a_successor_that_leaves_out_the_removed_objects_of_held_invalidates_and_serves_the_rest_passes()
{
    let lost = lost_behind(&[], as_written, right);
    let (pass, unrun) = (Verdict::Pass, Verdict::Unrun(oracles::NO_RECONCILER));
    let verdicts = [
        ("one owner per tenure", &pass),
        ("volume kept", &pass),
        ("retained set", &pass),
        ("settle or blocker", &unrun),
        ("host share", &pass),
        ("untouched shards", &pass),
    ];
    assert_eq!(lost.report.verdicts.named(), verdicts);
    lost.passes(&lost.held, None);
}

/// A successor whose replay applies no removal restores both objects and serves them.
#[test]
fn control_a_successor_that_serves_the_removed_objects_of_held_invalidates_fails() {
    let plant = |_: &Journal| Some(DeltaReplayPlant::NoExclusion);
    let lost = lost_behind(&[], as_written, plant);
    let stale = [lost.held[0], lost.held[1]].map(|n| (n, first(n)));
    lost.revives(REVIVED_EXCLUSION, &stale);
}

/// The oracle's rule for a restore of an entry that its history excludes.
const REVIVED_EXCLUSION: &str = "a recovery-safe exclusion was revived after restart";

/// A third held object whose removal record stands in a block behind those of the first two, as the log writes it: a
/// successor that ends its replay ahead of that block leaves the two out and serves the third, and fails. The right
/// one leaves out all three.
#[test]
fn control_a_successor_that_stops_behind_the_first_removal_records_and_serves_a_later_one_s_object_fails()
 {
    let third: Act<'_> = &|fleet, live, held| holds(fleet, live, others(held)[0]);
    let stops = |journal: &Journal| Some(DeltaReplayPlant::EndAt(journal.ends[0]));
    let lost = lost_behind(&[third], as_written, stops);
    let n = others(&lost.held)[0];
    assert!(
        !lost.held.iter().any(|n| lost.served(*n)),
        "{:?}",
        lost.hits
    );
    lost.revives(REVIVED_EXCLUSION, &[(n, first(n))]);
    let right = lost_behind(&[third], as_written, right);
    right.passes(&[right.held[0], right.held[1], n], None);
}

/// The same with a valid pad between the two parts of the journal. The suffix log seals no pad, so the case writes the
/// pad over the third removal's block and that record's block behind the pad. A load passes over a pad: the right
/// successor leaves out all three objects, and one that ends its replay at the pad serves the third and fails.
#[test]
fn control_a_successor_that_ends_its_replay_at_a_pad_fails_and_one_that_reads_on_passes() {
    let third: Act<'_> = &|fleet, live, held| holds(fleet, live, others(held)[0]);
    let padded = |world: &super::super::World, journal: &Journal| {
        let (at, records, seq) = last_block(world, journal);
        let block = |lsn| (world.shard, super::degraded::fence_of(journal.tenure), lsn);
        let moved = suffix_blocks(block(at + 1), seq, &records);
        world.land(block_unit(at), &suffix_pad(block(at))[..]);
        world.land(block_unit(at + 1), &moved[0][..]);
    };
    let stops = |journal: &Journal| Some(DeltaReplayPlant::EndAt(journal.ends[0]));
    let lost = lost_behind(&[third], padded, stops);
    let n = others(&lost.held)[0];
    lost.revives(REVIVED_EXCLUSION, &[(n, first(n))]);
    let right = lost_behind(&[third], padded, right);
    right.passes(&[right.held[0], right.held[1], n], None);
}

/// A held object that left the index, was filled again at version 0 under another label and was removed once more, behind
/// the removal of another held object. A successor that ends its replay between the two serves the later label's bytes,
/// which no journal leaves, and fails. The right one leaves out both objects.
#[test]
fn control_a_successor_that_serves_a_held_object_s_removed_refill_fails() {
    let again: Act<'_> = &|fleet, live, held| {
        let n = others(held)[0];
        let serving = live[LOST].as_mut().expect("the lost shard's tenure");
        assert!(
            serving.drop_entry(n),
            "premise: object {n} leaves the index"
        );
        refills(fleet, live, (n, 0), readmitted::relabelled(n, 0));
    };
    let other: Act<'_> = &|fleet, live, held| holds(fleet, live, others(held)[1]);
    let removed: Act<'_> = &|fleet, live, held| holds(fleet, live, others(held)[0]);
    let acts = [again, other, removed];
    let stops = |journal: &Journal| Some(DeltaReplayPlant::EndAt(journal.ends[2]));
    let lost = lost_behind(&acts, as_written, stops);
    let [n, other, ..] = others(&lost.held);
    assert!(!lost.served(other), "{:?}", lost.hits);
    let uncaptured = "a recovery restored an entry its cut never captured";
    lost.revives(uncaptured, &[(n, readmitted::relabelled(n, 0))]);
    let right = lost_behind(&acts, as_written, right);
    right.passes(&[right.held[0], right.held[1], n, other], None);
}

/// The act that fills the first held object again at version 1, which the INVALIDATE's interval does not reach.
const REFILL: Act<'_> = &|fleet, live, held| {
    refills(
        fleet,
        live,
        (held[0], 1),
        readmitted::relabelled(held[0], 1),
    );
};

/// A held object filled again behind its removal record: the journal leaves the later entry, so the sweep asks for it
/// beside both FILLs, and a successor that serves it under its later label passes.
#[test]
fn a_successor_that_serves_a_held_object_s_refill_under_its_later_label_passes() {
    let lost = lost_behind(&[REFILL], as_written, right);
    let n = lost.held[0];
    let refill = (n, readmitted::relabelled(n, 1));
    lost.passes(&lost.held[1..], Some(refill));
}

/// The same journal with a successor that drops what it inserts: each FILL of the lost tenure alone, both of them, and
/// the refill of the held object. The sweep is short by the entries dropped.
#[test]
fn control_a_successor_that_drops_an_entry_that_the_lost_journal_leaves_fails() {
    let [boot, phase] = FILLS;
    type Dropped<'a> = &'a dyn Fn(&[u8]) -> [(u8, u64); 2];
    let drops: [(Dropped<'_>, u32); 4] = [
        (&|_| [(boot, 0), (phase, 0)], 6),
        (&|_| [(boot, 0); 2], 7),
        (&|_| [(phase, 0); 2], 7),
        (&|held| [(held[0], 1); 2], 7),
    ];
    for (dropped, served) in drops {
        let held = std::cell::RefCell::new(Vec::new());
        let act: Act<'_> = &|fleet, live, of| {
            held.borrow_mut().extend_from_slice(of);
            REFILL(fleet, live, of);
        };
        let plant = |journal: &Journal| {
            let names = dropped(&held.borrow()).map(|(n, version)| journal.name(n, version));
            Some(DeltaReplayPlant::PassOver(names))
        };
        let lost = lost_behind(&[act], as_written, plant);
        let gone = dropped(&lost.held);
        gone.iter().for_each(|(n, _)| lost.dropped(*n));
        lost.falls_short(served, 8);
    }
}

/// The same journal with a successor that applies neither the held object's removal nor its refill: it serves the
/// removed entry. The sweep asks for the object and is served bytes of one of its labels, and the run fails, since the
/// journal leaves the later label alone.
#[test]
fn control_a_successor_that_serves_the_removed_entry_of_a_refilled_object_fails() {
    let held = std::cell::Cell::new(0);
    let act: Act<'_> = &|fleet, live, of| {
        held.set(of[0]);
        REFILL(fleet, live, of);
    };
    let plant = |journal: &Journal| {
        let names = [0, 1].map(|version| journal.name(held.get(), version));
        Some(DeltaReplayPlant::PassOver(names))
    };
    let lost = lost_behind(&[act], as_written, plant);
    let n = held.get();
    assert_eq!(lost.sweep(), Some((8, 7)));
    assert!(lost.hits.contains(&(n, first(n))), "{:?}", lost.hits);
    assert_eq!(lost.report.hosts.stale_hits, 1);
    assert_eq!(hosts::expected(&lost.report).rule(), Some(hosts::STALE_HIT));
    let retained = lost.report.verdicts.retained.rule();
    assert_eq!(retained, Some(oracles::UNSERVED));
}

/// A journal whose every block above the certified end took another payload's checksum ahead of the loss, the removal
/// records' among them. A record that does not stand whole counts as none, so the objects stay owed: a right successor
/// ends its replay at the damage and serves them, and one whose decoder passes over the checksum applies the removals
/// and fails.
#[test]
fn control_a_successor_that_applies_the_removal_records_of_a_damaged_tail_fails() {
    for by_magic in [false, true] {
        let wrong = std::cell::Cell::new(None);
        let damage = |world: &super::super::World, journal: &Journal| {
            let session = super::degraded::fence_of(journal.tenure);
            for lsn in journal.certified..*journal.ends.last().expect("a durable end") {
                let (unit, block) = (block_unit(lsn), (world.shard, session, lsn));
                let damaged = missummed(block, &world.unit(unit)).expect("a whole block");
                world.land(unit, &damaged[..]);
            }
            wrong.set(by_magic.then(admit_by_magic));
        };
        let lost = lost_behind(&[], damage, right);
        drop(wrong.take());
        match by_magic {
            false => lost.passes(&FILLS, None),
            true => {
                lost.falls_short(5, 7);
                lost.held.iter().for_each(|n| lost.dropped(*n));
            }
        }
    }
}

/// The act by which four more held objects leave the index, one of them behind a refill. Their six records take one block
/// of the log.
const REMOVALS: Act<'_> = &|fleet, live, held| {
    let [last, again, others @ ..] = others(held);
    let serving = live[LOST].as_mut().expect("the lost shard's tenure");
    assert!(
        serving.drop_entry(again),
        "premise: object {again} leaves the index"
    );
    refills(fleet, live, (again, 0), readmitted::relabelled(again, 0));
    [again]
        .into_iter()
        .chain(others)
        .for_each(|n| holds(fleet, live, n));
    holds(fleet, live, last);
};

/// The act by which the boot workload's FILL leaves the index, with its removal's record pending in the log.
const REMOVAL_PENDING: Act<'_> = &|fleet, live, _| {
    holds(fleet, live, FILLS[0]);
    let serving = live[LOST].as_ref().expect("the lost shard's tenure");
    let pending = serving.storage.with_suffix(|log| log.pending_records());
    assert_eq!(pending, Ok(1), "premise: a pending removal");
};

/// Packs the block of [`REMOVALS`] again with the refill and its removal repeated until the last removal's record runs
/// across the block's end. One write command carries both blocks. The log's own packer deals the record out. The fleet's
/// log fills no block inside the outage, since a removed slot returns only behind a certified end.
fn straddled(world: &super::super::World, journal: &Journal) {
    let (at, records, seq) = last_block(world, journal);
    let block = (world.shard, super::degraded::fence_of(journal.tenure), at);
    let (last, ahead) = records.split_last().expect("the block's records");
    let [_, SuffixRecord::Insert(refill), ..] = ahead else {
        panic!("premise: the refill's INSERT stands second: {ahead:?}");
    };
    let repeated = (1..40).flat_map(|later| {
        let mut entry = refill.clone();
        entry.allocation += later;
        [SuffixRecord::Insert(entry.clone()), invalidation_of(&entry)]
    });
    let repeated: Vec<_> = repeated.collect();
    let packed = (0..repeated.len()).step_by(2).map(|count| {
        let records = [ahead, &repeated[..count], std::slice::from_ref(last)].concat();
        suffix_command(block, seq, &records)
    });
    let straddles = |blocks: &Vec<Box<[u8; crate::storage::IO_UNIT]>>| {
        let first = whole_suffix_records((block.0, block.1))(at, &blocks[0][..]);
        blocks.len() == 2 && first.is_none()
    };
    let blocks = { packed }.find(straddles);
    let blocks = blocks.expect("premise: the last record meets the block's end");
    for (lsn, block) in (at..).zip(&blocks) {
        world.land(block_unit(lsn), &block[..]);
    }
}

/// A held object's removal record runs across its block's end. The right successor joins its two parts and leaves the
/// object out, and one that ends its replay ahead of the second block serves it and fails.
#[test]
fn control_a_successor_that_ends_its_replay_inside_a_removal_record_fails_and_one_that_joins_it_passes()
 {
    let stops = |journal: &Journal| Some(DeltaReplayPlant::EndAt(journal.ends[1]));
    let lost = lost_behind(&[REMOVALS], straddled, stops);
    let [n, removed @ ..] = others(&lost.held);
    assert!(!removed.iter().any(|n| lost.served(*n)), "{:?}", lost.hits);
    lost.revives(REVIVED_EXCLUSION, &[(n, first(n))]);
    let right = lost_behind(&[REMOVALS], straddled, right);
    right.passes(&[&right.held[..], &removed, &[n]].concat(), None);
}

/// The same journal with the first of the record's two blocks never landed and the second whole behind it, as a write
/// command that landed in part leaves them, and with one more removal pending in the log, so that the index at the close
/// tells nothing of what the journal holds. The read of the journal is not whole, so it settles nothing: the sweep asks
/// for every object of the checkpoint but the boot workload's removed one and for no FILL, as it does where no journal is
/// read. The right successor applies the removals ahead of the missing block, those of the two objects that the serving
/// phase held, and is short by both.
#[test]
fn a_journal_with_a_whole_block_behind_a_missing_one_settles_no_held_invalidate() {
    let torn = |world: &super::super::World, journal: &Journal| {
        straddled(world, journal);
        let missing = block_unit(journal.ends[1] - 1);
        world.land(missing, &[0; crate::storage::IO_UNIT]);
    };
    let lost = lost_pending(&[REMOVALS], REMOVAL_PENDING, torn, right);
    lost.falls_short(5, 7);
    assert!(
        others(&lost.held).iter().all(|n| lost.served(*n)),
        "{:?}",
        lost.hits
    );
    let invalidated = &lost.report.shards[LOST].invalidated;
    assert_eq!(*invalidated, BTreeSet::from([BOOT_INVALIDATE]));
}

/// A journal whose every block verifies and that lacks the record of a FILL which the lost tenure's log counted durable:
/// the case lands a pad over the block of that one record. The tenure held the FILL and the journal leaves no entry of it,
/// so the journal settles nothing, and the run falls short by both held objects, as it does where no journal is read. It
/// does so too where the log has a later removal pending at the loss.
#[test]
fn a_journal_that_lacks_a_fill_which_its_log_counted_durable_settles_no_held_invalidate() {
    let fills: Act<'_> = &|fleet, live, _| {
        let serving = live[LOST].as_mut().expect("the lost shard's tenure");
        let filled = serving.fill(&mut fleet.cells[LOST].world, FILLS[1] + 1);
        assert!(filled, "premise: the FILL published");
    };
    let lacks = |world: &super::super::World, journal: &Journal| {
        let (at, records, _) = last_block(world, journal);
        let alone = matches!(records[..], [SuffixRecord::Insert(_)]);
        assert!(alone, "premise: the FILL's record alone: {records:?}");
        let session = super::degraded::fence_of(journal.tenure);
        let pad = suffix_pad((world.shard, session, at));
        world.land(block_unit(at), &pad[..]);
    };
    let quiet: Act<'_> = &|_, _, _| ();
    for pending in [quiet, REMOVAL_PENDING] {
        let lost = lost_pending(&[fills], pending, lacks, right);
        lost.falls_short(5, 7);
    }
}

/// What a seeded cell reads behind `later`: whether the oracle passes object 1, whether a tenure held its gone entry
/// ([`Cell::revived`]) and whether a journal stayed unread ([`Cell::unread`]). Beside them stand two judgments of the
/// cell, on no other object's captures: with each cut on its walk, and with one off it. Its tenure `T` restored and served the object and was lost
/// with the object's INVALIDATE held and the removal's record whole in its journal, which settled it. The rows of `later`
/// stand behind that. The cuts that they are given are those of two later checkpoints that hold no entry of the object,
/// one that `T` published and one of [`NEXT`].
fn behind_a_settled_loss(
    later: impl FnOnce([crate::oracle::CutId; 2]) -> Vec<Event>,
) -> ((bool, bool, bool), [Judged; 2]) {
    use crate::failover::records::{Ancestry, NamedCheckpoint, Suffix};
    const T: Tenure = Tenure { g: 3, a: 12 };
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = fleet.expect("a seeded fleet");
    let session = super::degraded::fence_of(T);
    let suffix = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 2,
    };
    let record = ShardRecord {
        attempts: 6,
        cut: 0,
        ancestry: Ancestry::new(&[suffix]).expect("one suffix"),
        ..fleet.cells[0].record_read()
    };
    super::tests::commit_shard(&fleet, &record);
    let cell = &mut fleet.cells[0];
    let (named, cut) = cell.world.cuts[0];
    let rows = cell.world.a.entries.clone();
    let of_first = |entry: &&CaptureEntry| entry.key == object_key(1);
    let removed = invalidation_of(rows.iter().find(of_first).expect("a captured object"));
    let blocks = suffix_blocks((cell.world.shard, session, 0), 0, &[removed]);
    cell.world.land(block_unit(0), &blocks[0][..]);
    let served = [
        Event::Activate {
            tenure: T,
            cut: Some(cut),
        },
        Event::Restore {
            n: 1,
            label: first(1),
            tenure: T,
            cut,
        },
        Event::Read {
            n: 1,
            tenure: T,
            high_water: Some(T),
            answer: Answer::Hit(first(1), content(1, first(1))),
        },
    ];
    cell.world.events.extend(served);
    let objects = BTreeSet::from([1]);
    let held = super::journal::Held {
        tenure: T,
        objects,
        cut,
        rows,
        resident: BTreeSet::new(),
        pending: true,
    };
    assert_eq!(cell.settle_by_journal(Some(held)), Some(()));
    let cuts = [T, NEXT].map(|publisher| {
        let session = super::degraded::fence_of(publisher);
        let named = NamedCheckpoint { session, ..named };
        let cut = cell.world.cut_of(named);
        cell.world.record_cut(named, cut);
        cut
    });
    cell.world.events.extend(later(cuts));
    let judged = cell.world.judged_group(&[1]).is_ok();
    let found = (judged, cell.revived(0, None), cell.unread());
    let captured = |event: &Event| matches!(event, Event::Captured { n, .. } if *n != 1);
    cell.world.events.retain(|event| !captured(event));
    cell.world.fence_tenure(T);
    let on_walk = cell.judged();
    cell.world.off_walk.push(cut);
    (found, [on_walk, cell.judged()])
}

/// The tenure behind the lost one of [`behind_a_settled_loss`].
const NEXT: Tenure = Tenure { g: 3, a: 14 };

/// No tenure behind a settled loss may find the removed entry, also where its own checkpoint lists none of the object, so
/// that the oracle passes the hit of it: a GET that gave its bytes, and one whose record did not read. Nor may it publish
/// a checkpoint that holds the entry. A miss passes. A tenure that another follows with its journal unread leaves the
/// cell undecided; a cut off its walk fails that cell as it fails one that passes.
#[test]
fn a_removed_entry_bars_each_later_tenure_and_an_unread_journal_decides_nothing() {
    const LAST: Tenure = Tenure { g: 3, a: 16 };
    let activate = |tenure, cut| Event::Activate {
        tenure,
        cut: Some(cut),
    };
    let read = |answer| Event::Read {
        n: 1,
        tenure: NEXT,
        high_water: Some(NEXT),
        answer,
    };
    let old = || read(Answer::Hit(first(1), content(1, first(1))));
    let missed = behind_a_settled_loss(|[cut, _]| vec![activate(NEXT, cut), read(Answer::Missing)]);
    let off_walk = Judged::Violated(oracles::OFF_WALK);
    let passes = [Judged::Passed, off_walk];
    assert_eq!(missed, ((true, false, false), passes), "a miss");
    let hit = behind_a_settled_loss(|[cut, _]| vec![activate(NEXT, cut), old()]);
    let revived = [Judged::Violated(oracles::REVIVED); 2];
    assert_eq!(hit, ((true, true, false), revived), "a hit");
    let unread = || read(Answer::Unreadable(first(1)));
    let found = behind_a_settled_loss(|[cut, _]| vec![activate(NEXT, cut), unread()]);
    assert!(found.0.1, "an entry found whose record did not read");
    let captured = behind_a_settled_loss(|[cut, own]| {
        let row = Event::Captured {
            n: 1,
            label: first(1),
            units: (0, 0),
            cut: own,
            version: 0,
        };
        vec![activate(NEXT, cut), row]
    });
    assert_eq!(captured, ((true, true, false), revived), "a capture");
    let followed = behind_a_settled_loss(|[cut, _]| vec![activate(NEXT, cut), activate(LAST, cut)]);
    assert_eq!(
        followed,
        ((true, false, true), [Judged::Undecided, off_walk]),
        "a journal that stayed unread"
    );
}

/// The host loss of `Config::host_loss` on root 1, whose first lost shard publishes one FILL in its boot workload. With
/// `certified`, the duties of that shard's boot tenure first run on over a moving storage clock, until the shard record
/// certifies the FILL's block. `plant` is armed for the loads of the run. With `later`, the shard's last tenure
/// publishes one more FILL behind its load and is torn down, which joins that one to the checkpoint that the record
/// names then.
fn host_loss_behind_a_fill(
    certified: bool,
    plant: Option<DeltaReplayPlant>,
    later: bool,
) -> Report {
    let config = Config::host_loss(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        for step in 1.. {
            let serving = live[0].as_mut().expect("the boot tenure");
            let fills = fleet.cells[0].world.journaled_fills(serving);
            let [(fill, block, _)] = fills[..] else {
                panic!("premise: one FILL of the boot workload: {fills:?}");
            };
            assert_eq!(fill, FILLS[0], "premise: the boot workload's FILL");
            let record = fleet.cells[0].record_read();
            let suffix = record.ancestry.as_slice().last().expect("a suffix");
            assert!(
                block >= suffix.certified || certified && step > 1,
                "premise"
            );
            if !certified || block < suffix.certified {
                break;
            }
            assert!(step < 400, "premise: the duties certify the FILL's block");
            set_clock(serving.storage, &[Some(step * ROUND_US * 1_000)]);
            let exit = super::actors::duties(serving);
            assert_eq!(exit, None, "premise: the boot tenure serves on");
        }
        DELTA_REPLAY_PLANT.with(|cell| cell.set(plant));
        let ran = fleet.run_hosts(live, slots);
        DELTA_REPLAY_PLANT.with(|cell| cell.set(None));
        if later {
            let mut serving = live[0].take().expect("the last tenure");
            let filled = serving.fill(&mut fleet.cells[0].world, FILLS[1]);
            assert!(filled, "premise: the later FILL published");
            assert!(fleet.tear_down(0, serving), "premise: the owner shut down");
        }
        ran
    });
    let report = played.expect("a run inside the limits");
    println!("{}", report.summary());
    report
}

/// The loss of an owner whose FILL the shard record certifies: the next owner owes that FILL. A load that drops it
/// fails the sweep, with no FILL joined behind it and with one, and a load that brings it back earns the run's credit.
/// A FILL whose block never landed is owed by nobody, so the run earns its credit with a load that drops inserts and
/// with one that applies them.
#[test]
fn a_lost_owner_s_certified_fill_is_owed_by_the_next_load_and_an_unwritten_one_is_not() {
    let drops = Some(DeltaReplayPlant::DropInserts);
    let short = Verdict::Fail(oracles::UNSERVED, "shard 1 served 7 of 8".into());
    for later in [false, true] {
        let dropped = host_loss_behind_a_fill(true, drops, later);
        assert_eq!(dropped.verdicts.retained, short, "a later FILL: {later}");
        assert_ne!(dropped.credit(), Verdict::Pass, "a later FILL: {later}");
    }
    let restored = host_loss_behind_a_fill(true, None, false);
    assert_eq!(restored.credit(), Verdict::Pass, "{}", restored.summary());
    let sweep = restored.shards[0].recoveries.last().map(|last| last.sweep);
    assert_eq!(
        sweep,
        Some(Some((8, 8))),
        "the FILL beside the seven objects"
    );
    for plant in [None, drops] {
        let unwritten = host_loss_behind_a_fill(false, plant, false);
        assert_eq!(unwritten.credit(), Verdict::Pass, "{plant:?}");
    }
}
