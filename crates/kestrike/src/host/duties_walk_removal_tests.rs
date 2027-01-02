//! An INVALIDATE inside the walk of a capture pass, ahead of the walk's visit to the member, leaves the member's row in
//! the checkpoint that the pass publishes. The cases judge a restart that loads this checkpoint and learns of the
//! removal from the journal's REMOVE alone. One case gives such an INVALIDATE its coverage page and cuts the power behind
//! its acknowledgment. Further cases count the states of a pass that a sweep cuts behind: over the warm sweeps together,
//! over the sweeps that a takeover follows, and for one pass of one tenure. That pass is then cut at three places inside a
//! turn.

use super::*;
use crate::host::duties::capture::Unit;
use crate::host::duties::capture_tests::step_of;
use crate::host::lane::{PASS_HOOK, Point};
use crate::storage::CaptureError;

/// The owner's session and the counter of a capture pass.
type PassOf = (u64, u32);

/// A capture pass that a serving turn left in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stood {
    of: PassOf,
    /// Counted from 0 at `Walking` to 6 at `Finishing`.
    state: usize,
    /// The first slot that the walk has not visited, in `Walking`, and the unit command and the checkpoint slot, in
    /// `Writing`.
    cursor: Option<usize>,
    unit: Option<Unit>,
    slot: Option<u32>,
    /// The ledger's length when the pass began, ahead of the change of that turn.
    began: usize,
}

impl Stood {
    /// Whether the same pass stands one step further on in `next`. A walk goes on by its cursor or ends, and a unit's
    /// command goes from its write over that write's result to its read-back, and from there to the next unit or to the
    /// proof. A turn that waits for the pace, for the I/O share or for a result leaves the pass where it is.
    fn moves_to(&self, next: &Self) -> bool {
        let unit = match (self.unit, next.unit) {
            (Some(Unit::Write(at)), Some(Unit::Written(of)))
            | (Some(Unit::Written(at)), Some(Unit::Read(of, _))) => at == of,
            (Some(Unit::Read(at, end)), Some(Unit::Reading(of, until))) => (at, end) == (of, until),
            (Some(Unit::Reading(_, end)), Some(Unit::Write(of))) => end == of,
            (Some(Unit::Reading(..)), None) => next.state == WRITING + 1,
            _ => false,
        };
        let cursors = self.cursor.zip(next.cursor);
        let walks = cursors.is_some_and(|(from, to)| to > from);
        let walked = next.state == WALKING + 1 || next.state == WALKING && walks;
        self.of == next.of && (self.state == WALKING && walked || self.state == WRITING && unit)
    }
}

const WALKING: usize = 0;
const WRITING: usize = 3;
const PUBLISHING: usize = 5;

/// The capture pass in flight at a cut, with the FILLs and the INVALIDATEs that the ledger took since it began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct AtCut {
    of: PassOf,
    state: usize,
    /// Whether the device held the read-back that the pass waits for, by its checkpoint slot and its units.
    reading: bool,
    changes: [usize; 2],
    /// The ledger's length behind the first FILL and the first INVALIDATE since the pass began, where it took both.
    both: Option<usize>,
    /// The pass's Publish where the store was asked for it, and the checkpoint that the cut's record names.
    publish: Option<Asked>,
    named: Option<NamedCheckpoint>,
}

/// What a tenure noted of its capture passes on each turn, behind the duties' part of the turn and behind its change.
#[derive(Clone, Debug, Default)]
pub(in super::super) struct PassNotes {
    /// The pass that the last serving turn left in flight.
    stood: Option<Stood>,
    /// `stood` behind each serving turn, by the turn's round.
    turns: BTreeMap<u64, Option<Stood>>,
    /// The pass in its walk behind a copied member, with the ledger's length and the side list's ahead of the change.
    walk: Option<(PassOf, usize, Result<usize, CaptureError>)>,
    /// Each INVALIDATE that grew the side list of such a pass, by its index in the ledger.
    saved: Vec<(PassOf, usize)>,
    /// The ledger's length at the last FILL that was refused, which can have written its payload units.
    pub(in super::super) refused: usize,
}

impl PassNotes {
    /// Notes the pass that the duties' part of the turn of round `turn` left, ahead of the turn's change to a ledger of
    /// `ledger` entries.
    pub(in super::super) fn turned(
        &mut self,
        storage: &Storage<TestPlatform>,
        pass: Option<&Pass>,
        (session, turn): (u64, u64),
        ledger: usize,
    ) {
        self.stood = pass.and_then(|pass| {
            let of = (session, counter_of(pass)?);
            let before = self.stood.filter(|stood| stood.of == of);
            let (state, unit) = step_of(pass);
            let cursor = match pass {
                Pass::Walking { counter, .. } => walk_at(storage)
                    .filter(|(walking, _)| walking == counter)
                    .map(|(_, at)| at),
                _ => None,
            };
            let slot = match pass {
                Pass::Writing { staged, .. } => Some(staged.slot()),
                _ => None,
            };
            Some(Stood {
                of,
                state: usize::from(state) - 1,
                cursor,
                unit,
                slot,
                began: before.map_or(ledger, |stood| stood.began),
            })
        });
        self.turns.insert(turn, self.stood);
        self.walk = match pass {
            Some(Pass::Walking { counter, cut }) if !cut.is_empty() => {
                let side = storage.capture_side_len(*counter);
                Some(((session, *counter), ledger, side))
            }
            _ => None,
        };
    }

    /// Notes the turn's change where it is an INVALIDATE that grew the side list.
    pub(in super::super) fn changed(
        &mut self,
        storage: &Storage<TestPlatform>,
        acked: &[Mutation],
    ) {
        let Some((of, at, side)) = self.walk.take() else {
            return;
        };
        assert!(acked.len() <= at + 1, "a turn makes one change at the most");
        if let Some(Mutation::Invalidate(_)) = acked.get(at) {
            let behind = storage.capture_side_len(of.1);
            match side.and_then(|side| Ok(behind?.checked_sub(side))) {
                Ok(Some(0)) => {}
                Ok(Some(1)) => self.saved.push((of, at)),
                _ => panic!(
                    "an INVALIDATE took the side list of pass {of:?} from {side:?} to {behind:?}"
                ),
            }
        }
    }
}

fn counter_of(pass: &Pass) -> Option<u32> {
    match pass {
        Pass::Idle => None,
        Pass::Walking { counter, .. }
        | Pass::Walked { counter, .. }
        | Pass::Encoding { counter }
        | Pass::Writing { counter, .. }
        | Pass::Proving { counter, .. }
        | Pass::Publishing { counter }
        | Pass::Finishing { counter } => Some(*counter),
    }
}

/// The pass in flight at the cut of `left`, and `None` also at a cut in the teardown.
pub(in super::super) fn pass_at(left: &Left) -> Option<AtCut> {
    let stood = left.passes.stood.filter(|_| left.ended.is_none())?;
    let since = &left.acked[stood.began..];
    let fill = |of: &&Mutation| matches!(of, Mutation::Fill(..));
    let fills = since.iter().filter(fill).count();
    let first = |of: fn(&Mutation) -> bool| since.iter().position(of);
    let filled = first(|of| matches!(of, Mutation::Fill(..)));
    let removed = first(|of| matches!(of, Mutation::Invalidate(_)));
    let own = |asked: &&Asked| (asked.to.session, asked.to.capture) == stood.of;
    let reading = match (stood.slot, stood.unit) {
        (Some(slot), Some(Unit::Reading(at, end))) => {
            // The slot's place is worked here and not by `Layout::prefix_unit`, which the pass takes its own from.
            let slot_units = u64::from(layout().slot_units);
            let first = crate::failover::records::FIRST_SLOT_UNIT + u64::from(slot) * slot_units;
            let bytes = |units: u64| units * IO_UNIT as u64;
            let range = (bytes(first + u64::from(at)), bytes(u64::from(end - at)));
            left.reads.contains(&range)
        }
        _ => false,
    };
    Some(AtCut {
        of: stood.of,
        state: stood.state,
        reading,
        changes: [fills, since.len() - fills],
        both: (filled.zip(removed)).map(|(filled, removed)| stood.began + filled.max(removed) + 1),
        publish: left.publishes.iter().rfind(own).copied(),
        named: left.record.checkpoint,
    })
}

#[test]
fn the_warm_sweeps_cut_behind_each_state_of_a_pass_with_a_change_acknowledged_since_it_began() {
    let (mut states, mut kinds) = ([0; 7], [0; 2]);
    for (seed, prior) in [(1, 0), (2, 0), (1, 1), (3, 2)] {
        let swept = swept(seed, prior, 4, PLAIN, Base::Warm);
        unmarked("warm", &swept);
        for AtCut { state, changes, .. } in swept.rows.iter().filter_map(|row| row.pass) {
            states[state] += usize::from(changes != [0, 0]);
            kinds[0] += usize::from(changes[0] > 0);
            kinds[1] += usize::from(changes[1] > 0);
        }
    }
    let counts = format!(
        "cuts with a change acknowledged since the pass began, by its state from Walking to Finishing: {states:?}; \
         with a FILL and with an INVALIDATE among them: {kinds:?}"
    );
    println!("{counts}");
    let reached = states.iter().chain(&kinds).all(|cuts| *cuts > 0);
    assert!(reached, "premise: {counts}");
}

/// The pass in flight at the cut of `row` where `wanted` takes it and durable blocks hold a FILL and an INVALIDATE
/// acknowledged since it began.
fn counted(row: &Row, wanted: impl Fn(&AtCut) -> bool) -> Option<AtCut> {
    let over_both = |pass: &AtCut| {
        pass.both
            .zip(row.held)
            .is_some_and(|(both, held)| both <= held.read)
    };
    row.pass.filter(|pass| wanted(pass) && over_both(pass))
}

/// The cuts of `swept` that are [`counted`], by the state of the pass from `Walking` to `Finishing`. The answers behind
/// each cut of the sweep hold every change in the journal blocks that the cut left whole, and at one cut or more a
/// landed block adds a REMOVE to those that the tenure read as durable. The sweep's own floor asks for the last idle log
/// alone, and at one cut over both kinds of change or more the durable blocks hold a change above it. Returned beside
/// the states is how many of the cuts counted there are such cuts.
fn durable_cuts(name: &str, swept: &Swept, wanted: impl Fn(&AtCut) -> bool) -> ([usize; 7], usize) {
    unmarked(name, swept);
    let (mut states, mut raised, mut raised_of_all) = ([0; 7], 0, 0);
    let mut removed = 0;
    for row in &swept.rows {
        let cut = format!("{name}: round {} draw {}", row.round, row.draw);
        let held = held_at(&cut, row.held);
        assert!(
            row.prefix.is_some_and(|prefix| prefix >= held.whole),
            "{cut}: the answers are the prefix {:?} of a ledger with {} changes in blocks that the cut left whole, and \
             {} in the durable blocks that the tenure read",
            row.prefix,
            held.whole,
            held.read
        );
        removed += usize::from(held.removed);
        let above = usize::from(held.read > row.durable);
        if counted(row, |_| true).is_some() {
            raised_of_all += above;
        }
        if let Some(pass) = counted(row, &wanted) {
            states[pass.state] += 1;
            raised += above;
        }
    }
    println!(
        "{name}: {raised_of_all} cuts over a floor above the idle one, {raised} of them counted; {removed} whose landed \
         blocks add a REMOVE"
    );
    assert!(
        raised_of_all > 0,
        "premise: {name}: durable blocks hold a change above the last idle log at a cut over both kinds of change"
    );
    assert!(
        removed > 0,
        "premise: {name}: a landed block adds a REMOVE to the changes in the durable blocks that the tenure read"
    );
    (states, raised)
}

/// The changes that journal blocks hold at the cut `name`. A reading that is missing would only lower the counts.
fn held_at(name: &str, held: Option<InBlocks>) -> InBlocks {
    held.unwrap_or_else(|| {
        panic!(
            "premise: {name}: the log's end was read behind each change, and its durable end in the last turn ahead of \
             the cut"
        )
    })
}

/// [`STEPPED`] with the standby's takeover behind each cut. Its walk takes enough turns that a change made since the pass
/// began is durable ahead of the walk's end, which the default walk of two turns does not allow.
const TAKEN: Shape = Shape {
    takeover: true,
    ..STEPPED
};

#[test]
fn the_standby_takes_over_behind_each_state_of_a_pass_with_a_change_acknowledged_since_it_began_and_behind_a_read_back_that_is_out()
 {
    let (mut states, mut reading) = ([0; 7], 0);
    for (seed, prior) in [(1, 0), (2, 1), (1, 3)] {
        let swept = swept(seed, prior, 4, TAKEN, Base::Warm);
        let (cuts, _) = durable_cuts("takeover", &swept, |_| true);
        states = std::array::from_fn(|state| states[state] + cuts[state]);
        let passes = swept.rows.iter().filter_map(|row| row.pass);
        reading += passes.filter(|pass| pass.reading).count();
    }
    let counts = format!(
        "cuts with a durable FILL and a durable INVALIDATE since the pass began, by its state from Walking to \
         Finishing: {states:?}; cuts with a unit's read-back out on the device: {reading}"
    );
    println!("{counts}");
    assert!(!states.contains(&0) && reading > 0, "premise: {counts}");
}

/// Whether the cut stands behind the pass's Publish that the store answered with a timeout, and the record names the
/// pass's own checkpoint where the write committed, as `commit` says, and the earlier one where it was not applied.
fn unanswered(pass: &AtCut, commit: bool) -> bool {
    let timed_out = pass.publish.filter(|asked| asked.timed_out(commit));
    let names = timed_out.map(|asked| match commit {
        true => Some(asked.to),
        false => asked.from,
    });
    pass.state == PUBLISHING && pass.named.is_some() && names == Some(pass.named)
}

/// [`TAKEN`] over a store that takes each request of the tenure's duties under a fault where a draw from six comes to
/// zero, by the first stream of 1 to [`SEEDS`] under which the uncut tenure of seed 1 has a Publish that times out, its
/// write committed as `commit` says. `Arm::Duplicate` is one of the faults, and its answer can be a commit.
fn timed_out(commit: bool) -> Shape {
    let faulted = |arms| Shape {
        faults: Some(arms),
        ..TAKEN
    };
    let asks = |shape: &Shape| {
        let _run = crate::storage::device::sim::Run::hold(1);
        let whole = tenure_of(1, *shape, None);
        whole.publishes.iter().any(|asked| asked.timed_out(commit))
    };
    let found = crate::host::serve::tests::inline(|| (1..=SEEDS).map(faulted).find(asks));
    found.unwrap_or_else(|| {
        panic!("premise: under one of {SEEDS} draws a Publish times out with its write committed: {commit}")
    })
}

#[test]
fn the_standby_takes_over_behind_a_publish_that_timed_out_with_its_write_committed_and_with_it_not_applied()
 {
    for commit in [true, false] {
        let shape = timed_out(commit);
        let swept = swept(1, 0, 4, shape, Base::Warm);
        let (cuts, _) = durable_cuts("takeover under store faults", &swept, |pass| {
            unanswered(pass, commit)
        });
        let counts = format!(
            "draw {:?} of the store's faults: {} cuts in Publishing behind a timeout, committed: {commit}",
            shape.faults, cuts[PUBLISHING]
        );
        println!("{counts}");
        assert!(cuts[PUBLISHING] > 0, "premise: {counts}");
    }
}

/// Whether the judgment gave the mark `of` with each GET answered.
fn marked_with_answers(marks: &[String], of: &str) -> bool {
    let marked = |of: &str| marks.iter().any(|mark| mark.starts_with(of));
    marked(of) && !marked("GET: ")
}

/// The objects that `planted` answers with the bytes that they held ahead of their last INVALIDATE and that `clean`
/// misses, over the ledger of `left`.
fn resurrected(left: &Left, clean: &BTreeMap<u8, Got>, planted: &BTreeMap<u8, Got>) -> Vec<u8> {
    let returned = |n: &u8| {
        let removed = (left.acked.iter()).rposition(|of| *of == Mutation::Invalidate(*n));
        let held = removed.map(|at| state_after(&warm_objects(), &left.acked, at));
        let bytes = held.and_then(|held| held.get(n).cloned());
        clean[n] == Got::Missing && bytes.is_some_and(|bytes| planted[n] == Got::Bytes(bytes))
    };
    KEYS.filter(returned).collect()
}

/// The plant fails the judgment at a cut that each of the two cases counts, behind a timeout with each outcome too. The
/// takeover of a copy of the same cut with no plant is clean.
#[test]
fn control_a_replay_that_excludes_nothing_fails_the_takeover_sweep() {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the planted replay restores a removed entry over units that no later object took",
    );
    let fails = |name: &str, shape: Shape, wanted: &dyn Fn(&AtCut) -> bool| {
        let swept = swept(1, 0, 4, shape, Base::Warm);
        let _run = crate::storage::device::sim::Run::hold(1);
        let returns = |row: &&Row, first: u64| {
            let left = tenure_of(1, shape, Some((row.round - first, row.draw)));
            let judged = || {
                let (store, media) = (copied_store(&left.store), copied_media(&left.media));
                let Opened::Live {
                    warm,
                    named,
                    served,
                    ..
                } = taken_over(&store, &media)
                else {
                    panic!("control: {name}: the standby's tenure ended short of its last GET");
                };
                let (prefix, mut marks) =
                    prefix_and_marks(&left.ledger(), &warm_objects(), &served);
                marks.extend(path_mark(warm, named));
                (served, (prefix, marks))
            };
            let (clean, (prefix, unmarked)) = judged();
            assert_eq!(unmarked, Vec::<String>::new(), "control: {name}: no plant");
            let held = held_at(name, left.held).whole;
            assert!(
                prefix.is_some_and(|prefix| prefix >= held),
                "control: {name}: no plant: the answers are the prefix {prefix:?} of a ledger with {held} changes in \
                 blocks that the cut left whole"
            );
            let (served, (_, marks)) = planted(Planted::Replay(ReplayPlant::NoExclusion), judged);
            marked_with_answers(&marks, "PREFIX: the served set equals no prefix")
                && !resurrected(&left, &clean, &served).is_empty()
        };
        let cuts = crate::host::serve::tests::inline(|| {
            let first = tenure_of(1, shape, None).first;
            let rows = (swept.rows.iter()).filter(|row| counted(row, wanted).is_some());
            rows.filter(|row| returns(row, first)).count()
        });
        println!("control: {name}: {cuts} cuts");
        assert!(
            cuts > 0,
            "control: {name}: the plant serves a removed object at no cut"
        );
    };
    fails("takeover", TAKEN, &|_| true);
    for commit in [true, false] {
        let name = format!("takeover behind a timeout, committed: {commit}");
        fails(&name, timed_out(commit), &|pass| unanswered(pass, commit));
    }
}

const WALKED: Shape = Shape {
    ahead: true,
    walk: Some(4),
    ..PLAIN
};

/// [`WALKED`] with six slots a turn and the open journal block sealed on each turn. The log then grows by a block with
/// each change, so a suffix step also falls due at the pass's units. Under [`WALKED`] itself the write of a step meets
/// the pass in `Walking` alone in each tenure of the seeds 1 to 16.
const STEPPED: Shape = Shape {
    walk: Some(6),
    sealing: true,
    ..WALKED
};

/// The seed of a tenure of [`STEPPED`] behind no earlier tenure, and one of its passes.
const PASS: (u64, PassOf) = (9, ((3 << 32) + 10, 1));

#[test]
fn one_pass_is_cut_behind_each_of_its_seven_states_with_a_fill_and_an_invalidate_acknowledged_since_it_began()
 {
    let (seed, of) = PASS;
    let swept = swept(seed, 0, 4, STEPPED, Base::Warm);
    let (cuts, raised) = durable_cuts("walk of six slots over sealed blocks", &swept, |pass| {
        pass.of == of
    });
    let counts = format!(
        "cuts of pass {of:?} of seed {seed} with a durable FILL and a durable INVALIDATE since it began, by its state \
         from Walking to Finishing: {cuts:?}"
    );
    println!("{counts}");
    assert!(!cuts.contains(&0), "premise: {counts}");
    assert!(
        raised > 0,
        "premise: durable blocks hold a change above the last idle log at a cut of pass {of:?}"
    );
}

/// The rows that a restart behind the cut loads from the named checkpoint and drops by a REMOVE alone, each with its
/// INVALIDATE's index in the ledger, by the tenure's own notes. The pass of that checkpoint saved the row ahead of its
/// walk's visit to the slot, the durable floor holds the INVALIDATE, no later published FILL took its key or its slot,
/// and no later FILL wrote a payload unit of it, also where that FILL's row is gone at the cut. The notes hold no row of
/// a FILL that was refused or awaits its publication, so neither leaves a witness, and a cut in the teardown gives none.
pub(in super::super) fn left_to_their_removes(left: &Left) -> Vec<(usize, CaptureEntry)> {
    if left.pending.is_some() || left.cut && left.ended.is_some() {
        return Vec::new();
    }
    let named = (left.record.checkpoint).map(|named| (named.session, named.capture));
    let removed = |&(of, at): &(PassOf, usize)| {
        if named != Some(of) || at >= left.durable || left.passes.refused > at {
            return None;
        }
        let row = saved_row(left, (of, at));
        let later = left.notes.changes[at + 1..]
            .iter()
            .filter_map(|(_, row)| row.clone());
        stands_free(&row, &later.collect::<Vec<_>>()).then_some((at, row))
    };
    left.passes.saved.iter().filter_map(removed).collect()
}

/// Whether a replay that excludes nothing can bring `row` back from the place that it had, where `row` is the one that
/// the INVALIDATE at index `at` of the ledger took from a pass's walk. Two records of the run say so.
///
/// - The tenure's own notes: no later published FILL took the row's key, its slot or a payload unit of it. Nor did two
///   published FILLs since the pass began take one slot or one unit: such a replay can hold both, and a load refuses them.
/// - The device's capture: the tenure wrote each payload unit of the row once where the ledger holds the row's FILL, and
///   never where the tenure found the row on the volume. So a FILL that was refused or awaits its publication wrote none.
fn left_in_place(left: &Left, at: usize, row: &CaptureEntry) -> bool {
    let fills = |from: usize| -> Vec<CaptureEntry> {
        let changes = left.notes.changes[from..].iter();
        changes.filter_map(|(_, row)| row.clone()).collect()
    };
    let (of, _) = (left.passes.saved.iter().find(|(_, saved)| *saved == at))
        .expect("the note of the pass that saved the row");
    let mut stood = left.passes.turns.values().flatten();
    let began = stood
        .find(|stood| stood.of == *of)
        .expect("a turn of that pass")
        .began;
    let since = fills(began);
    let apart = |at: usize| stands_free(&since[at], &since[at + 1..]);
    let filled = |of: &Mutation| matches!(of, Mutation::Fill(n, _) if *n == object_of(row));
    let own = usize::from(left.acked[..at].iter().any(filled));
    let writes = |unit: &u64| left.written.iter().filter(|at| *at == unit).count();
    stands_free(row, &fills(at + 1))
        && (0..since.len()).all(apart)
        && units_of(row).iter().all(|unit| writes(unit) == own)
}

/// The row that the INVALIDATE at index `at` of the ledger took, by the tenure's own notes. Pass `of` saved it ahead of
/// its walk's visit to the slot.
fn saved_row(left: &Left, (of, at): (PassOf, usize)) -> CaptureEntry {
    let Notes { turns, changes, .. } = &left.notes;
    let ahead = turns.iter().rfind(|noted| noted.changes == at);
    let ahead = ahead.expect("a note ahead of the INVALIDATE");
    let row = row_of(changes[at].0, &ahead.rows).expect("a note of the row that it took");
    assert!(
        (ahead.walk).is_some_and(|(pass, cursor)| pass == of.1 && cursor <= row.slot()),
        "pass {of:?} saved slot {} with its walk (pass, first slot not visited) at {:?}",
        row.slot(),
        ahead.walk
    );
    row
}

/// The first four seeds whose uncut tenure ends over a row that is left to its REMOVE, under the device's run of the
/// seed, as the sweep holds it.
fn seeds() -> Vec<u64> {
    let ends_over = |seed: &u64| {
        let _run = crate::storage::device::sim::Run::hold(*seed);
        !left_to_their_removes(&tenure_of(*seed, WALKED, None)).is_empty()
    };
    let found = (1..=SEEDS).filter(ends_over).take(4);
    let found: Vec<u64> = crate::host::serve::tests::inline(|| found.collect());
    assert_eq!(
        found.len(),
        4,
        "premise: 4 of {SEEDS} seeds end over a durable INVALIDATE that met the walk of the named checkpoint's pass, \
         ahead of its visit to the member, with no later published FILL in the key or the slot and no later FILL that \
         wrote a payload unit of the row"
    );
    found
}

/// The row of the INVALIDATE at index `at` of the ledger, left to its REMOVE at a cut.
struct Witness<'l> {
    name: String,
    left: &'l Left,
    at: usize,
    row: CaptureEntry,
}

/// Restarts over a copy of the volume of `left`, and returns the load and what the sweep's judgment gives its twelve
/// answers: their prefix of the ledger and the marks.
fn restarted(name: &str, left: &Left) -> (Loaded, (Option<usize>, Vec<String>)) {
    restarted_from(name, left, &left.store)
}

/// [`restarted`] with `store` in the place of the cut's own.
fn restarted_from(
    name: &str,
    left: &Left,
    store: &Shared,
) -> (Loaded, (Option<usize>, Vec<String>)) {
    let loaded = restarted_over(&(store.clone(), left.media.clone()));
    let named = |record: &ShardRecord| (record.checkpoint, record.cut);
    assert!(
        loaded.warm && named(&loaded.record) == named(&left.record),
        "{name}: the restart loads {:?}",
        loaded.record
    );
    let judgment = prefix_and_marks(&left.ledger(), &warm_objects(), &loaded.served);
    (loaded, judgment)
}

impl Witness<'_> {
    /// [`restarted`], with the answer for the row's key.
    fn restarted(&self) -> (Loaded, Got, Vec<String>) {
        self.restarted_from(&self.left.store)
    }

    /// [`restarted_from`], with the answer for the row's key.
    fn restarted_from(&self, store: &Shared) -> (Loaded, Got, Vec<String>) {
        let (loaded, (_, marks)) = restarted_from(&self.name, self.left, store);
        let got = loaded.served[&object_of(&self.row)].clone();
        (loaded, got, marks)
    }
}

/// Runs `judge` at each witness of the cuts of the tenure of `seed`, one draw at each serving round behind the first.
fn at_each_witness(seed: u64, judge: impl Fn(&Witness<'_>)) {
    let _run = crate::storage::device::sim::Run::hold(seed);
    crate::host::serve::tests::inline(|| {
        let mut judged = 0;
        let lefts = (1..).map(|round| tenure_of(seed, WALKED, Some((round, round))));
        for left in lefts.take_while(|left| left.cut) {
            for (at, row) in left_to_their_removes(&left) {
                let (round, n, left) = (left.rounds - left.first, object_of(&row), &left);
                let name = format!(
                    "seed {seed}, cut and draw {round} behind the first round: object {n}, removed at place {}, {row:?}",
                    at + 1
                );
                println!("{name}");
                judge(&Witness {
                    name,
                    left,
                    at,
                    row,
                });
                judged += 1;
            }
        }
        assert!(
            judged > 0,
            "premise: a cut of seed {seed} leaves a row to its REMOVE"
        );
    });
}

#[test]
fn a_restart_misses_a_key_whose_row_its_checkpoint_saved_from_inside_the_walk_by_the_journal_s_remove_alone()
 {
    for seed in seeds() {
        let swept = swept(seed, 0, 4, WALKED, Base::Warm);
        unmarked("walk of four slots", &swept);
        let named = swept.rows.iter().filter(|row| row.witnesses > 0).count();
        println!("seed {seed}: {named} cuts of the four-draw sweep leave a row to its REMOVE");
        assert!(
            named > 0,
            "premise: a four-draw sweep cut names the pass that saved the removed row: seed {seed}"
        );
        at_each_witness(seed, |witness| {
            let (name, left, row) = (&witness.name, witness.left, &witness.row);
            let (loaded, got, marks) = witness.restarted();
            let staged: Vec<_> = (loaded.staged.iter())
                .filter(|of| of.key == row.key)
                .collect();
            assert_eq!(
                staged,
                [row],
                "{name}: the rows of the key in the named checkpoint"
            );
            let session = loaded.record.checkpoint.unwrap().session;
            let replayed = replayed_of(&loaded.record, session).expect("the tenure's suffix");
            let (_, durable) = left.own.expect("the tenure's durable end");
            let durable = durable.min(replayed.end);
            let media = left.media.borrow();
            let mut records = range_records(&media, session, replayed.start..durable);
            drop(media);
            records.extend((durable..replayed.end).flat_map(|lsn| {
                let block = unit_at(&left.media, lsn);
                let records = whole_block_records(&block, session, lsn);
                assert!(
                    records.is_some() || block_decodes(&block, session, lsn).is_err(),
                    "{name}: block {lsn} above the durable end landed with no whole record"
                );
                records.unwrap_or_default()
            }));
            assert_eq!(
                removed_once(row, &records),
                Some(false),
                "{name}: `None` where the blocks that the restart can read exclude the row otherwise than once by its \
                 INVALIDATE's REMOVE, and `Some(true)` where they hold its INSERT ahead of that REMOVE"
            );
            assert_eq!(
                (got, marks),
                (Got::Missing, Vec::new()),
                "{name}: the key misses, and the twelve answers are one durable prefix of the ledger"
            );
        });
    }
}

/// Both restarts load copies of one cut, so its history, round, draw and record are the same. The case needs no guard
/// against maintenance: by the tenure's notes no FILL took the slot or a payload unit of the row.
#[test]
fn control_a_replay_that_excludes_nothing_serves_a_key_removed_inside_the_walk_of_the_named_checkpoint_s_pass()
 {
    let prefixes = Cell::new(0);
    for seed in seeds() {
        at_each_witness(seed, |witness| {
            let (name, n) = (&witness.name, object_of(&witness.row));
            let (_, clean, unmarked) = witness.restarted();
            assert_eq!((clean, unmarked), (Got::Missing, Vec::new()), "{name}");
            let plant = Planted::Replay(ReplayPlant::NoExclusion);
            let (_, got, marks) = planted(plant, || replaying(|| witness.restarted()));
            let held = state_after(&warm_objects(), &witness.left.acked, witness.at);
            assert_eq!(
                got,
                Got::Bytes(held[&n].clone()),
                "control: {name}: a replay that excludes nothing serves the bytes held ahead of the INVALIDATE"
            );
            println!("control: {name}: {marks:?}");
            let marked = |of| marked_with_answers(&marks, of);
            let prefix = marked("PREFIX: the served set equals no prefix");
            assert!(
                prefix || marked("DURABLE: the served prefix"),
                "{name}: {marks:?}"
            );
            prefixes.set(prefixes.get() + usize::from(prefix));
        });
    }
    assert!(
        prefixes.get() > 0,
        "premise: at least one witnessed resurrection equals no ledger prefix"
    );
}

/// [`WALKED`] with each INVALIDATE held for its coverage page. The stage's client sends each one again, and the owner
/// answers it behind the commit of the page's write.
const COVERED: Shape = Shape {
    cover: true,
    asks: true,
    ..WALKED
};

/// Runs `judge` at each cut behind the acknowledgment of one INVALIDATE in each of four tenures of [`COVERED`], with
/// whether the cut's record names the checkpoint that holds the member's row, as it does at one cut of each tenure or
/// more. Each round from the acknowledgment to the last one of the uncut tenure is cut with four draws.
///
/// The INVALIDATE took a member ahead of the walk's visit to its slot, the owner acknowledged it while that walk went
/// on, and the walk's pass published later. The tenures are those of the first four seeds of 1 to [`SEEDS`] with such an
/// INVALIDATE, and the first one of each is judged.
fn at_each_cut_behind_an_acknowledgment(judge: impl Fn(&Witness<'_>, bool)) {
    let named_by = |named: NamedCheckpoint| (named.session, named.capture);
    let judged = |seed: u64| {
        let _run = crate::storage::device::sim::Run::hold(seed);
        let whole = tenure_of(seed, COVERED, None);
        let published =
            |of| (whole.notes.published.iter()).any(|(named, ..)| named_by(*named) == of);
        let mut saved = (whole.passes.saved.iter()).filter(|(of, _)| published(*of));
        saved.any(|&(of, at)| {
            let row = saved_row(&whole, (of, at));
            let n = object_of(&row);
            let rounds = 0..=whole.rounds - whole.first;
            let cuts = rounds.flat_map(|round| (0..4).map(move |draw| (round, draw)));
            let mut lefts = cuts
                .map(|(round, draw)| {
                    let left = tenure_of(seed, COVERED, Some((round, draw)));
                    let name = format!(
                        "seed {seed}, cut {round} rounds behind the first, draw {draw}: object {n}, removed at place \
                         {}, {row:?}",
                        at + 1
                    );
                    assert!(
                        left.cut,
                        "{name}: the tenure ended {:?} ahead of its cut",
                        left.ended
                    );
                    (name, left)
                })
                .skip_while(|(_, left)| !left.covers_acked.contains(&n))
                .peekable();
            let walks = |stood: Stood| stood.of == of && stood.state == WALKING;
            let inside = (lefts.peek()).is_some_and(|(_, left)| left.passes.stood.is_some_and(walks));
            if !inside {
                return false;
            }
            let mut over = 0;
            for (name, left) in lefts {
                let named = left.record.checkpoint.map(named_by) == Some(of);
                over += usize::from(named);
                assert!(
                    left.passes.saved.contains(&(of, at)),
                    "{name}: the side list of the pass grew by one row at the INVALIDATE"
                );
                let (left, row) = (&left, row.clone());
                judge(&Witness { name, left, at, row }, named);
            }
            assert!(
                over > 0,
                "premise: seed {seed}: a cut's record names the checkpoint of pass {of:?}"
            );
            true
        })
    };
    let found = crate::host::serve::tests::inline(|| {
        let seeds = (1..=SEEDS).filter(|seed| judged(*seed)).take(4);
        seeds.collect::<Vec<_>>()
    });
    println!("seeds {found:?}");
    assert_eq!(
        found.len(),
        4,
        "premise: 4 of {SEEDS} seeds acknowledge an INVALIDATE inside the walk that saved its member's row, and that \
         walk's pass publishes"
    );
}

/// Whether one of `told` answers the INVALIDATE that the client of `left` sent for object `n`. It does where it repeats
/// the request's id, its key, its interval and the epoch of the session that sent it.
fn answered(left: &Left, told: &[Invalidated], n: u8) -> bool {
    let mut sent = left.sent.iter().filter(|sent| sent.key == object_key(n));
    sent.any(|sent| told.contains(sent))
}

#[test]
fn an_acknowledged_invalidate_that_took_a_member_inside_the_walk_of_its_checkpoint_s_pass_holds_across_the_restart()
 {
    let (cuts, others) = (Cell::new([0; 2]), Cell::new(0));
    at_each_cut_behind_an_acknowledgment(|witness, named| {
        let (name, left, row) = (&witness.name, witness.left, &witness.row);
        let n = object_of(row);
        assert!(
            left.paged.contains(&n),
            "{name}: the store holds the page that the owner's acknowledgment rests on"
        );
        let (loaded, got, marks) = witness.restarted();
        assert_eq!(
            (got, marks),
            (Got::Missing, Vec::new()),
            "{name}: the key misses, and each other key answers as behind one durable prefix of the ledger"
        );
        let [behind, over] = cuts.get();
        cuts.set([behind + 1, over + usize::from(named)]);
        if !named {
            return;
        }
        assert!(
            answered(left, &left.told, n),
            "{name}: the client had the INVALIDATED of its own request ahead of the cut"
        );
        let other = |told: &Invalidated| Invalidated {
            request: !told.request,
            ..*told
        };
        let others_told: Vec<_> = left.told.iter().map(other).collect();
        assert!(
            !answered(left, &others_told, n),
            "control: {name}: an answer with another id is not counted"
        );
        let mut staged = loaded.staged.iter().filter(|of| of.key == row.key);
        assert_eq!(
            (staged.next(), staged.next()),
            (Some(row), None),
            "{name}: the rows of the key in the named checkpoint"
        );
        others.set(others.get() + hits(&loaded.served));
    });
    let counts = format!(
        "cuts behind the acknowledgment, and those of them over the checkpoint that holds the row: {:?}; answers with \
         another member's bytes behind the latter: {}",
        cuts.get(),
        others.get()
    );
    println!("{counts}");
    assert!(others.get() > 0, "premise: {counts}");
}

/// A copy of the store of `left` whose coverage pages stand as they were first written, over no removed key.
fn unpaged(left: &Left) -> Shared {
    let store = copied_store(&left.store);
    first_pages(&store);
    assert_eq!(
        paged_in(&store),
        Vec::<u8>::new(),
        "premise: the first pages are empty"
    );
    store
}

/// The code leaves no store without the page, since a page commits ahead of the acknowledgment. The cuts are the case's
/// own over the checkpoint, over the same maintained owner. That owner can give the place of the removed row to a later
/// FILL, and a cut at which one may have used it is not judged ([`left_in_place`]).
#[test]
fn control_with_neither_its_page_nor_its_remove_a_restart_serves_the_key_of_an_invalidate_acknowledged_inside_the_walk()
 {
    let cuts = Cell::new(0);
    at_each_cut_behind_an_acknowledgment(|witness, named| {
        if !named || !left_in_place(witness.left, witness.at, &witness.row) {
            return;
        }
        let (name, n) = (&witness.name, object_of(&witness.row));
        let store = unpaged(witness.left);
        let plant = Planted::Replay(ReplayPlant::NoExclusion);
        let (_, got, marks) = planted(plant, || replaying(|| witness.restarted_from(&store)));
        let held = state_after(&warm_objects(), &witness.left.acked, witness.at);
        assert_eq!(
            got,
            Got::Bytes(held[&n].clone()),
            "control: {name}: with neither the page nor the REMOVE the restart serves the old bytes"
        );
        let covered = format!("COVERED: object {n} is served behind an acknowledged INVALIDATE");
        assert!(marks.contains(&covered), "control: {name}: {marks:?}");
        cuts.set(cuts.get() + 1);
    });
    let counts = format!(
        "cuts over the checkpoint that holds the row: {}",
        cuts.get()
    );
    println!("{counts}");
    assert!(cuts.get() > 0, "premise: {counts}");
}

/// Each restart lacks one of the two, at the cuts that the control above judges. The REMOVE's block stands where each
/// block of the change lies below the first hole that the cut left on the medium.
#[test]
fn control_the_page_alone_keeps_the_key_out_and_the_remove_alone_does_once_its_block_stands() {
    let cuts = Cell::new([0; 2]);
    at_each_cut_behind_an_acknowledgment(|witness, named| {
        if !named || !left_in_place(witness.left, witness.at, &witness.row) {
            return;
        }
        let (name, left, n) = (&witness.name, witness.left, object_of(&witness.row));
        let plant = Planted::Replay(ReplayPlant::NoExclusion);
        let (_, by_page, _) = planted(plant, || replaying(|| witness.restarted()));
        assert_eq!(
            by_page,
            Got::Missing,
            "control: {name}: the page alone keeps the key out"
        );
        let (_, by_remove, _) = witness.restarted_from(&unpaged(left));
        let stands = held_at(name, left.held).whole > witness.at;
        if stands {
            assert_eq!(
                by_remove,
                Got::Missing,
                "control: {name}: the REMOVE alone keeps the key out where its block stands"
            );
        } else {
            let held = state_after(&warm_objects(), &left.acked, witness.at);
            assert_eq!(
                by_remove,
                Got::Bytes(held[&n].clone()),
                "control: {name}: with no page and no whole block of the REMOVE the restart serves the old bytes"
            );
        }
        let [with, without] = cuts.get();
        cuts.set([with + usize::from(stands), without + usize::from(!stands)]);
    });
    let counts = format!(
        "cuts over the checkpoint that holds the row, with the REMOVE's block and without it: {:?}",
        cuts.get()
    );
    println!("{counts}");
    assert!(!cuts.get().contains(&0), "premise: {counts}");
}

/// A place inside the duties' turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Instant {
    /// The pass is about to make its transition, behind the suffix step of the turn where one was due ahead of it. What
    /// the step sent is its write of the shard record.
    BehindStep,
    /// The store is about to take the write of a Publish.
    AheadOfPublish,
    /// The store has taken the write of a Publish, and no turn has adopted its reply.
    BehindPublish,
}

const INSTANTS: [Instant; 3] = [
    Instant::BehindStep,
    Instant::AheadOfPublish,
    Instant::BehindPublish,
];

/// What a turn had done ahead of a cut inside it.
#[derive(Clone, Copy, Debug, Default)]
pub(in super::super) struct Within {
    /// The writes of the shard record by the turn's suffix step.
    steps: usize,
    /// The point of the pass that the duties told their hook.
    point: Option<Point>,
    /// The checkpoint that the record named at the turn's start.
    pub(in super::super) named: Option<NamedCheckpoint>,
}

/// A cut that waits for its turn to come to `at`.
struct Strike {
    at: Instant,
    within: Within,
    cuts: Option<Box<dyn FnOnce() -> Result<CutVolume, String>>>,
    kept: Option<Result<CutVolume, String>>,
}

thread_local! {
    static STRIKE: RefCell<Option<Strike>> = const { RefCell::new(None) };
}

/// Tells a turn under [`struck`] that it stands at `at`. The first turn to stand there runs the cut.
pub(in super::super) fn reached(at: Instant) {
    STRIKE.with_borrow_mut(|strike| {
        if let Some(strike) = strike.as_mut().filter(|strike| strike.at == at)
            && let Some(cuts) = strike.cuts.take()
        {
            strike.kept = Some(cuts());
        }
    });
}

/// `note` what a turn under [`struck`] does ahead of its cut.
fn ahead_of_the_cut(note: impl FnOnce(&mut Within)) {
    STRIKE.with_borrow_mut(|strike| {
        if let Some(strike) = strike.as_mut().filter(|strike| strike.cuts.is_some()) {
            note(&mut strike.within);
        }
    });
}

/// Tells a turn under [`struck`] that its suffix step's write of the shard record committed.
pub(in super::super) fn stepping() {
    ahead_of_the_cut(|within| within.steps += 1);
}

/// What a cut inside a turn left, and what the turn had done ahead of it.
type Struck = (Result<CutVolume, String>, Within);

/// Runs the duties' `turn` with the cut `cuts` at `at` inside it: the writes that wait on the device and the draw are
/// then those of that place. The second value is what the cut left, and `None` where the turn did not come to `at`.
pub(in super::super) fn struck<R>(
    at: Instant,
    cuts: impl FnOnce() -> Result<CutVolume, String> + 'static,
    turn: impl FnOnce() -> R,
) -> (R, Option<Struck>) {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PASS_HOOK.set(None);
            STRIKE.set(None);
        }
    }
    let _cleared = Cleared;
    STRIKE.set(Some(Strike {
        at,
        within: Within::default(),
        cuts: Some(Box::new(cuts)),
        kept: None,
    }));
    PASS_HOOK.set(Some(&|point, _| {
        ahead_of_the_cut(|within| within.point = point);
        reached(Instant::BehindStep);
        false
    }));
    let ran = turn();
    let strike = STRIKE
        .take()
        .expect("the turn leaves its cut armed or fallen");
    (ran, strike.kept.map(|kept| (kept, strike.within)))
}

/// A cut inside a turn. The floor of `left` counts each change in the journal blocks that the cut left whole, and `idle`
/// is the sweep's own.
struct Inside<'l> {
    name: &'l str,
    left: &'l Left,
    idle: usize,
    counts: bool,
}

/// `judge` at each distinct cut that four draws make inside a turn that comes to `at` with the pass of [`PASS`] in
/// flight, with whether the cut counts. A cut behind the step is made where the step wrote the shard record. A cut counts
/// where the durable blocks that the tenure read hold the pass's first FILL and its first INVALIDATE. Behind the step
/// the same turn of the uncut tenure has to move the pass one step on as well. The step has lent the set of checkpoints
/// to the lane, so such a turn finds the pass in `Walking` or in `Writing`. One cut that counts falls behind the first
/// unit and ahead of the write of the next. At each place two draws leave different bytes in one write that waits, those
/// durable blocks hold a change above the last reading with the log idle, and a landed block adds a REMOVE to them.
///
/// The sweep's floor is that last reading, and a tenure that changes a key on most turns seldom leaves the log idle. A
/// restart owes each change whose blocks the cut left whole, so the floor here counts those as well.
fn at_each_cut_inside(at: Instant, judge: impl Fn(&Inside<'_>)) {
    let (seed, of) = PASS;
    let shape = Shape {
        instant: Some(at),
        ..STEPPED
    };
    let _run = crate::storage::device::sim::Run::hold(seed);
    crate::host::serve::tests::inline(|| {
        let whole = tenure_of(seed, STEPPED, None);
        let first_named = |left: &Left| {
            let own = |asked: &&Asked| (asked.to.session, asked.to.capture) == of;
            left.publishes.iter().filter(own).count()
        };
        assert_eq!(
            first_named(&whole),
            1,
            "premise: one write of the uncut tenure's record names the checkpoint of pass {of:?} for the first time"
        );
        let stood = |turn| whole.passes.turns.get(&turn).copied().flatten();
        let (mut cuts, mut states, mut between) = (0, [0; 7], 0);
        let (mut torn, mut raised, mut removed) = (0, 0, 0);
        for turn in whole.first + 1..=whole.rounds {
            let ahead = stood(turn - 1);
            if ahead.is_none_or(|stood| stood.of != of) {
                continue;
            }
            let mut seen = Vec::new();
            let mut images = Vec::new();
            for draw in 0..4 {
                let left = tenure_of(seed, shape, Some((turn - whole.first, draw)));
                let behind_no_step = at == Instant::BehindStep && left.within.steps == 0;
                let Some(pass) = pass_at(&left).filter(|_| !behind_no_step) else {
                    break;
                };
                let drawn = (left.image.clone(), left.released);
                if seen.contains(&drawn) {
                    continue;
                }
                seen.push(drawn);
                let place = format!(
                    "seed {seed}, {at:?} in the turn {} behind the first, draw {draw}",
                    turn - whole.first
                );
                let (idle, held) = (left.durable, held_at(&place, left.held));
                removed += usize::from(held.removed);
                let left = Left {
                    durable: idle.max(held.whole),
                    ..left
                };
                let name = format!(
                    "{place}: {pass:?}, floor {} over {idle}, {:?}, waiting [{}]",
                    left.durable,
                    left.within,
                    regions(&left.waiting)
                );
                assert_eq!(
                    left.passes.stood, ahead,
                    "{name}: the pass of the uncut tenure"
                );
                let (_, durable) = left.own.expect("the tenure's durable end");
                let suffix =
                    own_suffix(&left.record, of.0).expect("the tenure's suffix at the cut");
                assert!(
                    suffix.certified <= durable,
                    "{name}: the record certifies blocks to {}, above the log's durable end {durable}",
                    suffix.certified
                );
                let own = pass.publish.filter(|_| first_named(&left) == 1);
                let names = |named: Option<NamedCheckpoint>| {
                    let earlier = left
                        .within
                        .named
                        .filter(|named| own.is_some_and(|own| own.to != *named));
                    assert!(
                        earlier.is_some() && named.is_some() && pass.named == named,
                        "{name}: the record names the checkpoint of the turn's start ahead of the one write that names \
                         the pass's own for the first time, and the pass's own behind it: {:?}",
                        left.within.named
                    );
                };
                let placed = match at {
                    Instant::BehindStep => {
                        assert_eq!(
                            suffix.certified, durable,
                            "{name}: the step's write certifies the log's durable end"
                        );
                        let next = stood(turn);
                        let moves = ahead
                            .zip(next)
                            .is_some_and(|(ahead, next)| ahead.moves_to(&next));
                        if let Some(Point::UnitWritten(unit)) = left.within.point.filter(|_| moves)
                        {
                            assert_eq!(
                                next.and_then(|next| next.unit),
                                Some(Unit::Written(unit)),
                                "{name}: the turn stages the write of the unit that its hook was told of"
                            );
                        }
                        moves
                    }
                    Instant::AheadOfPublish => {
                        names(left.within.named);
                        true
                    }
                    Instant::BehindPublish => {
                        names(own.map(|own| own.to));
                        true
                    }
                };
                let counts = placed && pass.both.is_some_and(|both| both <= idle.max(held.read));
                println!("{name}, counts: {counts}");
                judge(&Inside {
                    name: &name,
                    left: &left,
                    idle,
                    counts,
                });
                if counts {
                    cuts += 1;
                    states[pass.state] += 1;
                    raised += usize::from(held.read > idle);
                    between +=
                        usize::from(matches!(left.within.point, Some(Point::UnitWritten(_))));
                    images.push(left.image);
                }
            }
            torn += usize::from(images.windows(2).any(|images| images[0] != images[1]));
        }
        let counts = format!(
            "seed {seed}, pass {of:?}, {at:?}: {cuts} cuts, by the state of the pass from Walking to Finishing: \
             {states:?}, {between} between two units and {raised} over a floor above the idle one; {torn} turns whose \
             draws leave different bytes in a write that waits; {removed} draws whose landed blocks add a REMOVE"
        );
        println!("{counts}");
        let reached = match at {
            Instant::BehindStep => between > 0,
            Instant::AheadOfPublish | Instant::BehindPublish => cuts > 0,
        };
        assert!(
            reached && torn > 0 && raised > 0 && removed > 0,
            "premise: a turn is cut at this place over durable blocks that hold both kinds of change and one above the \
             last idle log, two draws differ in a write that waits, a landed block adds a REMOVE, and behind its step's \
             write of the shard record a cut falls in Writing, ahead of the write of a later unit: {counts}"
        );
    });
}

#[test]
fn a_restart_behind_a_cut_at_each_of_three_places_inside_a_turn_serves_a_durable_prefix_of_the_ledger()
 {
    for at in INSTANTS {
        at_each_cut_inside(at, |cut| {
            let (_, (_, marks)) = restarted(cut.name, cut.left);
            assert_eq!(marks, Vec::<String>::new(), "{}", cut.name);
        });
    }
}

#[test]
fn control_a_replay_that_excludes_nothing_serves_no_prefix_behind_a_cut_at_each_of_three_places_inside_a_turn()
 {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the planted replay restores a removed entry over units that no later object took",
    );
    for at in INSTANTS {
        at_each_cut_inside(at, |cut| {
            let (name, left) = (cut.name, cut.left);
            if !cut.counts {
                return;
            }
            let (clean, (_, unmarked)) = restarted(name, left);
            assert_eq!(unmarked, Vec::<String>::new(), "control: {name}: no plant");
            let plant = Planted::Replay(ReplayPlant::NoExclusion);
            let (loaded, (_, marks)) = planted(plant, || replaying(|| restarted(name, left)));
            let prefix = marked_with_answers(&marks, "PREFIX: the served set equals no prefix");
            let returned = resurrected(left, &clean.served, &loaded.served);
            assert!(
                prefix && !returned.is_empty(),
                "control: {name}: a replay that excludes nothing serves the bytes of a removed object and no prefix of \
                 the ledger: {returned:?}, {marks:?}"
            );
        });
    }
}

/// The lost block is the last durable one and lies above the record's certified end. The control takes the cuts at which a
/// write waits and changed no sector, so the restart takes the loss for the end of the log.
#[test]
fn control_a_lost_durable_block_serves_a_prefix_below_the_floor_of_a_cut_ahead_of_the_publish() {
    let (judged, told) = (Cell::new(0), Cell::new(0));
    at_each_cut_inside(Instant::AheadOfPublish, |cut| {
        let (name, left, floor) = (cut.name, cut.left, cut.left.durable);
        if left.waiting.is_empty() || !left.landed.is_empty() {
            return;
        }
        let (_, (_, unmarked)) = restarted(name, left);
        assert_eq!(unmarked, Vec::<String>::new(), "control: {name}: no plant");
        let (_, durable) = left.own.expect("the tenure's durable end");
        let suffix = own_suffix(&left.record, PASS.1.0).expect("the tenure's suffix at the cut");
        assert!(
            suffix.certified < durable,
            "premise: control: {name}: the block to lose lies above the certified end {} and is the last below {durable}",
            suffix.certified
        );
        let block = unit_at(&left.media, durable - 1);
        planted(Planted::DurableBlock, || damage(left));
        assert_ne!(
            unit_at(&left.media, durable - 1),
            block,
            "control: {name}: the last durable block is lost"
        );
        let (_, (harmed, marks)) = restarted(name, left);
        println!(
            "control: {name}: without its last durable block the restart serves the prefix {harmed:?}, over an idle \
             floor of {} and a floor of {floor}",
            cut.idle
        );
        assert!(
            marked_with_answers(&marks, "DURABLE: the served prefix"),
            "control: {name}: a restart without the last durable block serves less than the floor: {marks:?}"
        );
        judged.set(judged.get() + 1);
        let between = harmed.is_some_and(|harmed| (cut.idle..floor).contains(&harmed));
        told.set(told.get() + usize::from(between));
    });
    assert!(
        judged.get() > 0 && told.get() > 0,
        "premise: a draw keeps the old bytes of the write that waits, and the harmed prefix falls below the floor of \
         durable blocks and not below the idle one: {} and {} cuts",
        judged.get(),
        told.get()
    );
}
