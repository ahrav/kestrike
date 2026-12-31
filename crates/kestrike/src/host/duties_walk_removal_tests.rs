//! An INVALIDATE inside the walk of a capture pass, ahead of the walk's visit to the member, leaves the member's row in
//! the checkpoint that the pass publishes. The cases judge a restart that loads this checkpoint and learns of the
//! removal from the journal's REMOVE alone. Further cases count the states of a pass that a sweep cuts behind: over the
//! warm sweeps together, and for one pass of one tenure.

use super::*;
use crate::host::duties::capture_tests::step_of;
use crate::storage::CaptureError;

/// The owner's session and the counter of a capture pass.
type PassOf = (u64, u32);

/// A capture pass that a serving turn left in flight.
#[derive(Clone, Copy, Debug)]
struct Stood {
    of: PassOf,
    /// Counted from 0 at `Walking` to 6 at `Finishing`.
    state: usize,
    /// The ledger's length when the pass began, ahead of the change of that turn.
    began: usize,
}

/// The capture pass in flight at a cut, with the FILLs and the INVALIDATEs that the ledger took since it began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct AtCut {
    of: PassOf,
    state: usize,
    changes: [usize; 2],
}

/// What a tenure noted of its capture passes on each turn, behind the duties' part of the turn and behind its change.
#[derive(Clone, Debug, Default)]
pub(in super::super) struct PassNotes {
    /// The pass that the last serving turn left in flight.
    stood: Option<Stood>,
    /// The pass in its walk behind a copied member, with the ledger's length and the side list's ahead of the change.
    walk: Option<(PassOf, usize, Result<usize, CaptureError>)>,
    /// Each INVALIDATE that grew the side list of such a pass, by its index in the ledger.
    saved: Vec<(PassOf, usize)>,
    /// The ledger's length at the last FILL that was refused, which can have written its payload units.
    pub(in super::super) refused: usize,
}

impl PassNotes {
    /// Notes the pass that the duties' part of a turn left, ahead of the turn's change to a ledger of `ledger` entries.
    pub(in super::super) fn turned(
        &mut self,
        storage: &Storage<TestPlatform>,
        pass: Option<&Pass>,
        session: u64,
        ledger: usize,
    ) {
        self.stood = pass.and_then(|pass| {
            let of = (session, counter_of(pass)?);
            let before = self.stood.filter(|stood| stood.of == of);
            Some(Stood {
                of,
                state: usize::from(step_of(pass).0) - 1,
                began: before.map_or(ledger, |stood| stood.began),
            })
        });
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
    let Stood { of, state, began } = left.passes.stood.filter(|_| left.ended.is_none())?;
    let since = &left.acked[began..];
    let fill = |of: &&Mutation| matches!(of, Mutation::Fill(..));
    let fills = since.iter().filter(fill).count();
    Some(AtCut {
        of,
        state,
        changes: [fills, since.len() - fills],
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

const WALKED: Shape = Shape {
    ahead: true,
    walk: Some(4),
    ..PLAIN
};

/// The seed of a tenure of [`WALKED`] behind no earlier tenure, and one of its passes.
const PASS: (u64, PassOf) = (1, (2, 1));

#[test]
fn one_pass_is_cut_behind_each_of_its_seven_states_with_a_fill_and_an_invalidate_acknowledged_since_it_began()
 {
    let (seed, of) = PASS;
    let swept = swept(seed, 0, 4, WALKED, Base::Warm);
    unmarked("walk of four slots", &swept);
    let mut cuts = [0; 7];
    for pass in swept.rows.iter().filter_map(|row| row.pass) {
        cuts[pass.state] += usize::from(pass.of == of && !pass.changes.contains(&0));
    }
    let counts = format!(
        "cuts of pass {of:?} of seed {seed} with a FILL and an INVALIDATE acknowledged since it began, by its state \
         from Walking to Finishing: {cuts:?}"
    );
    println!("{counts}");
    assert!(!cuts.contains(&0), "premise: {counts}");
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
    let Notes { turns, changes, .. } = &left.notes;
    let removed = |&(of, at): &(PassOf, usize)| {
        if named != Some(of) || at >= left.durable || left.passes.refused > at {
            return None;
        }
        let ahead = turns.iter().rfind(|noted| noted.changes == at);
        let ahead = ahead.expect("a note ahead of the INVALIDATE");
        let row = row_of(changes[at].0, &ahead.rows).expect("a note of the row that it took");
        assert!(
            (ahead.walk).is_some_and(|(pass, cursor)| pass == of.1 && cursor <= row.slot()),
            "pass {of:?} saved slot {} with its walk (pass, first slot not visited) at {:?}",
            row.slot(),
            ahead.walk
        );
        let later = changes[at + 1..].iter().filter_map(|(_, row)| row.clone());
        stands_free(&row, &later.collect::<Vec<_>>()).then_some((at, row))
    };
    left.passes.saved.iter().filter_map(removed).collect()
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

impl Witness<'_> {
    /// Restarts over a copy of the cut's volume, and returns the load, its answer for the row's key and the marks that
    /// the sweep's judgment gives its twelve answers.
    fn restarted(&self) -> (Loaded, Got, Vec<String>) {
        let loaded = restarted_over(&(self.left.store.clone(), self.left.media.clone()));
        let named = |record: &ShardRecord| (record.checkpoint, record.cut);
        assert!(
            loaded.warm && named(&loaded.record) == named(&self.left.record),
            "{}: the restart loads {:?}",
            self.name,
            loaded.record
        );
        let got = loaded.served[&object_of(&self.row)].clone();
        let (_, marks) = prefix_and_marks(&self.left.ledger(), &warm_objects(), &loaded.served);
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
            assert_eq!(witness.restarted().1, Got::Missing, "{name}");
            let plant = Planted::Replay(ReplayPlant::NoExclusion);
            let (_, got, marks) = planted(plant, || replaying(|| witness.restarted()));
            let held = state_after(&warm_objects(), &witness.left.acked, witness.at);
            assert_eq!(
                got,
                Got::Bytes(held[&n].clone()),
                "control: {name}: a replay that excludes nothing serves the bytes held ahead of the INVALIDATE"
            );
            println!("control: {name}: {marks:?}");
            let marked = |of| marks.iter().any(|mark| mark.starts_with(of));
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
