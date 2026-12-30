//! What a warm start installs behind a later capture pass of one tenure, row for row. In the first history the pass
//! ahead of the loaded one was dropped in its walk, and in the second a FILL and an INVALIDATE fall between two visits
//! of the loaded pass's own walk. Each control plants its fault in a copy of the media.

use super::*;
use crate::host::duties::capture::{Pass, Unpublished};
use crate::host::duties::capture_tests::{capture_duties_under, policy_sized};
use crate::host::duties::tests::fill_step;
use crate::storage::CaptureEntry;
use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
use crate::storage::warm_read::{canonical, member_rows, next_block, walk_at};
use crate::storage::warm_sim::{
    SuffixRecord, block_unit, range_records, region, whole_block_records,
};
use crate::storage::{AllocationId, Crc32c};

/// What a warm start left on its owner's storage and answered to a GET of each key.
#[derive(Debug)]
struct Loaded {
    warm: bool,
    named: Option<NamedCheckpoint>,
    rows: Vec<CaptureEntry>,
    served: BTreeMap<u8, Got>,
}

fn loaded_on(mut stage: Stage<'_>) -> Loaded {
    let owner = stage.owner.as_mut().expect("a Live stage holds its owner");
    let warm = owner.warm_committed();
    let named = crate::host::serve::named_read(owner).and_then(|read| read.value().checkpoint);
    let rows = member_rows(stage.storage);
    let Opened::Live { served, .. } = read_keys(stage) else {
        panic!("the loaded tenure ended ahead of its last GET");
    };
    Loaded {
        warm,
        named,
        rows,
        served,
    }
}

/// The rows of a warm load against the rows that the history left, both in canonical order.
fn rows_differ(loaded: &[CaptureEntry], expected: &[CaptureEntry]) -> Result<(), String> {
    let beyond = |these: &[CaptureEntry], those: &[CaptureEntry]| -> Vec<CaptureEntry> {
        let apart = these.iter().filter(|row| !those.contains(row));
        apart.cloned().collect()
    };
    match loaded == expected {
        true => Ok(()),
        false => Err(format!(
            "the warm load installs {:?} beyond the expected rows and lacks {:?}",
            beyond(loaded, expected),
            beyond(expected, loaded)
        )),
    }
}

fn served_of(held: &Held) -> BTreeMap<u8, Got> {
    let got = |n: u8| {
        held.get(&n)
            .map_or(Got::Missing, |bytes| Got::Bytes(bytes.clone()))
    };
    KEYS.map(|n| (n, got(n))).collect()
}

fn slot_of(row: &CaptureEntry) -> usize {
    AllocationId::of_record_tag(row.allocation).slot_index()
}

fn object_of(row: &CaptureEntry) -> u8 {
    let mut objects = KEYS;
    let of = objects.find(|n| object_key(*n) == row.key);
    of.expect("a row of the case's keys")
}

/// Whether `row` takes no slot and no extent of a row of `others` under another key.
fn stands_apart(row: &CaptureEntry, others: &[CaptureEntry]) -> bool {
    let apart = |other: &CaptureEntry| {
        slot_of(other) != slot_of(row) && other.extents.iter().all(|at| !row.extents.contains(at))
    };
    (others.iter()).all(|other| other.key == row.key || apart(other))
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
        let policy = policy_sized(NEVER, (1 << 12, 1 << 12), 1 << 12).walking(1);
        let mut duties = capture_duties_under(&stage, policy.unwrap());
        let (storage, store) = (stage.storage, stage.store.clone());
        let (mut held, mut expected) = (warm_objects(), Vec::new());
        let mut saved = None::<(u8, CaptureEntry)>;
        let (mut filling, mut filled, mut removed): (Filling<'_>, _, _) = (None, false, None);
        let mut ends = Vec::new();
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
                        capture.publish_due = true;
                    }
                    (Pass::Idle, 1) => capture.publish_due = true,
                    (Pass::Walking { counter, cut }, 1) if !cut.is_empty() && saved.is_none() => {
                        let (walking, cursor) = walk_at(storage).expect("a pass in its walk");
                        let ahead = expected.iter().find(|row| slot_of(row) >= cursor);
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
                        saved = Some((n, row));
                        (capture.dropped, capture.publish_due) = (true, false);
                    }
                    (Pass::Idle, 2) if !filled => {
                        assert_eq!(walk_at(storage), None);
                        filled = fill_step(owner, storage, &mut filling, FRESH) == Some(Ok(()));
                        if filled {
                            let fresh = member_rows(storage).into_iter();
                            expected.extend(fresh.filter(|row| row.key == object_key(FRESH)));
                            held.insert(FRESH, content(FRESH, FRESH));
                        }
                    }
                    (Pass::Idle, 2) if removed.is_none() => {
                        let n = *held.keys().next().expect("a member that still stands");
                        remove(n, &mut expected, &mut held);
                        (removed, capture.publish_due) = (Some(n), true);
                    }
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
        let saved = saved.expect("a saved row");
        assert!(
            stands_apart(&saved.1, &expected),
            "premise: the fresh fill took neither the slot nor an extent of the saved row: {saved:?}, {expected:?}"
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
    assert_eq!((loaded.warm, loaded.named), (true, Some(left.named)));
    assert_eq!(rows_differ(&loaded.rows, &left.expected), Ok(()));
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
    use crate::failover::records::FIRST_SLOT_UNIT;
    let (store, media) = (copied_store(&volume.0), copied_media(&volume.1));
    let record = stored_record(&store);
    let named = record.checkpoint.expect("a named checkpoint");
    let checkpoint = Checkpoint {
        shard: record.shard,
        session: named.session,
        capture: named.capture,
    };
    let mut set = PossiblyNamed::new((record.shard, named.session), layout(), None);
    let stage = StagedCheckpoint::new(
        (
            Crc32c::detect(),
            crate::storage::volume_fixture::block_write(),
        ),
        &mut set,
        (checkpoint, rows),
        &EngineBudget::unlimited(),
    )
    .expect("the rows fit a slot");
    assert_eq!(stage.units().len() as u32, named.units, "premise");
    let slot = FIRST_SLOT_UNIT + u64::from(named.slot) * u64::from(layout().slot_units);
    for (at, unit) in (slot as usize..).zip(stage.units()) {
        media.borrow_mut()[at * IO_UNIT..(at + 1) * IO_UNIT].copy_from_slice(&unit[..]);
    }
    (store, media)
}

#[test]
fn control_a_stage_that_keeps_the_dropped_walk_s_saved_row_installs_a_member_removed_ahead_of_its_cut()
 {
    let left = behind_a_pass_dropped_in_its_walk();
    let (_, saved) = &left.saved;
    assert!(
        left.expected.iter().all(|row| row.key != saved.key) && stands_apart(saved, &left.expected),
        "premise: the saved row's key, slot and extents are free: {saved:?} beside {:?}",
        left.expected
    );
    let clean = restarted_over(&restaged_as(&left.volume, &left.expected));
    assert!(clean.warm, "premise: the test's own stage loads warm");
    assert_eq!(rows_differ(&clean.rows, &left.expected), Ok(()));
    let kept = [&left.expected[..], std::slice::from_ref(saved)].concat();
    let planted = restarted_over(&restaged_as(&left.volume, &kept));
    assert!(planted.warm, "premise: the planted stage loads warm");
    let failure = rows_differ(&planted.rows, &left.expected).expect_err(
        "control: a stage that keeps the dropped walk's saved row installs a member that was removed ahead of its cut",
    );
    let wrong = format!(
        "the warm load installs {:?} beyond the expected rows and lacks []",
        [saved]
    );
    assert_eq!(failure, wrong);
}

/// What a walk of the sweep's tenure reached, noted once a turn behind the duties' own turn.
#[derive(Clone, Debug, Default)]
pub(super) struct Notes {
    /// The own suffix's start in the record at the tenure's opening.
    opened: Option<u64>,
    turns: Vec<Noted>,
    /// Each acknowledged mutation's key with the row the key had behind it.
    rows: Vec<(u8, Option<CaptureEntry>)>,
    /// Each checkpoint of the tenure as the record first named it, with the record's cut and the own suffix's start.
    published: Vec<(NamedCheckpoint, u64, u64)>,
    /// Each block of the own suffix as the media held it on the turn that found it durable, by its LSN.
    blocks: BTreeMap<u64, Vec<u8>>,
    /// The number that the log's next record takes.
    next: u64,
}

#[derive(Clone, Debug)]
struct Noted {
    /// The counter of the pass in flight and the first slot its walk had not visited.
    walk: Option<(u32, usize)>,
    rows: Vec<CaptureEntry>,
}

impl Notes {
    pub(super) fn turned(
        &mut self,
        storage: &Storage<TestPlatform>,
        (record, session): (&ShardRecord, u64),
        media: &Media,
    ) {
        let own = (record.ancestry.as_slice().iter()).find(|suffix| suffix.session == session);
        let Some(own) = own else { return };
        let opened = *self.opened.get_or_insert(own.start);
        self.turns.push(Noted {
            walk: walk_at(storage),
            rows: member_rows(storage),
        });
        if let Some(named) = record.checkpoint.filter(|named| named.session == session)
            && self
                .published
                .last()
                .is_none_or(|(last, ..)| *last != named)
        {
            self.published.push((named, record.cut, own.start));
        }
        let read = storage.with_suffix(|log| (log.durable(), log.next_seq()));
        let (durable, seq) = read.expect("the capture mutex is free");
        self.next = seq;
        let next = self
            .blocks
            .last_key_value()
            .map_or(opened, |(lsn, _)| lsn + 1);
        for lsn in next..durable {
            self.blocks.insert(lsn, unit_at(media, lsn));
        }
    }

    /// Adds the row that the last mutation of `acked` left its key, once for each mutation.
    pub(super) fn changed(&mut self, storage: &Storage<TestPlatform>, acked: &[Mutation]) {
        if self.rows.len() == acked.len() {
            return;
        }
        assert_eq!(self.rows.len() + 1, acked.len(), "a turn makes one change");
        let (Mutation::Fill(n, _) | Mutation::Invalidate(n)) = acked[self.rows.len()];
        let row = member_rows(storage)
            .into_iter()
            .find(|row| row.key == object_key(n));
        self.rows.push((n, row));
    }

    /// The rows behind the whole ledger, from the rows at the opening and each change's row.
    fn expected(&self) -> Vec<CaptureEntry> {
        let base = self.turns.first().map_or(&[][..], |noted| &noted.rows);
        let mut rows: BTreeMap<[u8; 32], CaptureEntry> =
            base.iter().map(|row| (row.key, row.clone())).collect();
        for (n, row) in &self.rows {
            match row {
                Some(row) => rows.insert(object_key(*n), row.clone()),
                None => rows.remove(&object_key(*n)),
            };
        }
        canonical(rows.into_values().collect())
    }

    /// The rows that a FILL installed and the rows that an INVALIDATE removed between two visits of the walk of pass
    /// `counter`: the walk had visited a slot ahead of each change and visited another behind it.
    fn between_visits(&self, counter: u32) -> (Vec<CaptureEntry>, Vec<CaptureEntry>) {
        let (mut filled, mut removed) = (Vec::new(), Vec::new());
        for (at, turn) in self.turns.windows(2).enumerate() {
            let cursor = |noted: &Noted| {
                let walk = noted.walk.filter(|(pass, _)| *pass == counter);
                walk.map(|(_, cursor)| cursor)
            };
            let (Some(from), Some(_)) = (cursor(&turn[0]), cursor(&turn[1])) else {
                continue;
            };
            let goes_on = (self.turns[at + 1..].iter()).any(|noted| cursor(noted) > Some(from));
            if from == 0 || !goes_on {
                continue;
            }
            let [ahead, behind] = [&turn[0].rows, &turn[1].rows];
            let stands = |row: &CaptureEntry| behind.iter().any(|other| other.key == row.key);
            filled.extend(behind.iter().filter(|row| !ahead.contains(row)).cloned());
            removed.extend(ahead.iter().filter(|row| !stands(row)).cloned());
        }
        (filled, removed)
    }
}

fn unit_at(media: &Media, lsn: u64) -> Vec<u8> {
    let at = block_unit(lsn) as usize * IO_UNIT;
    media.borrow()[at..at + IO_UNIT].to_vec()
}

const TURNED: Shape = Shape {
    cover: true,
    replace: true,
    ahead: true,
    least: 42,
    sealing: true,
    walk: Some(4),
    ..PLAIN
};

/// A volume that a power cut left behind the third Publish of the tenure that `seed` draws, of shared reach, where the
/// tenure reached the history of [`Turned`] as `wanted`. At the cut the record names the third checkpoint, nothing
/// waits and the whole ledger is durable.
fn turned_from(seed: u64, wanted: impl Fn(&Turned) -> bool) -> Option<Turned> {
    let run = |cut: Option<(u64, u64)>| {
        let (mut choices, mut fills) = (Choices::of(seed), 0);
        let (held, start) = (warm_objects(), Start::Owner);
        let base = warm_volume_certified(0);
        tenure(base, &held, &mut choices, &mut fills, TURNED, &start, cut)
    };
    let whole = run(None).unwrap_or_else(|failure| panic!("seed {seed}: {failure}"));
    let settled = |left: &Left| {
        let published = &left.notes.published;
        published.len() == 3
            && left.record.checkpoint == published.last().map(|(named, ..)| *named)
            && left.waiting.is_empty()
            && left.pending.is_none()
            && left.durable == left.acked.len()
    };
    (1..=whole.rounds - whole.first)
        .rev()
        .filter_map(|round| run(Some((round, 0))).ok())
        .take_while(|left| left.notes.published.len() >= 3)
        .filter(settled)
        .find_map(|left| turned_by(left).filter(&wanted))
}

/// A cut volume whose tenure reached each event of the second history.
struct Turned {
    left: Left,
    session: u64,
    /// The end of the own suffix that the cut left durable.
    durable: u64,
    /// The rows that a FILL installed between two visits of the third pass's walk and that stand at the cut, and the
    /// keys that an acknowledged INVALIDATE took between two visits of it.
    filled: Vec<CaptureEntry>,
    removed: Vec<u8>,
    /// Two LSNs a region apart whose blocks the tenure wrote to one unit, the later one in the loaded suffix.
    reused: (u64, u64),
    /// A row whose INSERT stands below the third cut, with the LSN of that INSERT's block, and whose key left below that
    /// cut under no coverage page, where the tenure left one.
    gone: Option<(u64, CaptureEntry)>,
}

/// Two LSNs a region apart whose blocks the tenure wrote to one unit, the later one in the suffix that a load reads.
fn reused_unit(left: &Left, (session, durable): (u64, u64)) -> Option<(u64, u64)> {
    let whole = |bytes: &[u8], lsn: u64| whole_block_records(bytes, session, lsn);
    (left.record.cut..durable).find_map(|later| {
        let earlier = later.checked_sub(region())?;
        whole(left.notes.blocks.get(&earlier)?, earlier)?;
        whole(&unit_at(&left.media, later), later)?;
        Some((earlier, later))
    })
}

/// The last INSERT below the record's cut whose key left below that cut under no coverage page and whose slot and
/// extents stand free among the ledger's rows, with its block's LSN.
fn gone_below_the_cut(left: &Left, (session, durable): (u64, u64)) -> Option<(u64, CaptureEntry)> {
    let expected = left.notes.expected();
    let suffix = range_records(&left.media.borrow(), session, left.record.cut..durable);
    let in_the_suffix = |key: [u8; 32]| {
        suffix.iter().any(|record| match record {
            SuffixRecord::Insert(new) => new.key == key,
            SuffixRecord::Remove { identity, .. } => identity.key == key,
            SuffixRecord::Replace { old, new, .. } => old.key == key || new.key == key,
            SuffixRecord::Move(_) => false,
        })
    };
    let free = |row: &CaptureEntry| {
        let n = object_of(row);
        !(left.covers.contains(&n) || left.paged.contains(&n))
            && !in_the_suffix(row.key)
            && expected.iter().all(|other| other.key != row.key)
            && stands_apart(row, &expected)
    };
    let below = left.notes.blocks.range(..left.record.cut).rev();
    below.into_iter().find_map(|(&lsn, bytes)| {
        let records = whole_block_records(bytes, session, lsn)?;
        records.into_iter().find_map(|record| match record {
            SuffixRecord::Insert(new) if free(&new) => Some((lsn, new)),
            _ => None,
        })
    })
}

fn turned_by(left: Left) -> Option<Turned> {
    let named = left.record.checkpoint?;
    let (session, durable) = (named.session, left.own?.1);
    let (mut filled, removed) = left.notes.between_visits(named.capture);
    let expected = left.notes.expected();
    filled.retain(|row| expected.contains(row));
    let mut removed: Vec<u8> = removed.iter().map(object_of).collect();
    removed.retain(|n| left.covers_acked.contains(n));
    if filled.is_empty() || removed.is_empty() {
        return None;
    }
    Some(Turned {
        session,
        durable,
        filled,
        removed,
        reused: reused_unit(&left, (session, durable))?,
        gone: gone_below_the_cut(&left, (session, durable)),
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
        "premise: {count} of {SEEDS} seeds reach a FILL and an acknowledged INVALIDATE between two visits of the third \
         walk and a journal unit written again in the loaded suffix, as the case wants them"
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

/// Holds the history of `turned` to each event it reached and the load behind its takeover to the tenure's ledger.
fn judged_by_the_ledger(turned: &Turned) {
    let left = &turned.left;
    let published = &left.notes.published[..];
    let &[(first, ..), (second, ..), (third, cut, start)] = published else {
        panic!("premise: three publications: {published:?}");
    };
    assert_eq!(left.record.checkpoint, Some(third), "premise");
    assert!(
        first.slot == third.slot
            && first.capture < second.capture
            && second.capture < third.capture,
        "the third checkpoint goes into the slot of the first: {published:?}"
    );
    let opened = left.notes.opened.expect("the tenure's suffix opened");
    assert!(
        start > opened && left.record.cut == cut,
        "the own suffix starts at {start} in the record, behind its opening at {opened}"
    );
    let (earlier, later) = turned.reused;
    assert_eq!(
        (later - earlier, block_unit(later)),
        (region(), block_unit(earlier)),
        "one journal unit held two blocks of the tenure"
    );
    assert!((cut..turned.durable).contains(&later));
    assert!(!turned.filled.is_empty() && !turned.removed.is_empty());
    let expected = left.notes.expected();
    let state = state_after(&warm_objects(), &left.acked, left.acked.len());
    let keys: Vec<[u8; 32]> = state.keys().map(|n| object_key(*n)).collect();
    assert!(
        expected.len() == keys.len() && expected.iter().all(|row| keys.contains(&row.key)),
        "premise: the ledger's rows are of the keys that stand"
    );
    let loaded = taken_over_rows(&left.store, &left.media);
    assert_eq!((loaded.warm, loaded.named), (true, Some(third)));
    assert_eq!(rows_differ(&loaded.rows, &expected), Ok(()));
    assert!(
        turned.filled.iter().all(|row| loaded.rows.contains(row))
            && (turned.removed.iter()).all(|n| loaded.served[n] == Got::Missing),
        "the FILL between two visits stands and the INVALIDATE between two visits holds"
    );
    assert_eq!(loaded.served, served_of(&state));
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
    let turned = turned_tenures(1, |turned| turned.gone.is_some()).remove(0);
    judged_by_the_ledger(&turned);
    let (left, durable) = (&turned.left, turned.durable);
    let (lsn, gone) = turned.gone.as_ref().expect("a row that left");
    let own = *left.record.ancestry.as_slice().last().expect("a suffix");
    assert!(
        *lsn < left.record.cut && own.session == turned.session && durable < own.end,
        "premise: the INSERT of block {lsn} stands below the cut, and the record reserves block {durable}: {own:?}"
    );
    let media = copied_media(&left.media);
    let at = block_unit(durable) as usize * IO_UNIT;
    let block = next_block(
        turned.session,
        (durable, left.notes.next),
        &SuffixRecord::Insert(gone.clone()),
    );
    media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&block);
    let planted = taken_over_rows(&left.store, &media);
    assert!(planted.warm, "premise: the planted input loads warm");
    let expected = left.notes.expected();
    let failure = rows_differ(&planted.rows, &expected).expect_err(
        "control: a replay handed an INSERT from below the third cut installs a row that left ahead of that cut",
    );
    let wrong = format!(
        "the warm load installs {:?} beyond the expected rows and lacks []",
        [gone]
    );
    assert_eq!(failure, wrong);
}
