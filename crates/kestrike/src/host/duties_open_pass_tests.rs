//! Two members leave, or are written over, inside the walk of an open capture pass: one ahead of the walk's visit to
//! its slot and one behind it. The checkpoint that the pass publishes names the rows that stood at the pass's start,
//! and the journal alone holds what became of them. Each history cuts the tenure behind that Publish, and in a run of
//! its own ahead of it. The same host then starts warm, and every key is read.
//!
//! The owner's own eviction takes the two members of the first history, and while the same pass stands open a FILL of
//! another key takes the extent of each. In the second history a FILL of a later version replaces each of the two.
//! An eviction whose record is not durable may bring its entry back, and no case here covers that.

use super::*;
use crate::failover::records::Ancestry;
use crate::host::duties::step_tests::{NEVER, settled_end, step_duties};
use crate::host::duties::tests::fill_bytes_until;
use crate::storage::owner_fixture::try_reserve_version;
use crate::storage::warm_sim::{payload_unit, removal_of};

/// What becomes of the two members inside the walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    /// The owner evicts them, and no FILL follows.
    Evicted,
    /// The owner evicts them, and the FILLs of [`REFILLS`] take the extent of each.
    Refilled,
    /// A FILL of the member's own key replaces each, at a later version.
    Replaced,
}

/// The side of the pass's Publish on which the cut falls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Ahead,
    Behind,
}

/// Keys that no volume of these histories holds at the pass's start. The base volume has one free unit between two
/// objects, and the allocator gives the lowest of the single units first, so three FILLs take the two that the
/// evictions free.
const REFILLS: [u8; 3] = [9, 10, 11];

/// A cut volume whose tenure's one pass met the changes in its walk, each durable at the cut.
struct Crossed {
    name: String,
    side: Side,
    volume: (Shared, Media),
    /// The members at the pass's start, in [`canonical`] order.
    stood: Vec<CaptureEntry>,
    /// The rows that the two members had at the pass's start, the one ahead of the walk's visit first.
    old: Vec<CaptureEntry>,
    /// The rows of the FILLs, in the order of their publication.
    new: Vec<CaptureEntry>,
    /// The ledger of the changes, where an eviction stands as the INVALIDATE of its key: each leaves the key missing.
    acked: Vec<Mutation>,
    /// The members at the cut.
    rows: Vec<CaptureEntry>,
}

/// The row of the member that the owner's next eviction takes. The owner's hand picks it.
fn evicted(storage: &Storage<TestPlatform>) -> CaptureEntry {
    let mut stood = member_rows(storage);
    let took = (0..8).any(|_| {
        let step = storage.evict_step(&mut WorkBudget::new(1 << 16), |_, _| true);
        step.expect("the eviction step runs").commit.is_some()
    });
    assert!(took, "premise: the owner evicts a member");
    let left = member_rows(storage);
    stood.retain(|row| !left.contains(row));
    let [row] = &stood[..] else {
        panic!("premise: the eviction takes one member: {stood:?}");
    };
    row.clone()
}

/// Adds `row`, of a member that left with the walk's first slot not visited at `cursor`, to `old`.
fn left_at(
    storage: &Storage<TestPlatform>,
    cursor: usize,
    row: CaptureEntry,
    old: &mut Vec<CaptureEntry>,
) {
    assert_eq!(
        cursor <= row.slot(),
        old.is_empty(),
        "premise: the walk at slot {cursor} has yet to visit the first of the two and has visited the second: {row:?}"
    );
    old.push(row);
    assert!(
        side_list_holds(storage, &old[..1]),
        "the pass saves the row of the member that left ahead of its visit, and no other: {old:?}"
    );
}

/// Runs a tenure whose first pass meets `change` in its walk, and cuts its power at the start of the round behind the
/// turn that reached `side`.
fn crossed(change: Change, side: Side) -> Crossed {
    let name = format!("{change:?}, cut {side:?}");
    staged_over(warm_volume_certified(0), |mut stage| {
        let policy = policy_every(NEVER).walking(1).expect("a walk of one slot");
        let mut duties = step_duties(&stage, Some(policy));
        // A suffix step goes by each need of the log, as a deployed owner's does.
        duties.margin_only = false;
        let storage = stage.storage;
        let (store, media) = (stage.store.clone(), stage.media.clone());
        let (mut opened, mut stood) = (Vec::new(), Vec::new());
        let (mut old, mut new) = (Vec::new(), Vec::new());
        let (mut acked, mut rows, mut end) = (Vec::new(), Vec::new(), 0);
        let (mut pass, mut filling): (Option<PassOf>, Filling<'_>) = (None, None);
        let (due, kept) = (Cell::new(false), RefCell::new(None::<CutVolume>));
        stage.serve_until(
            |rounds, turn, stop| {
                if due.get() && kept.borrow().is_none() {
                    let cut = cut_power((&store, &media), &RefCell::default(), &rounds.control, PLAIN, (turn, 0));
                    kept.replace(Some(cut.expect("the capture holds each waiting write")));
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if due.get() {
                    return None;
                }
                let exit = duties.turn(owner, now);
                tick_fills(storage, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                // The first reading falls in the turn that opened the tenure, ahead of each FILL's reservation. The last
                // one falls in the turn that began the pass, ahead of each change of this history.
                if pass.is_none() {
                    stood = member_rows(storage);
                    stood.sort_by_key(CaptureEntry::slot);
                    if opened.is_empty() {
                        assert!(
                            !stood.is_empty(),
                            "premise: {name}: the first reading of the tenure's opening holds rows"
                        );
                        opened.clone_from(&stood);
                    }
                }
                let capture = duties.capture.as_mut().expect("the duties capture");
                let session = owner.tenure().get();
                let running = counter_of(&capture.pass).map(|counter| (session, counter));
                pass = pass.or(running);
                let walk = match &capture.pass {
                    Pass::Walking { cut, .. } if !cut.is_empty() => walk_at(storage),
                    _ => None,
                };
                if let Some((_, cursor)) = walk
                    && change != Change::Replaced
                    && old.len() < 2
                {
                    let row = evicted(storage);
                    acked.push(Mutation::Invalidate(object_of(&row)));
                    left_at(storage, cursor, row, &mut old);
                }
                let named = stored_record(&store).checkpoint;
                let named = named.map(|named| (named.session, named.capture));
                let ledger = storage.pool_report().and_then(|report| report.ledger);
                let returned = ledger.expect("a live pool").slots.retired == 0;
                let next = match change {
                    Change::Refilled if old.len() == 2 && returned => {
                        REFILLS.get(new.len()).map(|n| (*n, 0))
                    }
                    Change::Replaced => {
                        let of = [opened.last(), opened.first()].get(new.len()).copied();
                        of.flatten().map(|row| (object_of(row), 1))
                    }
                    _ => None,
                };
                let whole = (filling.as_ref())
                    .is_some_and(|(fill, _)| owner.fill_progress(fill).is_ready());
                // A replacement waits with its payload written until the walk has visited a member.
                let waits = change == Change::Replaced && whole && walk.is_none();
                if pass.is_none() && (waits || change != Change::Replaced) {
                    capture.publish_due = true;
                }
                if let Some((n, version)) = next.filter(|_| !waits) {
                    let bytes = content(n, 0x40 + n);
                    if filling.is_none() {
                        let (key, version) = (object_key(n), CacheVersion(version));
                        let fill = try_reserve_version(storage, &key, version, 4, bytes.len() - 4);
                        filling = fill.map(|fill| (fill, 0));
                    }
                    let filled = match filling {
                        Some(_) => {
                            fill_bytes_until(owner, storage, &mut filling, (n, &bytes), u64::MAX)
                        }
                        None => None,
                    };
                    if let Some(filled) = filled {
                        assert_eq!(filled, Ok(()), "{name}: object {n}");
                        assert_eq!(
                            row_of(n, &stood),
                            row_of(n, &opened),
                            "{name}: object {n} has the row at the pass's start that it had at the tenure's opening"
                        );
                        if let Some(row) = row_of(n, &stood) {
                            let (_, cursor) = walk.expect("a replacement inside the walk");
                            left_at(storage, cursor, row, &mut old);
                        }
                        acked.push(Mutation::Fill(n, bytes));
                        let row = row_of(n, &member_rows(storage));
                        new.push(row.unwrap_or_else(|| {
                            panic!("{name}: the FILL of {n} answers Ok, and no row of it stands")
                        }));
                        println!("{name}: object {n} publishes with the walk at {walk:?}");
                        assert_eq!(
                            running, pass,
                            "{name}: the FILL of {n} publishes inside the one pass"
                        );
                        let walking = walk.map(|(counter, _)| (session, counter));
                        assert!(
                            walking == pass && named != pass,
                            "{name}: the FILL of {n} publishes while pass {pass:?} stands in its walk, unpublished: \
                             {walking:?} walks, and the record names {named:?}"
                        );
                    }
                }
                let reached = match side {
                    Side::Ahead => named != pass && matches!(capture.pass, Pass::Proving { .. }),
                    Side::Behind => named == pass,
                };
                let fills = match change {
                    Change::Evicted => 0,
                    Change::Refilled => REFILLS.len(),
                    Change::Replaced => 2,
                };
                if let Some(durable) = settled_end(storage)
                    && (old.len(), new.len()) == (2, fills)
                    && reached
                {
                    assert!(
                        side == Side::Behind || running == pass,
                        "{name}: the pass that proves its checkpoint at the cut is the one that met the changes: \
                         {running:?} proves, and {pass:?} met them"
                    );
                    (rows, end) = (member_rows(storage), durable);
                    due.set(true);
                }
                exit
            },
        );
        let CutVolume {
            store,
            media,
            waiting,
            ..
        } = kept.take().expect("a cut");
        assert_eq!(waiting, [], "premise: {name}: no write waits at the cut");
        let units: Vec<u32> = new.iter().map(payload_unit).collect();
        assert!(
            change != Change::Refilled || old.iter().all(|row| units.contains(&payload_unit(row))),
            "{name}: the refills take the extents of the evicted members: {new:?} over {old:?}"
        );
        let (session, _) = pass.expect("a pass");
        let replayed = replayed_of(&stored_record(&store), session).expect("the tenure's suffix");
        let records = range_records(&media.borrow(), session, replayed.start..end);
        let recorded = match change {
            Change::Replaced => (old.iter().zip(&new)).all(|(old, new)| {
                let SuffixRecord::Remove { identity, .. } = removal_of(old) else {
                    unreachable!("a removal is a REMOVE");
                };
                (records.iter()).any(|record| match record {
                    SuffixRecord::Replace { old, new: by, .. } => *old == identity && by == new,
                    _ => false,
                })
            }),
            _ => {
                let removals = old.iter().map(removal_of);
                let inserts = new.iter().cloned().map(SuffixRecord::Insert);
                removals.chain(inserts).eq(records.iter().cloned())
            }
        };
        assert!(
            recorded,
            "premise: {name}: the durable blocks hold each change: {records:?}"
        );
        Crossed {
            name,
            side,
            volume: (store, media),
            stood: canonical(stood),
            old,
            new,
            acked,
            rows,
        }
    })
}

/// The rules that the start behind the cut breaks: those of the sweeps' judge over the ledger, one for each kind of
/// key, and ROWS where the start installs other rows than the members at the cut.
fn broken(cut: &Crossed, loaded: &Loaded) -> Vec<String> {
    let whole = cut.acked.len();
    let ledger = Ledger {
        acked: &cut.acked,
        pending: None,
        durable: whole,
        covers: &[],
        paged: &[],
        acknowledged: &[],
    };
    let (_, mut marks) = prefix_and_marks(&ledger, &warm_objects(), &loaded.served);
    let expected = served_of(&state_after(&warm_objects(), &cut.acked, whole));
    let of = |rows: &[CaptureEntry], n: u8| rows.iter().any(|row| object_of(row) == n);
    for n in KEYS.filter(|n| loaded.served[n] != expected[n]) {
        let rule = match (of(&cut.old, n), of(&cut.new, n)) {
            (true, true) => "REPLACED: the new bytes do not stand",
            (true, false) => "VICTIM: the evicted member does not miss",
            (false, true) => "REFILL: the refill does not give its own bytes",
            (false, false) => "NEIGHBOR: a key that no change touched reads otherwise",
        };
        marks.push(format!(
            "{rule}: object {n} answers {:?}",
            loaded.served[&n]
        ));
    }
    if let Err((beyond, lacking)) = rows_match(&loaded.rows, &cut.rows) {
        marks.push(format!(
            "ROWS: beyond the members {beyond:?}, lacking {lacking:?}"
        ));
    }
    marks
}

/// A start behind the cut breaks no rule. Where the record names the pass's checkpoint, that checkpoint holds the
/// members of the pass's start, the two that changed among them, and no other row.
fn held(cut: &Crossed) {
    let loaded = restarted_over(&cut.volume);
    assert!(loaded.warm, "{}: the start opens warm", cut.name);
    assert_eq!(broken(cut, &loaded), Vec::<String>::new(), "{}", cut.name);
    let names = |row: &CaptureEntry| loaded.staged.contains(row);
    assert!(
        cut.side == Side::Ahead || cut.old.iter().all(names) && !cut.new.iter().any(names),
        "{}: the published checkpoint names the rows {:?}",
        cut.name,
        loaded.staged
    );
    if cut.side == Side::Behind {
        assert_eq!(
            rows_match(&canonical(loaded.staged), &cut.stood),
            Ok(()),
            "{}: the published checkpoint holds the members of the pass's start and no other row",
            cut.name
        );
    }
}

#[test]
fn a_start_behind_a_pass_that_two_evictions_met_misses_both_members_and_serves_the_refills_of_their_extents()
 {
    for side in [Side::Ahead, Side::Behind] {
        held(&crossed(Change::Refilled, side));
    }
}

#[test]
fn a_start_behind_a_pass_that_two_replacements_met_serves_the_new_bytes_of_both_keys() {
    for side in [Side::Ahead, Side::Behind] {
        held(&crossed(Change::Replaced, side));
    }
}

/// Whether the rule `name` is among `marks`.
fn breaks(marks: &[String], name: &str) -> bool {
    marks.iter().any(|mark| mark.starts_with(name))
}

/// A FILL's INSERT supersedes each checkpoint row that shares its key, its slot or a unit with it, so the plant serves
/// a member again only where no FILL took its place.
#[test]
fn control_a_replay_that_excludes_nothing_serves_both_evicted_members_from_the_pass_s_checkpoint() {
    let replayed = |cut: &Crossed| {
        held(cut);
        let plant = Planted::Replay(ReplayPlant::NoExclusion);
        let loaded = planted(plant, || replaying(|| restarted_over(&cut.volume)));
        (broken(cut, &loaded), loaded.served)
    };
    let cut = crossed(Change::Evicted, Side::Behind);
    let (marks, served) = replayed(&cut);
    assert!(breaks(&marks, "VICTIM: "), "control: {marks:?}");
    for n in cut.old.iter().map(object_of) {
        let stood = Got::Bytes(warm_objects()[&n].clone());
        assert_eq!(
            served[&n], stood,
            "control: the plant serves the evicted object {n}"
        );
    }
    for change in [Change::Refilled, Change::Replaced] {
        let (marks, _) = replayed(&crossed(change, Side::Behind));
        assert_eq!(
            marks,
            Vec::<String>::new(),
            "{change:?}: each row is superseded"
        );
    }
}

/// A copy of the cut volume whose named slot holds a stage of `rows`, and whose record lists no suffix to replay. The
/// unchanged loader installs an admissible set, as a wrong load of the cut volume would, or refuses a conflicting one.
fn installing(cut: &Crossed, rows: Vec<CaptureEntry>) -> (Shared, Media) {
    use crate::failover::records::Record;
    use crate::storage::store::{Outcome, Store, Write};
    let (store, media) = restaged_as(&cut.volume, &canonical(rows));
    let record = ShardRecord {
        ancestry: Ancestry::default(),
        ..stored_record(&store)
    };
    let write = Write::Exact {
        expect: stored_version(&store),
        value: record.encode(),
    };
    let written = store.clone().write(&Key::Shard(shard()), &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    (store, media)
}

/// The members at the cut without `left`, and with `kept`.
fn members_with(cut: &Crossed, left: &[CaptureEntry], kept: &[CaptureEntry]) -> Vec<CaptureEntry> {
    let stand = cut.rows.iter().filter(|row| !left.contains(row));
    stand.chain(kept).cloned().collect()
}

/// The cut of `change` behind the Publish, over which the test's own stage of the members breaks no rule.
fn staged_cut(change: Change) -> Crossed {
    let cut = crossed(change, Side::Behind);
    let clean = restarted_over(&installing(&cut, cut.rows.clone()));
    assert!(clean.warm, "premise: the test's own stage loads warm");
    assert_eq!(
        broken(&cut, &clean),
        Vec::<String>::new(),
        "premise: {}",
        cut.name
    );
    cut
}

#[test]
fn control_a_load_that_keeps_the_checkpoint_s_row_of_a_replaced_key_serves_its_old_bytes() {
    let cut = staged_cut(Change::Replaced);
    let loaded = restarted_over(&installing(&cut, members_with(&cut, &cut.new, &cut.old)));
    let marks = broken(&cut, &loaded);
    assert!(breaks(&marks, "REPLACED: "), "control: {marks:?}");
    for n in cut.old.iter().map(object_of) {
        let stood = Got::Bytes(warm_objects()[&n].clone());
        assert_eq!(
            loaded.served[&n], stood,
            "control: the plant serves the old bytes of object {n}"
        );
    }
}

/// The load guard refuses two entries over one extent, and compares slots ahead of extents: one of the refills took the
/// slot of the first evicted member as well. A load that drops the refills in their place opens. The case reads which
/// rows stand ahead of the first GET, and that the keys of the evicted members and of the refills miss. On a volume
/// read `record::header::check_header` compares the record's identity with the one that the read names. The case does
/// not tell a miss by that comparison from one by a lookup that finds nothing.
#[test]
fn control_a_load_that_keeps_an_evicted_member_beside_a_refill_is_refused_and_one_that_drops_the_refills_misses_them()
 {
    let cut = staged_cut(Change::Refilled);
    let refusals = ["Some(Unloadable(Slot))", "Some(Unloadable(Overlap))"];
    for (row, refusal) in cut.old.iter().zip(refusals) {
        let beside = members_with(&cut, &[], std::slice::from_ref(row));
        let (store, media) = installing(&cut, beside);
        match restart_over(&store, &media, false, &Start::Owner) {
            Opened::Short { outcome, .. } => assert_eq!(
                outcome, refusal,
                "control: the evicted member {row:?} beside the refill of its extent"
            ),
            opened => panic!("control: a start over {row:?} beside its refill: {opened:?}"),
        }
    }
    let rows = canonical(members_with(&cut, &cut.new, &cut.old));
    let loaded = restarted_over(&installing(&cut, rows.clone()));
    assert_eq!(
        rows_match(&loaded.rows, &rows),
        Ok(()),
        "control: the start installs the planted rows ahead of the reads"
    );
    let marks = broken(&cut, &loaded);
    assert!(breaks(&marks, "REFILL: "), "control: {marks:?}");
    assert!(!breaks(&marks, "VICTIM: "), "control: {marks:?}");
    for n in REFILLS {
        assert_eq!(
            loaded.served[&n],
            Got::Missing,
            "control: the key of the dropped refill {n} misses"
        );
    }
}

/// The unit of each evicted member holds that member's record again, where the start installs the refill. The case reads
/// which rows stand ahead of the first GET, and that the keys of both refills miss. It does not tell a miss by the
/// comparison of `record::header::check_header` from one by a lookup that finds nothing.
#[test]
fn control_both_refill_keys_miss_over_restored_victim_units() {
    let cut = crossed(Change::Refilled, Side::Behind);
    held(&cut);
    let (store, media) = (copied_store(&cut.volume.0), copied_media(&cut.volume.1));
    let (_, stood) = warm_volume_certified(0);
    let units: Vec<u32> = cut.old.iter().map(payload_unit).collect();
    for unit in &units {
        let at = *unit as usize * IO_UNIT;
        let record = image_of(&stood, &[(u64::from(*unit), 1)]);
        media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&record);
    }
    let loaded = restarted_over(&(store, media));
    assert_eq!(
        (loaded.warm, rows_match(&loaded.rows, &cut.rows)),
        (true, Ok(())),
        "control: the start is warm and installs the members at the cut ahead of the first GET"
    );
    let marks = broken(&cut, &loaded);
    assert!(breaks(&marks, "REFILL: "), "control: {marks:?}");
    assert!(!breaks(&marks, "ROWS: "), "control: {marks:?}");
    for row in (cut.new.iter()).filter(|row| units.contains(&payload_unit(row))) {
        let n = object_of(row);
        let got = &loaded.served[&n];
        assert_eq!(
            *got,
            Got::Missing,
            "control: the key of refill {n}, whose unit holds the evicted member's record, misses"
        );
    }
}

/// A control of the judge alone. The answer for object 9 is made by hand, from the bytes of object 1, among the answers
/// of a clean start. It is no read of the product.
#[test]
fn control_the_judge_refuses_another_key_s_bytes_as_the_answer_for_a_refill() {
    let cut = crossed(Change::Refilled, Side::Behind);
    let mut loaded = restarted_over(&cut.volume);
    assert_eq!(
        (loaded.warm, broken(&cut, &loaded)),
        (true, Vec::new()),
        "premise: {}",
        cut.name
    );
    let foreign = Got::Bytes(warm_objects()[&1].clone());
    loaded.served.insert(9, foreign);
    let marks = broken(&cut, &loaded);
    let names = |mark: &String| mark.starts_with("REFILL: ") && mark.contains("object 9 answers");
    assert!(marks.iter().any(names), "control: {marks:?}");
}
