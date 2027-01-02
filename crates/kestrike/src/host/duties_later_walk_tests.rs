//! What a warm start installs behind a later capture pass of one tenure, row for row. In the first history the pass
//! ahead of the loaded one was dropped in its walk, and in the second a FILL and an INVALIDATE fall between two visits
//! of the loaded pass's own walk. Each control plants its fault in a copy of the media.

use super::*;
use crate::host::duties::capture::{Pass, Unpublished};
use crate::host::duties::capture_tests::capture_duties_under;
use crate::host::duties::roll_tests::own_suffix;
use crate::host::duties::tests::fill_step;
use crate::storage::checkpoint::Checkpoint;
use crate::storage::warm_read::{
    block_decodes, canonical, member_rows, next_block, side_list_holds, walk_at,
};
use crate::storage::warm_sim::{
    SuffixRecord, block_unit, checkpoint_entries, invalidation_of, range_records, region,
    whole_block_records,
};
use crate::storage::{CaptureEntry, ExtentLocator};

/// What a warm start left on its owner's storage and answered to a GET of each key.
#[derive(Debug)]
struct Loaded {
    warm: bool,
    /// The shard record that the start loaded from, and the rows that the checkpoint it names holds with no suffix
    /// replayed.
    record: ShardRecord,
    staged: Vec<CaptureEntry>,
    rows: Vec<CaptureEntry>,
    served: BTreeMap<u8, Got>,
}

fn loaded_on(mut stage: Stage<'_>) -> Loaded {
    let owner = stage.owner.as_mut().expect("a Live stage holds its owner");
    let read = crate::host::serve::named_read(owner).expect("the start read its record");
    let record = *read.value();
    let named = record.checkpoint.expect("the record names a checkpoint");
    let staged = checkpoint_entries(stage.storage, &stage.media, (record.shard, named));
    let rows = member_rows(stage.storage);
    let Opened::Live { warm, served, .. } = read_keys(stage) else {
        panic!("the loaded tenure ended ahead of its last GET");
    };
    Loaded {
        warm,
        record,
        staged,
        rows,
        served,
    }
}

/// `Ok` where a warm load installed exactly the rows that the history left, both in canonical order, and otherwise the
/// rows it installed beyond them and the rows it lacks.
fn rows_match(
    loaded: &[CaptureEntry],
    expected: &[CaptureEntry],
) -> Result<(), (Vec<CaptureEntry>, Vec<CaptureEntry>)> {
    let beyond = |these: &[CaptureEntry], those: &[CaptureEntry]| {
        let apart = these.iter().filter(|row| !those.contains(row));
        apart.cloned().collect()
    };
    match loaded == expected {
        true => Ok(()),
        false => Err((beyond(loaded, expected), beyond(expected, loaded))),
    }
}

fn served_of(held: &Held) -> BTreeMap<u8, Got> {
    let got = |n: u8| {
        held.get(&n)
            .map_or(Got::Missing, |bytes| Got::Bytes(bytes.clone()))
    };
    KEYS.map(|n| (n, got(n))).collect()
}

fn object_of(row: &CaptureEntry) -> u8 {
    object_under(&row.key).expect("a row of the case's keys")
}

/// The payload units of `row`, counted from the payload's first.
fn units_of(row: &CaptureEntry) -> Vec<u64> {
    let extents = (row.extents.iter()).map(|bits| ExtentLocator::from_bits(*bits));
    let spans = extents.map(|at| (at.start_unit()..).take(at.len_units() as usize));
    spans.flatten().collect()
}

/// Whether no row of `others` holds the key, the slot or a payload unit of `row`.
fn stands_free(row: &CaptureEntry, others: &[CaptureEntry]) -> bool {
    let taken = units_of(row);
    others.iter().all(|other| {
        let shared = units_of(other).iter().any(|unit| taken.contains(unit));
        other.key != row.key && other.slot() != row.slot() && !shared
    })
}

struct Dropped {
    volume: (Shared, Media),
    named: NamedCheckpoint,
    /// The key and the row that the dropped pass saved, and the keys filled and removed behind that pass.
    saved: (u8, CaptureEntry),
    fresh: u8,
    removed: u8,
    expected: Vec<CaptureEntry>,
    held: Held,
}

fn behind_a_pass_dropped_in_its_walk() -> Dropped {
    use crate::host::duties::step_tests::{NEVER, settled_end};
    const FRESH: u8 = 9;
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(NEVER).walking(1).unwrap());
        let (storage, store) = (stage.storage, stage.store.clone());
        let (mut held, mut expected) = (warm_objects(), Vec::new());
        let mut saved = None::<(u8, CaptureEntry)>;
        let (mut filling, mut filled, mut removed): (Filling<'_>, _, _) = (None, false, None);
        let (mut ends, mut third, mut slots) = (Vec::new(), Vec::new(), 0);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let opened = duties.open == Open::Opened;
                let last = duties.pass_ends().last();
                ends.extend(last.filter(|end| ends.last() != Some(end)));
                let capture = duties.capture.as_mut().unwrap();
                let mut remove = |n: u8, expected: &mut Vec<CaptureEntry>, held: &mut Held| {
                    let mut budget = WorkBudget::new(1 << 20);
                    let done = owner.invalidate(&object_key(n), 4, &mut budget).unwrap();
                    assert!(done.removed.is_some(), "object {n} is resident");
                    expected.retain(|row| row.key != object_key(n));
                    held.remove(&n);
                };
                match (&capture.pass, ends.len()) {
                    (Pass::Idle, 0) if opened && expected.is_empty() => {
                        expected = member_rows(storage);
                        let mut keys: Vec<u8> = expected.iter().map(object_of).collect();
                        keys.sort_unstable();
                        assert!(
                            keys.iter().eq(held.keys()),
                            "the opening lists each object of the volume once: {keys:?}"
                        );
                        slots = (storage.pool_report().expect("a live pool").descriptor).slot_count;
                        capture.publish_due = true;
                    }
                    (Pass::Idle, 1) => capture.publish_due = true,
                    (Pass::Walking { counter, cut }, 1) if !cut.is_empty() && saved.is_none() => {
                        let (walking, cursor) = walk_at(storage).expect("a pass in its walk");
                        let ahead = expected.iter().find(|row| row.slot() >= cursor);
                        let row = ahead.expect("a member the walk has not visited").clone();
                        let n = object_of(&row);
                        assert_eq!(walking, *counter);
                        assert_eq!(storage.capture_side_len(*counter), Ok(0));
                        remove(n, &mut expected, &mut held);
                        assert_eq!(
                            storage.capture_side_len(*counter),
                            Ok(1),
                            "the pass saves the row of the member that left ahead of its visit"
                        );
                        assert!(
                            side_list_holds(storage, std::slice::from_ref(&row)),
                            "the side list holds the row that the member had: {row:?}"
                        );
                        saved = Some((n, row));
                        (capture.dropped, capture.publish_due) = (true, false);
                    }
                    (Pass::Idle, 2) if !filled => {
                        assert_eq!(walk_at(storage), None);
                        filled = fill_step(owner, storage, &mut filling, FRESH) == Some(Ok(()));
                        if filled {
                            let mut fresh = member_rows(storage);
                            fresh.retain(|row| row.key == object_key(FRESH));
                            assert_eq!(fresh.len(), 1, "the fill leaves its key one row: {fresh:?}");
                            expected.append(&mut fresh);
                            held.insert(FRESH, content(FRESH, FRESH));
                        }
                    }
                    (Pass::Idle, 2) if removed.is_none() => {
                        let n = *held.keys().next().expect("a member that still stands");
                        remove(n, &mut expected, &mut held);
                        (removed, capture.publish_due) = (Some(n), true);
                    }
                    (Pass::Walking { .. } | Pass::Walked { .. }, 2) => third.extend(walk_at(storage)),
                    (Pass::Idle, 3) if settled_end(storage).is_some() => {
                        expected = canonical(std::mem::take(&mut expected));
                        assert_eq!(
                            member_rows(storage),
                            expected,
                            "the members at the settled end: the four of the opening less the saved row's key and \
                             {removed:?}, and the fresh key {FRESH}"
                        );
                        ended.set(true);
                    }
                    _ => {}
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(served.teardown.is_ok(), "premise: the stop was clean");
        let published: Vec<_> = ends.iter().map(|end| end.published).collect();
        assert_eq!(
            published,
            [Ok(()), Err(Unpublished::Dropped), Ok(())],
            "premise: the second of three passes ended dropped: {ends:?}"
        );
        assert!(
            0 < ends[1].objects && ends[1].objects < ends[0].objects,
            "premise: the dropped pass copied a part of its snapshot: {ends:?}"
        );
        let named = stored_record(&store)
            .checkpoint
            .expect("a named checkpoint");
        assert_eq!(named.capture, ends[2].capture, "the record names the third");
        assert!(
            third.first() == Some(&(named.capture, 0))
                && third.last() == Some(&(named.capture, slots))
                && third.iter().all(|(counter, _)| *counter == named.capture)
                && (third.windows(2)).all(|at| at[0].1 <= at[1].1 && at[1].1 <= at[0].1 + 1),
            "the third walk goes from slot 0 to the end of the {slots} slots and passes none without a visit: {third:?}"
        );
        let saved = saved.expect("a saved row");
        assert!(
            stands_free(&saved.1, &expected),
            "premise: the saved row's key, slot and payload units are free: {saved:?} beside {expected:?}"
        );
        Dropped {
            volume: (stage.store.clone(), stage.media.clone()),
            named,
            saved,
            fresh: FRESH,
            removed: removed.expect("a removal ahead of the third walk"),
            expected,
            held,
        }
    })
}

fn restarted_over(volume: &(Shared, Media)) -> Loaded {
    let volume = (copied_store(&volume.0), copied_media(&volume.1));
    crate::host::serve::loop_tests::staged_over(volume, loaded_on)
}

#[test]
fn a_warm_start_behind_a_pass_dropped_in_its_walk_installs_the_rows_that_stood_at_the_next_pass_s_cut()
 {
    let left = behind_a_pass_dropped_in_its_walk();
    let loaded = restarted_over(&left.volume);
    assert_eq!(
        (loaded.warm, loaded.record.checkpoint),
        (true, Some(left.named))
    );
    assert_eq!(rows_match(&loaded.rows, &left.expected), Ok(()));
    let of = |n: u8| loaded.served[&n].clone();
    assert_eq!(
        [of(left.saved.0), of(left.removed), of(left.fresh)],
        [
            Got::Missing,
            Got::Missing,
            Got::Bytes(content(left.fresh, left.fresh))
        ],
        "the key the pass saved, the key removed behind it and the fresh key"
    );
    assert_eq!(loaded.served, served_of(&left.held));
}

/// A copy of `volume` whose named slot holds a stage of `rows` under the named checkpoint's own identity.
fn restaged_as(volume: &(Shared, Media), rows: &[CaptureEntry]) -> (Shared, Media) {
    use crate::storage::test_platform::plant_checkpoint;
    let (store, media) = (copied_store(&volume.0), copied_media(&volume.1));
    let record = stored_record(&store);
    let named = record.checkpoint.expect("a named checkpoint");
    let checkpoint = Checkpoint {
        shard: record.shard,
        session: named.session,
        capture: named.capture,
    };
    let write = crate::storage::volume_fixture::block_write();
    let place = (checkpoint, named.slot);
    let units = plant_checkpoint(&mut media.borrow_mut(), &layout(), write, place, rows);
    assert_eq!(
        units, named.units,
        "premise: the stage takes the named units"
    );
    (store, media)
}

#[test]
fn control_a_stage_that_keeps_the_dropped_walk_s_saved_row_installs_a_member_removed_ahead_of_its_cut()
 {
    let left = behind_a_pass_dropped_in_its_walk();
    let (_, saved) = &left.saved;
    let clean = restarted_over(&restaged_as(&left.volume, &left.expected));
    assert!(clean.warm, "premise: the test's own stage loads warm");
    assert_eq!(rows_match(&clean.rows, &left.expected), Ok(()));
    let kept = [&left.expected[..], std::slice::from_ref(saved)].concat();
    let planted = restarted_over(&restaged_as(&left.volume, &kept));
    assert!(planted.warm, "premise: the planted stage loads warm");
    let failure = rows_match(&planted.rows, &left.expected).expect_err(
        "control: a stage that keeps the dropped walk's saved row installs a member that was removed ahead of its cut",
    );
    assert_eq!(failure, (vec![saved.clone()], Vec::new()));
}

/// What the sweep's tenure reached, noted once a turn behind the duties' own turn.
#[derive(Debug, Default)]
pub(super) struct Notes {
    /// The own suffix's start in the record at the tenure's opening.
    opened: Option<u64>,
    turns: Vec<Noted>,
    /// Each acknowledged mutation's key with the row that it left the key: `None` behind an INVALIDATE.
    changes: Vec<(u8, Option<CaptureEntry>)>,
    /// Each checkpoint of the tenure as the record first named it, with the record's cut and the own suffix's start.
    published: Vec<(NamedCheckpoint, u64, u64)>,
    /// Each block of the own suffix as the media held it on the turn that found it durable, by its LSN.
    blocks: BTreeMap<u64, Vec<u8>>,
    /// The number that the log's next record takes.
    next: u64,
}

#[derive(Debug)]
struct Noted {
    /// The counter of the pass in flight and the first slot that its walk had not visited.
    walk: Option<(u32, usize)>,
    rows: Vec<CaptureEntry>,
    /// The changes made ahead of this note.
    changes: usize,
}

impl Notes {
    /// Notes a turn behind the duties' own turn and ahead of the mutation of the same turn. The mutation then falls
    /// between this note, whose cursor stands behind the last visit, and the next one. `Err` where the media does not hold
    /// a block that the log reports durable.
    pub(super) fn turned(
        &mut self,
        storage: &Storage<TestPlatform>,
        (record, session): (&ShardRecord, u64),
        media: &Media,
    ) -> Result<(), String> {
        let Some(own) = own_suffix(record, session) else {
            return Ok(());
        };
        let opened = *self.opened.get_or_insert(own.start);
        self.turns.push(Noted {
            walk: walk_at(storage),
            rows: member_rows(storage),
            changes: self.changes.len(),
        });
        let last = self.published.last().map(|(named, ..)| *named);
        if let Some(named) = record.checkpoint.filter(|named| named.session == session)
            && last != Some(named)
        {
            self.published.push((named, record.cut, own.start));
        }
        let read = storage.with_suffix(|log| (log.durable(), log.next_seq()));
        let (durable, seq) = read.expect("the capture mutex is free");
        self.next = seq;
        let noted = self.blocks.last_key_value();
        let next = noted.map_or(opened, |(lsn, _)| lsn + 1);
        assert!(
            durable.saturating_sub(next) <= region(),
            "premise: the media still holds each block that turned durable since the last note"
        );
        for lsn in next..durable {
            let block = unit_at(media, lsn);
            holds_block(&block, session, lsn)?;
            self.blocks.insert(lsn, block);
        }
        Ok(())
    }

    /// Adds the row that the last mutation of `acked` left its key, once for each mutation.
    pub(super) fn changed(&mut self, storage: &Storage<TestPlatform>, acked: &[Mutation]) {
        if self.changes.len() == acked.len() {
            return;
        }
        let at = self.changes.len();
        assert_eq!(at + 1, acked.len(), "a turn makes one change");
        let (Mutation::Fill(n, _) | Mutation::Invalidate(n)) = acked[at];
        let row = row_of(n, &member_rows(storage));
        assert_eq!(
            row.is_some(),
            matches!(acked[at], Mutation::Fill(..)),
            "premise: a FILL leaves its key a row and an INVALIDATE leaves none: {:?}",
            acked[at]
        );
        self.changes.push((n, row));
    }

    /// The rows behind the whole ledger, from the rows at the opening and each change's row.
    fn expected(&self) -> Vec<CaptureEntry> {
        let base = self.turns.first().map_or(&[][..], |noted| &noted.rows);
        let mut rows: BTreeMap<u8, CaptureEntry> = base
            .iter()
            .map(|row| (object_of(row), row.clone()))
            .collect();
        for (n, row) in &self.changes {
            match row {
                Some(row) => rows.insert(*n, row.clone()),
                None => rows.remove(n),
            };
        }
        canonical(rows.into_values().collect())
    }

    /// The rows that a FILL installed and the rows that an INVALIDATE took between two visits of the walk of pass
    /// `counter`: the walk had visited a slot ahead of the change and visited another behind it, and the key's row in
    /// the storage turned into the ledger's between the two notes around the change.
    fn between_visits(&self, counter: u32) -> (Vec<CaptureEntry>, Vec<CaptureEntry>) {
        let (mut filled, mut removed) = (Vec::new(), Vec::new());
        let cursor = |noted: &Noted| {
            let walk = noted.walk.filter(|(pass, _)| *pass == counter);
            walk.map(|(_, cursor)| cursor)
        };
        for (at, turn) in self.turns.windows(2).enumerate() {
            let (ahead, behind) = (&turn[0], &turn[1]);
            let from = cursor(ahead).filter(|from| *from > 0 && cursor(behind).is_some());
            let goes_on = (self.turns[at + 1..].iter()).any(|noted| cursor(noted) > from);
            if from.is_none() || !goes_on || behind.changes == ahead.changes {
                continue;
            }
            let (n, row) = &self.changes[ahead.changes];
            let stood = row_of(*n, &ahead.rows);
            if stood == *row || row_of(*n, &behind.rows) != *row {
                continue;
            }
            match row {
                Some(row) => filled.push(row.clone()),
                None => removed.extend(stood),
            }
        }
        (filled, removed)
    }
}

fn row_of(n: u8, rows: &[CaptureEntry]) -> Option<CaptureEntry> {
    rows.iter().find(|row| row.key == object_key(n)).cloned()
}

fn unit_at(media: &Media, lsn: u64) -> Vec<u8> {
    image_of(media, &[(u64::from(block_unit(lsn)), 1)])
}

/// The blocks of `session` that a load from `record` replays: from the later of the suffix's start and the record's
/// cut to the end of the reservation or of the region, and to the certified end where another session's suffix follows.
fn replayed_of(record: &ShardRecord, session: u64) -> Option<std::ops::Range<u64>> {
    let own = own_suffix(record, session)?;
    let start = own.start.max(record.cut);
    let end = own.end.min(own.start + region());
    let last = record.ancestry.as_slice().last();
    let closed = last.is_some_and(|last| last.session != session);
    Some(start..if closed { end.min(own.certified) } else { end })
}

/// `Err` with the unit and the LSN where `unit`, the bytes at the unit of block `lsn`, is not that block. The log has
/// reported the block durable.
fn holds_block(unit: &[u8], session: u64, lsn: u64) -> Result<(), String> {
    block_decodes(unit, session, lsn).map_err(|hole| {
        let at = block_unit(lsn);
        format!("unit {at} does not hold the durable block {lsn} of the tenure: {hole:?}")
    })
}

/// The first LSN from `from` on whose block of `session` does not stand whole on `media`. Each unit is read alone and
/// held to the shard, the session and the LSN of its block, so the end is not taken from the replay that a restart
/// runs. A block written under `BlockWrite::Sealed` does not decode here and reads as a hole.
pub(super) fn first_hole(media: &Media, session: u64, from: u64) -> u64 {
    let holed = |lsn: &u64| block_decodes(&unit_at(media, *lsn), session, *lsn).is_err();
    let mut lsns = from..=from + region();
    lsns.find(holed)
        .expect("a unit of the region holds the block of one LSN alone")
}

const TURNED: Shape = Shape {
    cover: true,
    replace: true,
    ahead: true,
    least: 42,
    sealing: true,
    walk: Some(4),
    paged_from: 2,
    ..PLAIN
};

/// The counter of the tenure's third pass.
const THIRD: u32 = 3;

fn tenure_of(seed: u64, shape: Shape, cut: Option<(u64, u64)>) -> Left {
    let (mut choices, mut fills) = (Choices::of(seed), 0);
    let (held, start) = (warm_objects(), Start::Owner);
    let base = warm_volume_certified(0);
    tenure(base, &held, &mut choices, &mut fills, shape, &start, cut)
        .unwrap_or_else(|failure| panic!("seed {seed} cut {cut:?}: {failure}"))
}

/// A volume that a power cut left behind the third Publish of the tenure that `seed` draws, of shared reach, where the
/// tenure reached the history of [`Turned`] as `wanted`. At the cut each of the first three passes has published, the
/// record names the third's checkpoint, no write waits and no covered removal waits for its page, and the whole ledger
/// is durable.
fn turned_from(seed: u64, wanted: impl Fn(&Turned) -> bool) -> Option<Turned> {
    let run = |cut| tenure_of(seed, TURNED, cut);
    let settled = |left: &Left| {
        let published = &left.notes.published;
        left.cut
            && left.ended.is_none()
            && published
                .iter()
                .map(|(named, ..)| named.capture)
                .eq(1..=THIRD)
            && left.record.checkpoint == published.last().map(|(named, ..)| *named)
            && left.waiting.is_empty()
            && left.queued == 0
            && (left.covers.iter()).all(|n| left.covers_acked.contains(n))
            && left.pending.is_none()
            && left.durable == left.acked.len()
    };
    let whole = run(None);
    let (filled, removed) = whole.notes.between_visits(THIRD);
    if filled.is_empty() || removed.is_empty() {
        return None;
    }
    (1..=whole.rounds - whole.first)
        .rev()
        .map(|round| run(Some((round, 0))))
        .take_while(|left| left.notes.published.len() >= 3)
        .filter(settled)
        .find_map(|left| turned_by(seed, left).filter(&wanted))
}

/// A cut volume whose tenure reached each event of the second history.
struct Turned {
    seed: u64,
    left: Left,
    session: u64,
    /// The durable blocks of the tenure that a load from the cut's record replays.
    suffix: std::ops::Range<u64>,
    /// The rows that a FILL installed between two visits of the third walk and that stand at the cut, and the keys that
    /// an acknowledged INVALIDATE took between two visits of it. A covered key takes no later FILL, so the
    /// acknowledgment is of that INVALIDATE.
    filled: Vec<CaptureEntry>,
    removed: Vec<u8>,
    /// The row of one key of `removed`, by the tenure's own notes, whose absence rests on its REMOVE alone: no row that
    /// stands holds its key, its slot or a payload unit, a load would keep it by its deadline, and a page is over it in
    /// the store at the cut and none in `unpaged`.
    witness: CaptureEntry,
    /// A copy of the store whose coverage pages stand as they were first written.
    unpaged: Shared,
    /// Two LSNs a region apart whose blocks the tenure wrote to one unit, the later one in `suffix`.
    reused: (u64, u64),
    /// The last row of the ledger whose INSERT stands below the third cut, whose key left below that cut under no
    /// coverage page and whose slot and extents are free, with the LSN of that INSERT's block.
    gone: Option<(u64, CaptureEntry)>,
}

fn turned_by(seed: u64, left: Left) -> Option<Turned> {
    let session = left.record.checkpoint?.session;
    let suffix = {
        let (_, durable) = left.own?;
        let replayed = replayed_of(&left.record, session)?;
        replayed.start..replayed.end.min(durable)
    };
    let (mut filled, mut removed) = left.notes.between_visits(THIRD);
    let expected = left.notes.expected();
    filled.retain(|row| expected.contains(row));
    removed.retain(|row| left.covers_acked.contains(&object_of(row)));
    if filled.is_empty() || removed.is_empty() {
        return None;
    }
    for lsn in suffix.clone() {
        if let Err(hole) = holds_block(&unit_at(&left.media, lsn), session, lsn) {
            panic!("seed {seed}: at the cut, {hole}");
        }
    }
    let loaded = range_records(&left.media.borrow(), session, suffix.clone());
    let unpaged = copied_store(&left.store);
    first_pages(&unpaged);
    let first_paged = paged_in(&unpaged);
    let rests_on_its_remove = |row: &&CaptureEntry| {
        let n = object_of(row);
        left.paged.contains(&n)
            && !first_paged.contains(&n)
            && stands_free(row, &expected)
            && (expected.iter()).any(|stood| stood.deadline_ns <= row.deadline_ns)
    };
    let witness = removed.iter().find(rests_on_its_remove)?.clone();
    let whole = |bytes: &[u8], lsn: u64| whole_block_records(bytes, session, lsn);
    let reused = suffix.clone().find_map(|later| {
        let earlier = later.checked_sub(region())?;
        whole(left.notes.blocks.get(&earlier)?, earlier)?;
        whole(&unit_at(&left.media, later), later)?;
        Some((earlier, later))
    })?;
    let named_in_the_suffix = |key: [u8; 32]| {
        loaded.iter().any(|record| match record {
            SuffixRecord::Insert(new) => new.key == key,
            SuffixRecord::Remove { identity, .. } => identity.key == key,
            SuffixRecord::Replace { old, new, .. } => old.key == key || new.key == key,
            SuffixRecord::Short { new, .. } => new.as_ref().is_some_and(|new| new.key == key),
            SuffixRecord::Move(_) => false,
        })
    };
    let free = |n: u8, row: &CaptureEntry| {
        !left.covers.contains(&n)
            && !left.paged.contains(&n)
            && !named_in_the_suffix(row.key)
            && stands_free(row, &expected)
    };
    let inserted = |row: &CaptureEntry| {
        let insert = SuffixRecord::Insert(row.clone());
        let mut below = left.notes.blocks.range(..suffix.start);
        let of = below.find(|(lsn, bytes)| {
            whole(bytes, **lsn).is_some_and(|records| records.contains(&insert))
        });
        of.map(|(lsn, _)| *lsn)
    };
    let gone = left.notes.changes.iter().rev().find_map(|(n, row)| {
        let row = row.as_ref().filter(|row| free(*n, row))?;
        Some((inserted(row)?, row.clone()))
    });
    Some(Turned {
        seed,
        session,
        suffix,
        filled,
        removed: removed.iter().map(object_of).collect(),
        witness,
        unpaged,
        reused,
        gone,
        left,
    })
}

/// The schedule of a seed moves with the duties, so the seeds that reach the history are searched for and not pinned.
const SEEDS: u64 = 256;

/// The volumes of the first `count` seeds whose tenure reached the history as `wanted`.
fn turned_tenures(count: usize, wanted: impl Fn(&Turned) -> bool) -> Vec<Turned> {
    let reached = |seed| turned_from(seed, &wanted);
    let found: Vec<Turned> = crate::host::serve::tests::inline(|| {
        let seeds = 1..=SEEDS;
        seeds.filter_map(reached).take(count).collect()
    });
    assert_eq!(
        found.len(),
        count,
        "premise: {count} of {SEEDS} seeds reach a cut with no write and no covered removal waiting, a FILL and an \
         acknowledged INVALIDATE between two visits of the third walk, a removed key whose absence rests on its REMOVE \
         alone, and a journal unit written again in the loaded suffix, as the case wants them"
    );
    found
}

/// What a start loads from a copy of the volume behind the standby's takeover of it.
fn taken_over_rows(store: &Shared, media: &Media) -> Loaded {
    use crate::host::recover_tests::Identity;
    let (store, media) = (copied_store(store), copied_media(media));
    let registry = crate::host::recover_tests::own_holds();
    crate::host::serve::tests::inline(|| {
        crate::host::serve::loop_tests::take_over(&registry, &media, &store);
        staged_restart_as(Identity::standby(), ((store, media), registry), loaded_on)
    })
}

/// Whether `records`, in the order of their blocks, hold the INSERT of `row` ahead of its REMOVE; `None` where they
/// exclude the row by another record than the one REMOVE of its INVALIDATE, more than once or not at all.
fn removed_once(row: &CaptureEntry, records: &[SuffixRecord]) -> Option<bool> {
    let invalidation = invalidation_of(row);
    let SuffixRecord::Remove { identity: gone, .. } = &invalidation else {
        unreachable!("an invalidation is a REMOVE");
    };
    let excludes = |record: &SuffixRecord| match record {
        SuffixRecord::Remove { identity: old, .. } | SuffixRecord::Replace { old, .. } => {
            old == gone
        }
        _ => false,
    };
    let inserts = |record: &SuffixRecord| match record {
        SuffixRecord::Insert(new) | SuffixRecord::Replace { new, .. } => new == row,
        _ => false,
    };
    let at = records.iter().position(excludes)?;
    let sole = records[at] == invalidation && !records[at + 1..].iter().any(excludes);
    sole.then(|| records[..at].iter().any(inserts))
}

/// Holds the history of `turned` to each event it reached, and the load behind its takeover to the tenure's ledger. A
/// second takeover and load run over a copy of the store whose coverage pages stand as they were first written. The
/// code leaves no such store, since a page commits ahead of the acknowledgment: that load checks that the replay keeps
/// the removed key out with no page to hide it.
fn judged_by_the_ledger(turned: &Turned) {
    let Turned { left, suffix, .. } = turned;
    println!(
        "seed {}, cut {} rounds behind the first",
        turned.seed,
        left.rounds - left.first
    );
    let published = &left.notes.published[..];
    let &[(first, ..), (second, ..), (third, cut, start)] = published else {
        panic!("premise: three publications: {published:?}");
    };
    assert_eq!(
        (left.record.checkpoint, third.capture),
        (Some(third), THIRD)
    );
    assert!(
        first.slot == third.slot && second.slot != first.slot,
        "the third checkpoint goes into the slot that the first left: {published:?}"
    );
    let opened = left.notes.opened.expect("the tenure's suffix opened");
    let own = own_suffix(&left.record, turned.session).expect("the tenure's suffix at the cut");
    assert!(
        start > opened && (cut, start) == (left.record.cut, own.start),
        "the own suffix starts at {start} in the record, behind its opening at {opened}"
    );
    let (earlier, later) = turned.reused;
    let whole = |bytes: &[u8], lsn| whole_block_records(bytes, turned.session, lsn).is_some();
    assert!(
        block_unit(earlier) == block_unit(later)
            && whole(&left.notes.blocks[&earlier], earlier)
            && whole(&unit_at(&left.media, later), later),
        "one journal unit held block {earlier} of the tenure and holds its block {later}"
    );
    let expected = left.notes.expected();
    let state = state_after(&warm_objects(), &left.acked, left.acked.len());
    assert!(
        expected.len() == state.len()
            && (expected.iter()).all(|row| state.contains_key(&object_of(row))),
        "premise: the ledger's rows are of the keys that stand"
    );
    let lacks = format!(
        "seed {}, cut {}: the witness {:?} lacks its source row or its one REMOVE",
        turned.seed,
        left.rounds - left.first,
        turned.witness
    );
    let records = range_records(&left.media.borrow(), turned.session, suffix.clone());
    let inserted = removed_once(&turned.witness, &records).unwrap_or_else(|| panic!("{lacks}"));
    for store in [&left.store, &turned.unpaged] {
        let loaded = taken_over_rows(store, &left.media);
        assert_eq!((loaded.warm, loaded.record.checkpoint), (true, Some(third)));
        let replayed = replayed_of(&loaded.record, turned.session);
        assert!(
            (replayed.as_ref())
                .is_some_and(|lsns| lsns.start <= suffix.start && suffix.end <= lsns.end),
            "the start replays the blocks {replayed:?} of the tenure and not all of {suffix:?}, block {later} of the \
             unit written twice among them"
        );
        assert!(
            inserted || loaded.staged.contains(&turned.witness),
            "{lacks}"
        );
        assert_eq!(rows_match(&loaded.rows, &expected), Ok(()));
        assert!(
            turned.filled.iter().all(|row| loaded.rows.contains(row))
                && (turned.removed.iter()).all(|n| loaded.served[n] == Got::Missing),
            "the FILL between two visits stands and the INVALIDATE between two visits holds"
        );
        assert_eq!(loaded.served, served_of(&state));
    }
}

#[test]
fn a_takeover_behind_a_fill_and_an_invalidate_between_two_visits_of_a_third_walk_installs_the_ledger_s_rows()
 {
    for turned in turned_tenures(8, |_| true) {
        judged_by_the_ledger(&turned);
    }
}

#[test]
fn control_a_replay_handed_an_insert_from_below_the_third_cut_installs_a_row_that_left_ahead_of_it()
{
    // The block goes behind the durable end, so the record has to reserve one there.
    let reserved = |turned: &Turned| {
        let own = turned.left.record.ancestry.as_slice().last();
        own.is_some_and(|own| own.session == turned.session && turned.suffix.end < own.end)
    };
    let turned = turned_tenures(1, |turned| turned.gone.is_some() && reserved(turned)).remove(0);
    judged_by_the_ledger(&turned);
    let (left, end) = (&turned.left, turned.suffix.end);
    let (lsn, gone) = turned.gone.as_ref().expect("a row that left");
    let expected = left.notes.expected();
    assert!(
        *lsn < left.record.cut && row_of(object_of(gone), &expected).is_none(),
        "premise: the INSERT of block {lsn} stands below the cut and its key is free: {gone:?}"
    );
    let media = copied_media(&left.media);
    let at = block_unit(end) as usize * IO_UNIT;
    let insert = SuffixRecord::Insert(gone.clone());
    let block = next_block(turned.session, (end, left.notes.next), &insert);
    media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&block);
    let planted = taken_over_rows(&left.store, &media);
    assert!(planted.warm, "premise: the planted input loads warm");
    let failure = rows_match(&planted.rows, &expected).expect_err(
        "control: a replay handed an INSERT from below the third cut installs a row that left ahead of that cut",
    );
    assert_eq!(failure, (vec![gone.clone()], Vec::new()));
}

#[path = "duties_walk_removal_tests.rs"]
pub(super) mod walk_removal_tests;
