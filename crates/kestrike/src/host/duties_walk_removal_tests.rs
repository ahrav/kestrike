//! An INVALIDATE inside the walk of a capture pass, ahead of the walk's visit to the member, leaves the member's row in
//! the checkpoint that the pass publishes. The cases judge a restart that loads this checkpoint and learns of the
//! removal from the journal's REMOVE alone. Further cases count the states of a pass that a sweep cuts behind: over the
//! warm sweeps together, over the sweeps that a takeover follows, and for one pass of one tenure. That pass is then cut
//! at three places inside a turn.

use super::*;
use crate::host::duties::capture::Unit;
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
    /// Whether the pass waits for the read-back of a unit.
    reading: bool,
    /// The ledger's length when the pass began, ahead of the change of that turn.
    began: usize,
}

/// The capture pass in flight at a cut, with the FILLs and the INVALIDATEs that the ledger took since it began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct AtCut {
    of: PassOf,
    state: usize,
    /// Whether a read-back of the pass was out on the device.
    reading: bool,
    changes: [usize; 2],
    /// The pass's Publish where the store was asked for it, and the checkpoint that the cut's record names.
    publish: Option<Asked>,
    named: Option<NamedCheckpoint>,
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
            let (state, unit) = step_of(pass);
            Some(Stood {
                of,
                state: usize::from(state) - 1,
                reading: matches!(unit, Some(Unit::Reading(..))),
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
    let stood = left.passes.stood.filter(|_| left.ended.is_none())?;
    let since = &left.acked[stood.began..];
    let fill = |of: &&Mutation| matches!(of, Mutation::Fill(..));
    let fills = since.iter().filter(fill).count();
    let own = |asked: &&Asked| (asked.to.session, asked.to.capture) == stood.of;
    Some(AtCut {
        of: stood.of,
        state: stood.state,
        reading: stood.reading && left.reading,
        changes: [fills, since.len() - fills],
        publish: left.publishes.iter().rfind(own).copied(),
        named: left.record.checkpoint,
    })
}

/// The cuts of a sweep's tenures behind each state of a pass, from `Walking` to `Finishing`, with a change acknowledged
/// since the pass began, and those with a FILL and with an INVALIDATE among them.
#[derive(Debug, Default)]
struct Counts {
    states: [usize; 7],
    kinds: [usize; 2],
    /// The cuts with a unit's read-back out, with a change or with none.
    reading: usize,
}

impl Counts {
    fn of(name: &str, shape: Shape, tenures: &[(u64, usize)]) -> Self {
        let mut counts = Self::default();
        for &(seed, prior) in tenures {
            let swept = swept(seed, prior, 4, shape, Base::Warm);
            unmarked(name, &swept);
            for pass in swept.rows.iter().filter_map(|row| row.pass) {
                let AtCut { state, changes, .. } = pass;
                counts.states[state] += usize::from(changes != [0, 0]);
                counts.kinds[0] += usize::from(changes[0] > 0);
                counts.kinds[1] += usize::from(changes[1] > 0);
                counts.reading += usize::from(pass.reading);
            }
        }
        counts
    }

    /// Holds the tenures to a cut behind each of the seven states and to a cut with each kind of change.
    fn each_reached(&self) {
        let Self { states, kinds, .. } = self;
        let counts = format!(
            "cuts with a change acknowledged since the pass began, by its state from Walking to Finishing: {states:?}; \
             with a FILL and with an INVALIDATE among them: {kinds:?}"
        );
        println!("{counts}");
        let reached = states.iter().chain(kinds).all(|cuts| *cuts > 0);
        assert!(reached, "premise: {counts}");
    }
}

#[test]
fn the_warm_sweeps_cut_behind_each_state_of_a_pass_with_a_change_acknowledged_since_it_began() {
    Counts::of("warm", PLAIN, &[(1, 0), (2, 0), (1, 1), (3, 2)]).each_reached();
}

const TAKEN: Shape = Shape {
    takeover: true,
    ..PLAIN
};

#[test]
fn the_standby_takes_over_behind_each_state_of_a_pass_with_a_change_acknowledged_since_it_began_and_behind_a_read_back_that_is_out()
 {
    let counts = Counts::of("takeover", TAKEN, &[(1, 0), (2, 1), (1, 3)]);
    counts.each_reached();
    println!("cuts with a unit's read-back out: {}", counts.reading);
    assert!(
        counts.reading > 0,
        "premise: a cut falls while the device holds the read-back of a unit"
    );
}

/// A takeover of a tenure whose store answers some requests with a fault.
const UNANSWERED_STORE: Shape = Shape {
    faults: Some(7),
    ..TAKEN
};

/// The first seed whose uncut tenure has a Publish that the store answers with a timeout, with its write committed as
/// `commit` says.
fn timed_out(commit: bool) -> u64 {
    let asks = |seed: &u64| {
        let _run = crate::storage::device::sim::Run::hold(*seed);
        let whole = tenure_of(*seed, UNANSWERED_STORE, None);
        let arm = Some(Arm::Timeout { commit });
        whole.publishes.iter().any(|asked| asked.arm == arm)
    };
    let found = crate::host::serve::tests::inline(|| (1..=SEEDS).find(asks));
    found.unwrap_or_else(|| {
        panic!("premise: one of {SEEDS} seeds has a Publish that times out with its write committed: {commit}")
    })
}

#[test]
fn the_standby_takes_over_behind_a_publish_that_timed_out_with_its_write_committed_and_with_it_not_applied()
 {
    const PUBLISHING: usize = 5;
    for commit in [true, false] {
        let seed = timed_out(commit);
        let swept = swept(seed, 0, 4, UNANSWERED_STORE, Base::Warm);
        unmarked("takeover under store faults", &swept);
        let unanswered = |pass: &AtCut| {
            let arm = Some(Arm::Timeout { commit });
            let names = |asked: Asked| match commit {
                true => Some(asked.to),
                false => asked.from,
            };
            pass.state == PUBLISHING
                && pass.named.is_some()
                && pass.publish.filter(|asked| asked.arm == arm).map(names) == Some(pass.named)
        };
        let passes = swept.rows.iter().filter_map(|row| row.pass);
        let cuts = passes.filter(unanswered).count();
        println!("seed {seed}: {cuts} cuts behind a Publish that timed out, committed: {commit}");
        assert!(
            cuts > 0,
            "premise: seed {seed}: a cut in Publishing whose record names the pass's own checkpoint where the write \
             committed and the earlier one where it did not: committed {commit}"
        );
    }
}

#[test]
fn control_a_replay_that_excludes_nothing_fails_the_takeover_sweep() {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the planted replay restores a removed entry over units that no later object took",
    );
    let unexcluded = under(Planted::Replay(ReplayPlant::NoExclusion), TAKEN);
    let failure = failure_of("takeover", &unexcluded);
    assert!(
        failure.contains("PREFIX: the served set equals no prefix"),
        "{failure}"
    );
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

/// Restarts over a copy of the volume of `left`, and returns the load and the marks that the sweep's judgment gives its
/// twelve answers.
fn restarted(name: &str, left: &Left) -> (Loaded, Vec<String>) {
    let loaded = restarted_over(&(left.store.clone(), left.media.clone()));
    let named = |record: &ShardRecord| (record.checkpoint, record.cut);
    assert!(
        loaded.warm && named(&loaded.record) == named(&left.record),
        "{name}: the restart loads {:?}",
        loaded.record
    );
    let (_, marks) = prefix_and_marks(&left.ledger(), &warm_objects(), &loaded.served);
    (loaded, marks)
}

impl Witness<'_> {
    /// [`restarted`], with the answer for the row's key.
    fn restarted(&self) -> (Loaded, Got, Vec<String>) {
        let (loaded, marks) = restarted(&self.name, self.left);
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

/// A cut that waits for its turn to come to `at`.
struct Strike {
    at: Instant,
    /// The writes of the shard record by the turn's suffix step ahead of the cut.
    steps: usize,
    falls: Option<Box<dyn FnOnce() -> Result<Fell, String>>>,
    fell: Option<Result<Fell, String>>,
}

thread_local! {
    static STRIKE: RefCell<Option<Strike>> = const { RefCell::new(None) };
}

/// Tells a turn under [`struck`] that it stands at `at`. The first turn to stand there runs the cut.
pub(in super::super) fn reached(at: Instant) {
    STRIKE.with_borrow_mut(|strike| {
        if let Some(strike) = strike.as_mut().filter(|strike| strike.at == at)
            && let Some(falls) = strike.falls.take()
        {
            strike.fell = Some(falls());
        }
    });
}

/// Tells a turn under [`struck`] that its suffix step sends a write of the shard record.
pub(in super::super) fn stepping() {
    STRIKE.with_borrow_mut(|strike| {
        if let Some(strike) = strike.as_mut().filter(|strike| strike.falls.is_some()) {
            strike.steps += 1;
        }
    });
}

/// Runs the duties' `turn` with the cut `falls` at `at` inside it. The second value is what the cut left, with the count
/// of the step's writes of the shard record ahead of it, and `None` where the turn did not come to `at`.
pub(in super::super) fn struck<R>(
    at: Instant,
    falls: impl FnOnce() -> Result<Fell, String> + 'static,
    turn: impl FnOnce() -> R,
) -> (R, Option<(Result<Fell, String>, usize)>) {
    use crate::host::lane::PASS_HOOK;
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
        steps: 0,
        falls: Some(Box::new(falls)),
        fell: None,
    }));
    PASS_HOOK.set(Some(&|_, _| {
        reached(Instant::BehindStep);
        false
    }));
    let ran = turn();
    let strike = STRIKE
        .take()
        .expect("the turn leaves its cut armed or fallen");
    (ran, strike.fell.map(|fell| (fell, strike.steps)))
}

/// `judge` at each cut inside a turn that comes to `at` with the pass of [`PASS`] in flight, under four draws. A turn
/// whose suffix step made no write of the shard record ahead of the pass is not cut behind the step. The record at each
/// cut certifies nothing above the end at which the durable floor was noted, so the floor holds each certified change.
fn at_each_cut_inside(at: Instant, judge: impl Fn(&str, &Left)) {
    let (seed, of) = PASS;
    let shape = Shape {
        instant: Some(at),
        ..WALKED
    };
    let _run = crate::storage::device::sim::Run::hold(seed);
    crate::host::serve::tests::inline(|| {
        let whole = tenure_of(seed, WALKED, None);
        let (mut cuts, mut states) = (0, [0; 7]);
        for round in 1..=whole.rounds - whole.first {
            for draw in 0..4 {
                let left = tenure_of(seed, shape, Some((round, draw)));
                let Some(pass) = pass_at(&left).filter(|pass| left.cut && pass.of == of) else {
                    break;
                };
                let name = format!(
                    "seed {seed}, {at:?} in the turn {round} behind the first, draw {draw}: {pass:?}, {} writes of the \
                     shard record by the turn's step",
                    left.steps
                );
                match at {
                    Instant::BehindStep if left.steps == 0 => break,
                    Instant::BehindStep => {}
                    Instant::AheadOfPublish | Instant::BehindPublish => {
                        let names = |asked: Asked| match at {
                            Instant::AheadOfPublish => asked.from,
                            _ => Some(asked.to),
                        };
                        assert!(
                            pass.named.is_some() && pass.publish.map(names) == Some(pass.named),
                            "{name}: ahead of the store's write of its Publish the record names the earlier \
                             checkpoint, and behind it the pass's own"
                        );
                    }
                }
                let own = own_suffix(&left.record, of.0).expect("the tenure's suffix at the cut");
                assert!(
                    own.certified <= left.settled,
                    "{name}: the record certifies blocks to {}, above the end {} at which the durable floor {} was noted",
                    own.certified,
                    left.settled,
                    left.durable
                );
                println!("{name}");
                judge(&name, &left);
                cuts += 1;
                states[pass.state] += 1;
            }
        }
        println!(
            "{at:?}: {cuts} cuts, by the state of the pass from Walking to Finishing: {states:?}"
        );
        assert!(
            cuts > 0,
            "premise: a turn of seed {seed} comes to {at:?} with pass {of:?} in flight, behind its step's write of \
             the shard record where it is cut behind the step"
        );
    });
}

#[test]
fn a_restart_behind_a_cut_at_each_of_three_places_inside_a_turn_serves_a_durable_prefix_of_the_ledger()
 {
    for at in INSTANTS {
        at_each_cut_inside(at, |name, left| {
            let (_, marks) = restarted(name, left);
            assert_eq!(marks, Vec::<String>::new(), "{name}");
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
        let prefixes = Cell::new(0);
        at_each_cut_inside(at, |name, left| {
            let plant = Planted::Replay(ReplayPlant::NoExclusion);
            let (_, marks) = planted(plant, || replaying(|| restarted(name, left)));
            println!("control: {marks:?}");
            let prefix =
                |mark: &String| mark.starts_with("PREFIX: the served set equals no prefix");
            prefixes.set(prefixes.get() + usize::from(marks.iter().any(prefix)));
        });
        assert!(
            prefixes.get() > 0,
            "control: {at:?}: a replay that excludes nothing serves no prefix of the ledger behind a cut"
        );
    }
}
