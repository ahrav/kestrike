//! A takeover history that loses the owner's host behind a fill acknowledged while the owner's store client was in an
//! outage, in two arms told apart by where the block of the fill's INSERT stood at the loss.
//!
//! The property is the one the obligation record
//! `a-fill-acknowledged-under-a-store-fault-is-served-where-its-block-landed-and-is-the-tail-where-it-did-not` states,
//! by the rows "An acknowledged mutation" and "The unflushed tail of a suffix" of `docs/durability-guarantees.md`: a
//! whole record that landed ahead of its suffix's first hole replays whether or not the store had certified its block,
//! and a record that did not land may be lost with the tail.
//!
//! The history. Tenure A leaves objects 1 to 4 in its checkpoint and is lost. C takes the shard over, loads warm and
//! opens its suffix over the record that names that checkpoint. An outage then stops every request of C's own store
//! client ([`OwnStore`]) and stands to C's end; the world's store stays whole for every other reader. C reads the
//! shard record and is refused, and runs one store step on the read it holds, which has nothing to certify and sends
//! nothing. With the log idle, C fills [`FILL`], and the fill's publication acknowledges it. The publication is the
//! owner's own and stands in for a client's reply. C's host is lost where its `serve` call returns, with no close and
//! no quiesce. The reconciler designates a fresh host D, which takes over, loads warm and then reads every object.
//!
//! The arms ([`Arm`]) differ in what C does between the fill and its loss. In `Kept` a capture pass seals the block, C's
//! rounds land it, and a second store step tries to certify it: the outage stops the step's one write, so the certified
//! end stays at the suffix's start. In `Tail` nothing follows the fill, so the record stays in the open block. No
//! tenure of the history runs a Publish, so no checkpoint captures the fill.
//!
//! The position ([`Position`]) is read with no GET, ahead of D's takeover, and each arm requires its own as a premise:
//! the log's head and queue around the fill give the record's last block, and at the loss the durable prefix is C's
//! account of that block and the block's unit is the medium's. A run in which the two disagree, or whose medium still
//! holds a command, is neither arm's and fails its premise.
//!
//! The arms share one judge ([`judge_recovery`]), which takes the retained set: `Kept` retains the fill and `Tail` does
//! not. The control judges a run placed as `Tail` by the judge of `Kept`, with the fill joined to the oracle's retained
//! set though its block never landed. D's load restores no entry for it, and the oracle fails the history by its rule
//! "a retained entry outside every damage set was lost on host loss".
//!
//! What the history does not show. It runs no position in which the store had certified the block and none in which
//! the block's write is outstanding, whose neighbors are the arms `Landed` and `Lost` of `held_write`. A load counts
//! an unflushed tail wherever a suffix's recorded range ends in a block that no tenure wrote, as C's does in both
//! arms, so the tail count tells no lost INSERT from none and names no object.

use super::held_write::durable;
use super::*;
use crate::failover::records::{CoveragePage, Suffix};
use crate::failover::retire::Target;
use crate::oracle::{ActionKind, OpId, Row};
use crate::storage::checkpoint::{
    LostTries, PossiblyNamed, SuffixBounds, SuffixDue, WriteRefused, suffix_step,
};
use crate::storage::device::BlockWrite;
use crate::storage::portable::scripted::TEST_EARLIEST;
use crate::storage::store::sim::{ActorFaults, Faulted, MemLog, Sent};
use crate::storage::store::{Key, Read, StoreError};
use crate::storage::warm_sim::{SuffixRecord, block_unit, layout, whole_block_records};
use crate::storage::{Basis, CaptureEntry, RecoveryReport};

/// The object C fills under the outage: a key of no object of A's cut.
const FILL: u8 = 5;
/// The actor of C's own store client, the one that the outage names.
const C_ACTOR: u32 = 1;
/// The latest bound of the one reading D's clock provider gives ([`open`]).
const D_LATEST: u64 = TEST_EARLIEST + 2_000_000;

/// The bounds of C's suffix: the world's, with a reservation one block wider, under which one landed block makes no
/// extension of the reserved end due. A store step behind the block then sends its certification or nothing.
fn bounds() -> SuffixBounds {
    SuffixBounds {
        step: SUFFIX_STEP + 1,
        ..suffix_bounds()
    }
}

/// Where C leaves the block of the fill's INSERT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arm {
    /// On the medium, at or above the certified end: sealed and landed, and never certified.
    Kept,
    /// Off the medium: the record stays in the open block.
    Tail,
}

/// C's own client of the world's store inside its outage, with the shard record C read ahead of it.
struct OwnStore {
    client: StoreClient<Faulted<Shared>, MemLog>,
    faults: Rc<RefCell<ActorFaults>>,
    possible: PossiblyNamed,
    key: Key,
    held: Read<ShardRecord>,
}

impl OwnStore {
    /// Opens the client of `serving`'s tenure, reads the shard record, which names the tenure's open suffix, and starts
    /// the outage, which has no end.
    fn in_an_outage(world: &World, serving: &Serving<'_>) -> Self {
        let faults = Rc::new(RefCell::new(ActorFaults::default()));
        let reach = Faulted {
            inner: world.records.clone(),
            actor: C_ACTOR,
            faults: Rc::clone(&faults),
        };
        let mut client = StoreClient::open(reach, MemLog::default()).expect("premise: C's client");
        let key = Key::Shard(world.shard);
        let held = client.read::<ShardRecord>(key);
        let held = held.expect("premise: C reads the shard record ahead of the outage");
        let tenure = serving.tenure;
        let session = crate::net::ownership::session_of(tenure.g as u32, tenure.a as u32);
        let named = held.value().checkpoint;
        let possible = PossiblyNamed::new((world.shard, session), layout(), named);
        faults.borrow_mut().outage(Some(C_ACTOR), 0, u64::MAX);
        Self {
            client,
            faults,
            possible,
            key,
            held,
        }
    }

    /// The requests the client sent, by key.
    fn sent(&self) -> Vec<(Key, Sent)> {
        self.faults.borrow().sent_by(C_ACTOR)
    }

    /// One store step of the tenure on the read C holds: the version of the record it returns, or its refusal. Its
    /// premise: the step sampled the open log under C's own record, so it lost no try and returned the log's signals,
    /// none of which is due.
    fn step(&mut self, serving: &Serving<'_>) -> Result<u64, WriteRefused> {
        let tenure = (self.held.clone(), Target::of(self.held.value()));
        let mut lost = LostTries::default();
        let (stepped, due) = suffix_step(
            &mut self.client,
            &mut self.possible,
            tenure,
            serving.storage,
            bounds(),
            &mut lost,
        );
        assert_eq!(
            (due, lost),
            (Some(SuffixDue::default()), LostTries::default()),
            "premise: the store step samples C's open log"
        );
        stepped.map(|read| read.version().get())
    }

    /// The outage as C's client meets it with C's log idle: a read of the shard record is refused, and the store step
    /// beside it returns the read C held unchanged and sends nothing, since the log has nothing to certify and no end to
    /// extend.
    fn refuses_a_read_beside_an_idle_step(&mut self, serving: &Serving<'_>) {
        let read = self.client.read::<ShardRecord>(self.key).map(drop);
        assert_eq!(
            read,
            Err(StoreError::Unavailable),
            "premise: the outage refuses C's read"
        );
        let sent = Sent {
            reads: 2,
            writes: 0,
            stopped: 1,
        };
        assert_eq!(
            (self.step(serving), self.sent()),
            (Ok(self.held.version().get()), vec![(self.key, sent)]),
            "premise: the idle step returns its read, and C's client sent its two reads alone"
        );
    }

    /// The store step behind the block's landing sends one write, the certification of the block ([`bounds`]), which the
    /// outage stops ahead of the store.
    fn refuses_the_certification(&mut self, serving: &Serving<'_>) {
        let sent = Sent {
            reads: 2,
            writes: 1,
            stopped: 2,
        };
        assert_eq!(
            (self.step(serving), self.sent()),
            (
                Err(WriteRefused::Store(StoreError::Unknown)),
                vec![(self.key, sent)]
            ),
            "premise: the outage stops the certification of the landed block"
        );
    }
}

/// Where the fill's INSERT stood when C's host was lost, read with no GET.
#[derive(Debug, PartialEq, Eq)]
struct Position {
    /// What renews C's serving window, and whether the outage of C's store client still stood.
    basis: Option<Basis>,
    outage: bool,
    /// The last block of the INSERT's record.
    last: u64,
    /// C's durable prefix, and the certified end of C's suffix in the store's record.
    durable: u64,
    certified: u64,
    /// The commands and the undelivered completions that C's medium held.
    outstanding: usize,
    /// Whether the block's unit held the bytes it held before C attached, and whether it held the INSERT whole and
    /// alone, with a present expiry pair whose deadline is later than D's reading.
    untouched: bool,
    inserted: bool,
}

/// What D's recovery and its GETs showed behind one arm's loss.
struct Seen {
    /// The load's outcome and its report, taken ahead of every GET.
    outcome: MetadataOutcome,
    report: RecoveryReport,
    /// Each hit's object with the bytes the client received, ascending, and each object that missed. D's GETs are the
    /// history's only ones.
    hits: Vec<(u8, Vec<u8>)>,
    missed: Vec<u8>,
    /// The operation that captured the fill, in the history of the fill's key group, where the run joined the fill.
    joined: Option<OpId>,
    /// The world's judgment of the whole history.
    judged: Result<Vec<Preserved>, Verdict>,
}

/// C fills [`FILL`] with its log idle. Its premises: the fill's publication acknowledges it, its record lies whole in
/// the open block, no block of the log is durable behind it that was not ahead of it, and the world's store received no
/// request over it. Returns the last block of the record.
fn acknowledged(world: &mut World, serving: &mut Serving<'_>) -> u64 {
    let read = |world: &World, serving: &Serving<'_>| {
        let log = (serving.storage)
            .with_suffix(|log| ((log.head(), log.durable()), log.queued(), log.last_block()));
        let log = log.expect("premise: the capture mutex is free");
        (log, world.records.0.borrow().asked())
    };
    let ((ends, queued, _), asked) = read(world, serving);
    assert_eq!(queued, (0, 0), "premise: C's log is idle ahead of the fill");
    let published = serving.fill(world, FILL);
    assert!(published, "premise: C publishes the fill");
    let ((behind, (blocks, bytes), last), asked_behind) = read(world, serving);
    assert_eq!(
        (behind, blocks, bytes > 0, last, asked_behind),
        (ends, 1, true, ends.0, asked),
        "premise: the fill's record lies in the open block, and its publication waited for no block and no store"
    );
    last
}

/// What C's loss left of the fill: the last block of the INSERT's record, and C's suffix as the store's record names it.
struct Left {
    last: u64,
    suffix: Suffix,
}

/// C's tenure, from its takeover to its loss. `joined` joins the fill to the oracle's retained set while C holds it
/// resident, whether or not its block landed.
///
/// # Panics
///
/// Under `premise:` where the tenure did not place the fill as `arm` states.
fn lose_c(world: &mut World, arm: Arm, joined: bool) -> Left {
    let owner = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert_eq!(
            serving.storage.block_write(),
            Some(BlockWrite::Atomic),
            "premise: the volume writes its metadata blocks whole"
        );
        let opened = serving.open_suffix_under(&world.records, bounds());
        assert!(opened, "premise: C's suffix opens");
        let mut own = OwnStore::in_an_outage(world, serving);
        own.refuses_a_read_beside_an_idle_step(serving);
        let last = acknowledged(world, serving);
        if arm == Arm::Kept {
            serving.capture_pass();
            serving.run_until_quiet();
            own.refuses_the_certification(serving);
        }
        if joined {
            let resident = world.join_fill(serving, FILL);
            assert!(resident, "premise: the fill is resident at the loss");
        }
        let suffix = serving.storage.with_suffix(|log| log.recorded());
        let suffix = suffix.expect("premise: the capture mutex is free");
        let record = restart_tests::shard_now(&world.records);
        assert!(
            record == *own.held.value() && record.ancestry.as_slice().last() == Some(&suffix),
            "premise: the store's record stands as C read it ahead of the outage, and its last suffix is C's log's"
        );
        let unit = block_unit(last);
        let held = whole_block_records(&world.unit(unit), suffix.session, last);
        let live = |entry: &CaptureEntry| entry.lifetime_ms > 0 && entry.deadline_ns > D_LATEST;
        let inserted = matches!(
            held.as_deref(),
            Some([SuffixRecord::Insert(entry)]) if entry.key == object_key(FILL) && live(entry)
        );
        let position = Position {
            basis: serving.owner.authority_report().basis,
            outage: own.faults.borrow().out(C_ACTOR),
            last,
            durable: durable(serving),
            certified: suffix.certified,
            outstanding: serving.control.outstanding(),
            untouched: world.as_written(u64::from(unit)),
            inserted,
        };
        // A's cut is 0 and no tenure ahead of C recorded a suffix, so C's first block is LSN 0.
        let landed = arm == Arm::Kept;
        let expected = Position {
            basis: Some(Basis::Report),
            outage: true,
            last: 0,
            durable: u64::from(landed),
            certified: 0,
            outstanding: 0,
            untouched: !landed,
            inserted: landed,
        };
        assert_eq!(
            position, expected,
            "premise: {arm:?}: the fill's position at C's loss"
        );
        Left { last, suffix }
    };
    serve_taken(world, c_host(), owner)
}

/// D's takeover behind C's loss, its load and its GET of every object.
///
/// # Panics
///
/// Where the record that D's takeover returned, from which its load reads, names other than A's checkpoint at a cut at
/// or below the fill's block with C's suffix the last behind it, and under `premise:` where the coverage that D fenced
/// excludes a version of the fill's key.
fn recovered(mut world: World, left: &Left) -> Seen {
    world.designate_fresh();
    let loaded = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        let report = serving.owner.recovery_report();
        let (cut, ancestry) = &serving.journal;
        assert!(
            serving.restores == Some(world.a.named)
                && *cut <= left.last
                && ancestry.as_slice().last() == Some(&left.suffix),
            "D loads from A's checkpoint at a cut at or below the fill's block, with C's suffix the last behind it"
        );
        if outcome == MetadataOutcome::Open {
            serving.read_all(world);
        }
        (outcome, report)
    };
    let (outcome, report) = serve_taken(&mut world, d_host(), loaded);
    let page = store_client(&world.records).read::<CoveragePage>(world.page_key(FILL));
    let page = page.expect("premise: the coverage page reads").into_value();
    assert!(
        !page.saturated && page.entries.is_empty(),
        "premise: the coverage page of the fill's key excludes no version: {page:?}"
    );
    let (mut hits, mut missed) = (Vec::new(), Vec::new());
    for event in &world.events {
        let Event::Read { n, answer, .. } = event else {
            continue;
        };
        match answer {
            Answer::Hit(_, bytes) => hits.push((*n, bytes.clone())),
            Answer::Missing => missed.push(*n),
            _ => {}
        }
    }
    hits.sort_unstable();
    let mut groups = world.key_groups().into_iter();
    let group = groups.find(|group| group.contains(&FILL));
    let history = world.history(group.as_deref());
    let captured = |row: &&Row| row.kind == ActionKind::Captured && row.key() == Some(KeyId(FILL));
    Seen {
        outcome,
        report,
        hits,
        missed,
        joined: history.rows().iter().find(captured).map(|row| row.op),
        judged: world.judged(),
    }
}

/// Runs `arm`'s history, with the fill `joined` to the retained set ([`lose_c`]).
fn run(arm: Arm, joined: bool) -> Seen {
    let mut world = World::new(4, false);
    let left = lose_c(&mut world, arm, joined);
    recovered(world, &left)
}

/// What each arm asks of D's recovery, with objects 1 to `kept` retained, the fill among them for `Kept` and not for
/// `Tail`: the oracle passes the whole history with each retained entry served and none excused; the load installs
/// those entries and counts no damage, no unread unit or block, no omission, no expiry and no other loss but its tails,
/// which the judge leaves unread; and the GETs return the exact bytes of those objects and a miss for every other.
///
/// # Errors
///
/// The oracle's verdict where it is no pass, ahead of every other judgment.
fn judge_recovery(seen: &Seen, kept: u8) -> Result<(), Verdict> {
    let accounts = seen.judged.as_ref().map_err(|verdict| *verdict)?;
    let account = accounts.last().expect("D's activation names A's cut");
    assert_eq!(
        (account.members, account.served, account.excused.as_slice()),
        (u32::from(kept), u32::from(kept), [].as_slice()),
        "D serves every retained entry and none is excused"
    );
    let warm = seen.report.warm;
    let mut clean = RecoveryReport::default().warm;
    clean.installed = u64::from(kept);
    // A tail is no loss that names an object, and reads issued twice and the root's decision are no losses.
    clean.suffix_tails = warm.suffix_tails;
    (clean.second_reads, clean.cold_root) = (warm.second_reads, warm.cold_root);
    assert_eq!(
        (seen.outcome, warm),
        (MetadataOutcome::Open, clean),
        "D's load installs the retained entries and counts no loss but its tails"
    );
    let exact: Vec<(u8, Vec<u8>)> = (1..=kept).map(|n| (n, content(n, first(n)))).collect();
    assert_eq!(
        (&seen.hits, &seen.missed),
        (&exact, &(kept + 1..=FILL).collect()),
        "each retained object hits with its exact bytes and every other object misses"
    );
    Ok(())
}

/// A fill acknowledged under the outage whose block landed ahead of the loss, at the certified end that the outage
/// kept at the suffix's start: the next recovery serves it with its exact bytes.
#[test]
fn a_fill_whose_block_landed_uncertified_ahead_of_the_loss_is_served_its_exact_bytes() {
    let seen = run(Arm::Kept, true);
    judge_recovery(&seen, FILL).expect("the oracle passes with the fill retained");
}

/// A fill acknowledged under the outage whose record was in the open block at the loss: the next recovery installs the
/// checkpoint's entries, counts the suffix's unflushed tail and no other loss, and misses the fill.
#[test]
fn a_fill_left_in_the_open_block_at_the_loss_misses_behind_a_load_that_counts_a_tail() {
    let seen = run(Arm::Tail, false);
    judge_recovery(&seen, FILL - 1).expect("the oracle passes with the fill off the retained set");
    assert_eq!(
        seen.report.warm.suffix_tails, 1,
        "D's load counts the unflushed tail of C's suffix"
    );
}

/// The control: the judge of `Kept` over a run placed as `Tail`, with the fill joined to the retained set though its
/// block never left C. The oracle fails that entry as a retained entry that D's load did not restore, and D serves
/// every other object. The same placement with the fill off the retained set passes in the case above, so the join alone
/// makes the failure.
#[test]
fn control_a_fill_joined_to_the_retained_set_with_its_block_off_the_medium_fails_retention() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    let seen = run(Arm::Tail, true);
    let Err(Verdict::Violation(broken)) = judge_recovery(&seen, FILL) else {
        panic!("the joined fill fails the oracle: {:?}", seen.judged);
    };
    assert_eq!(
        (broken.obligation, broken.rule.text(), Some(broken.op)),
        (Obligation::Restart, lost, seen.joined),
        "the oracle fails the joined fill"
    );
    // Operations count from the start of each key group's history, so the fill's op alone does not name the fill.
    assert_eq!(
        (seen.hits.len(), seen.missed.as_slice()),
        (4, [FILL].as_slice()),
        "D serves every object but the fill"
    );
}
