//! A takeover history that loses the owner's host behind a fill acknowledged while the owner's store client was in an
//! outage, in three arms told apart by where the block of the fill's INSERT stood at the loss.
//!
//! The property is the one the obligation record
//! `a-fill-acknowledged-under-a-store-fault-is-served-where-its-block-landed-and-is-the-tail-where-it-did-not` states,
//! by the rows "An acknowledged mutation" and "The unflushed tail of a suffix" of `docs/durability-guarantees.md`: a
//! whole record that landed ahead of its suffix's first hole, whether or not the store had certified its block, replays
//! at the recovery behind the loss, and a record that did not land may be lost with the tail.
//!
//! The history. Tenure A leaves objects 1 to 4 in its checkpoint and is lost. C takes the shard over, loads warm and
//! opens its suffix over the record that names that checkpoint. An outage then stops every request of C's own store
//! client ([`OwnStore`]); it ends ahead of C's last store step in one arm and stands to C's end in the others. The
//! world's store stays whole for every other reader. C reads the shard record and is refused, and runs one store step
//! on the read it holds, which has nothing to certify and sends nothing. With the log idle, C fills [`FILL`], and the
//! fill's publication acknowledges it. The publication is the owner's own and stands in for a client's reply. C's host
//! is lost where its `serve` call returns, with no close and no quiesce. The reconciler designates a fresh host D,
//! which takes over, loads warm and then reads every object.
//!
//! The arms ([`Arm`]) differ in what C does between the fill and its loss. In `Kept` a capture pass seals the block, C's
//! rounds land it, and a second store step tries to certify it: the outage stops the step's one write, so the certified
//! end stays at the suffix's start. `Certified` runs what `Kept` runs, and then the outage ends: C's client reads the
//! shard record, and a third store step, on the read C still holds, certifies the block. In `Tail` C runs no capture
//! pass, no round and no store step behind the fill, so the record stays in the open block. At the loss C's client
//! reads the shard record once more, which the outage refuses in `Kept` and `Tail` and not in `Certified`. No tenure of
//! the history runs a Publish, so no checkpoint captures the fill.
//!
//! The position ([`Position`]) is read with no GET, ahead of D's takeover, and each arm requires its own as a premise:
//! the log's head and queue around the fill give the record's last block, and at the loss the durable prefix is C's
//! account of that block and the block's unit is the medium's. A run in which the two disagree, or whose medium still
//! holds a command, is no arm's and fails its premise.
//!
//! The arms share one judge ([`judge_recovery`]), which takes the retained set: `Kept` and `Certified` retain the fill
//! and `Tail` does not. The control judges a run placed as `Tail` by the judge of the other two, with the fill joined
//! to the oracle's retained set though its block never landed. D's load restores no entry for it, and the oracle fails
//! the history by its rule "a retained entry outside every damage set was lost on host loss".
//!
//! What the history does not show. C runs no serving duties and its owner holds no store client: the test drives the
//! suffix's open, the capture pass and the store steps, so the outage reaches no code of the owner, and the history
//! shows nothing of how the duties or a serving window behave in one. It runs no position in which the block's write is
//! outstanding, whose neighbors are the arms `Landed` and `Lost` of `held_write`. The tail count tells no lost INSERT
//! from none and names no object: C's suffix is the last of the ancestry and no tenure wrote the last block of its
//! reservation, so the suffix has a hole in each arm, and a load counts a suffix's first hole alone. `Tail` alone
//! asserts the count.

use super::held_write::durable;
use super::readmitted::{Sweep, Tenured, firsts, loaded, read_sweep};
use super::*;
use crate::failover::records::{CoveragePage, Suffix};
use crate::oracle::{ActionKind, OpId, Row};
use crate::storage::checkpoint::tests::suffix_step;
use crate::storage::checkpoint::{PossiblyNamed, SuffixBounds, SuffixDue, WriteRefused};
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
/// The end of the outage on the clock of C's faults. The clock stands at 0, and `Certified` alone moves it here, behind
/// the refused certification.
const HEAL: u64 = 1;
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
    /// On the medium, at or above the certified end: sealed and landed, and never certified, since the outage stopped
    /// the one certification that C tried.
    Kept,
    /// On the medium, below the certified end: landed as in `Kept`, and certified behind the outage's end.
    Certified,
    /// Off the medium: the record stays in the open block.
    Tail,
}

/// C's own client of the world's store and its outage, with the read of the shard record that C holds: the one it made
/// ahead of the outage, or the one that the certification behind the outage's end returned.
struct OwnStore {
    client: StoreClient<Faulted<Shared>, MemLog>,
    faults: Rc<RefCell<ActorFaults>>,
    possible: PossiblyNamed,
    key: Key,
    held: Read<ShardRecord>,
}

impl OwnStore {
    /// Opens the client of `serving`'s tenure, reads the shard record, which names the tenure's open suffix, and starts
    /// the outage, which ends at [`HEAL`].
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
        let session = serving.owner.tenure().get();
        let named = held.value().checkpoint;
        let possible = PossiblyNamed::new((world.shard, session), layout(), named);
        faults.borrow_mut().outage(Some(C_ACTOR), 0, HEAL);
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

    /// Whether the outage refuses the client's read of the shard record now.
    fn refused(&mut self) -> bool {
        let read = self.client.read::<ShardRecord>(self.key).map(drop);
        read == Err(StoreError::Unavailable)
    }

    /// One store step of the tenure on the read C holds. Its premise: the step sampled the open log under C's own
    /// record and returned the log's signals, none of which is due.
    fn step(&mut self, serving: &Serving<'_>) -> Result<Read<ShardRecord>, WriteRefused> {
        let tenure = (self.held.clone(), serving.owner.tenure().target());
        let (stepped, due) = suffix_step(
            &mut self.client,
            &mut self.possible,
            tenure,
            serving.storage,
            bounds(),
        );
        assert_eq!(
            due,
            Some(SuffixDue::default()),
            "premise: the store step samples C's open log, and no handoff and no publication is due"
        );
        stepped
    }

    /// The outage as C's client meets it with C's log idle: a read of the shard record is refused, and the store step
    /// beside it returns the read C held unchanged and sends nothing, since the log has nothing to certify and no end to
    /// extend.
    fn refuses_a_read_beside_an_idle_step(&mut self, serving: &Serving<'_>) {
        assert!(self.refused(), "premise: the outage refuses C's read");
        let sent = Sent {
            reads: 2,
            writes: 0,
            stopped: 1,
        };
        assert_eq!(
            (self.step(serving), self.sent()),
            (Ok(self.held.clone()), vec![(self.key, sent)]),
            "premise: the idle step returns its read, and C's client sent its two reads alone"
        );
    }

    /// The store step behind the block's landing sends one write, which the outage stops ahead of the store. Its
    /// premise: under [`bounds`] the log owes no extension, so the certification of the block is the one write the step
    /// owes. The value of the stopped write is not read.
    fn refuses_the_certification(&mut self, serving: &Serving<'_>) {
        let SuffixBounds { step, margin, .. } = bounds();
        let extension = (serving.storage).with_suffix(|log| log.extension(step, margin));
        assert_eq!(
            extension,
            Ok(None),
            "premise: the log owes no extension of its reserved end behind the landed block"
        );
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

    /// The outage ends, a read of the shard record is refused no more, and the store step on the read C still holds
    /// certifies the landed block. The step writes over the version of that read, so its commit in one write shows that
    /// the stopped certification changed no record. C holds the step's read from here on.
    fn certifies_behind_the_heal(&mut self, serving: &Serving<'_>) {
        self.faults.borrow_mut().set_now(HEAL);
        assert!(!self.refused(), "premise: the outage ends at the heal");
        let stepped = self.step(serving);
        self.held = stepped.expect("premise: the store step behind the heal commits");
        let sent = Sent {
            reads: 3,
            writes: 2,
            stopped: 2,
        };
        assert_eq!(
            self.sent(),
            vec![(self.key, sent)],
            "premise: C's client sent one read and one write behind the heal, and neither was stopped"
        );
    }
}

/// Where the fill's INSERT stood when C's host was lost, read with no GET.
#[derive(Debug, PartialEq, Eq)]
struct Position {
    /// What renews C's serving window, and whether the outage of C's store client still refused a read.
    basis: Option<Basis>,
    outage: bool,
    /// The last block of the INSERT's record.
    last: u64,
    /// C's durable prefix, and the certified and the reserved end of C's suffix in the store's record.
    durable: u64,
    certified: u64,
    reserved: u64,
    /// The commands and the undelivered completions that C's medium held.
    outstanding: usize,
    /// Whether the block's unit held the bytes it held before C attached, and whether it held the INSERT whole and
    /// alone, with a present expiry pair whose deadline is later than D's reading.
    untouched: bool,
    inserted: bool,
}

/// What D's recovery and its GETs showed behind one arm's loss.
struct Seen {
    /// D's load, reported ahead of every GET, and D's GET of every object where the load opened.
    d: Tenured,
    /// The operation that captured the fill, in the history of the fill's key group, where the run joined the fill.
    joined: Option<OpId>,
    /// The world's judgment of the whole history.
    judged: Result<Vec<Preserved>, Verdict>,
    /// The oracle's judgment of the key groups that do not hold the fill.
    others: Result<(), Verdict>,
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
    let ((behind, (blocks, _), last), asked_behind) = read(world, serving);
    assert_eq!(
        (behind, blocks, asked_behind),
        (ends, 1, asked),
        "premise: the fill's record lies in the open block, and its publication waited for no log block and no store"
    );
    last
}

/// C's tenure, from its takeover to its loss. `joined` joins the fill to the oracle's retained set while C holds it
/// resident, whether or not its block landed. Returns C's suffix as the store's record names it.
///
/// # Panics
///
/// Under `premise:` where the tenure did not place the fill as `arm` states.
fn lose_c(world: &mut World, arm: Arm, joined: bool) -> Suffix {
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
        let landed = arm != Arm::Tail;
        if landed {
            serving.capture_pass();
            serving.run_until_quiet();
            own.refuses_the_certification(serving);
        }
        if arm == Arm::Certified {
            own.certifies_behind_the_heal(serving);
        }
        if joined {
            let resident = world.join_fill(serving, FILL);
            assert!(resident, "premise: the fill is resident at the loss");
        }
        let suffix = serving.storage.with_suffix(|log| log.recorded());
        let suffix = suffix.expect("premise: the capture mutex is free");
        let record = restart_tests::shard_now(&world.records);
        assert_eq!(
            (record, record.ancestry.as_slice().last()),
            (*own.held.value(), Some(&suffix)),
            "premise: the store's record stands as C holds it, and its last suffix is C's log's"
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
            outage: own.refused(),
            last,
            durable: durable(serving),
            certified: suffix.certified,
            reserved: suffix.end,
            outstanding: serving.control.outstanding(),
            untouched: world.as_written(u64::from(unit)),
            inserted,
        };
        // A's cut is 0 and no tenure ahead of C recorded a suffix, so C's first block is LSN 0.
        let expected = Position {
            basis: Some(Basis::Report),
            outage: arm != Arm::Certified,
            last: 0,
            durable: u64::from(landed),
            certified: u64::from(arm == Arm::Certified),
            reserved: 7,
            outstanding: 0,
            untouched: !landed,
            inserted: landed,
        };
        assert_eq!(
            position, expected,
            "premise: {arm:?}: the fill's position at C's loss"
        );
        suffix
    };
    serve_taken(world, c_host(), owner)
}

/// D's takeover behind C's loss, its load and its GET of every object.
///
/// # Panics
///
/// Where the record that D's takeover returned, from which its load reads, names other than A's checkpoint at cut 0,
/// at or below the fill's block, with C's `suffix` the last behind it, and where the coverage page of the fill's key,
/// as the store holds it behind D's tenure, is saturated or holds an entry.
fn recovered(mut world: World, suffix: Suffix) -> Seen {
    world.designate_fresh();
    let recovery = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        let mut d = loaded(serving, outcome);
        let (cut, ancestry) = &serving.journal;
        assert_eq!(
            (serving.restores, *cut, ancestry.as_slice().last()),
            (Some(world.a.named), 0, Some(&suffix)),
            "D loads from A's checkpoint at its cut, with C's suffix the last behind it"
        );
        if outcome == MetadataOutcome::Open {
            read_sweep(world, serving, &mut d);
        }
        d
    };
    let d = serve_taken(&mut world, d_host(), recovery);
    let page = store_client(&world.records).read::<CoveragePage>(world.page_key(FILL));
    let page = page.expect("premise: the coverage page reads").into_value();
    assert!(
        !page.saturated && page.entries.is_empty(),
        "the coverage page of the fill's key is unsaturated and empty behind D's tenure: {page:?}"
    );
    let groups = world.key_groups().into_iter();
    let (of_fill, others): (Vec<_>, Vec<_>) = groups.partition(|group| group.contains(&FILL));
    let history = world.history(Some(&of_fill.concat()));
    let captured = |row: &&Row| row.kind == ActionKind::Captured && row.key() == Some(KeyId(FILL));
    Seen {
        d,
        joined: history.rows().iter().find(captured).map(|row| row.op),
        judged: world.judged(),
        others: (others.iter()).try_for_each(|group| world.judged_group(group).map(drop)),
    }
}

/// Runs `arm`'s history, with the fill `joined` to the retained set ([`lose_c`]).
fn run(arm: Arm, joined: bool) -> Seen {
    let mut world = World::new(4, false);
    let suffix = lose_c(&mut world, arm, joined);
    recovered(world, suffix)
}

/// What each arm asks of D's recovery, with objects 1 to `kept` retained, the fill among them for `Kept` and
/// `Certified` and not for `Tail`: [`World::judged`] passes the history with each retained entry served and none
/// excused; the load installs those entries and counts no damage, no unread unit or block, no omission, no expiry and
/// no other loss but its tails, which the judge leaves unread; and the GETs return the exact bytes of those objects and
/// a miss for every other.
///
/// # Errors
///
/// The verdict of [`World::judged`] where it is no pass, ahead of every other judgment: the history oracle's, the
/// ownership monitor's or the report match's.
fn judge_recovery(seen: &Seen, kept: u8) -> Result<(), Verdict> {
    let accounts = seen.judged.as_ref().map_err(|verdict| *verdict)?;
    let account = accounts.last().expect("D's activation names A's cut");
    assert_eq!(
        (account.members, account.served, account.excused.as_slice()),
        (u32::from(kept), u32::from(kept), [].as_slice()),
        "the retained set holds {kept} entries, and D serves each and excuses none"
    );
    let warm = seen.d.report.warm;
    let mut clean = RecoveryReport::default().warm;
    clean.installed = u64::from(kept);
    // A tail is no loss that names an object, and reads issued twice and the root's decision are no losses.
    clean.suffix_tails = warm.suffix_tails;
    clean.suffix_ends = warm.suffix_ends;
    (clean.second_reads, clean.cold_root) = (warm.second_reads, warm.cold_root);
    clean.slot_version = Some(0);
    assert_eq!(
        (seen.d.outcome, warm),
        (MetadataOutcome::Open, clean),
        "D's load installs the retained entries and counts no loss but its tails"
    );
    assert_eq!(
        seen.d.sweeps,
        swept(kept),
        "each retained object hits with its exact bytes and every other object misses"
    );
    Ok(())
}

/// D's one pass of GETs, in which objects 1 to `kept` hit with their exact bytes, every other object misses and no GET
/// ends any other way.
fn swept(kept: u8) -> [Sweep; 1] {
    let mut sweep = Sweep::default();
    sweep.hits = firsts(&(1..=kept).collect::<Vec<u8>>());
    sweep.missed = (kept + 1..=FILL).collect();
    [sweep]
}

/// A fill acknowledged under the outage whose block landed ahead of the loss, at the certified end that the outage
/// kept at the suffix's start: the next recovery serves it with its exact bytes.
#[test]
fn a_fill_whose_block_landed_uncertified_ahead_of_the_loss_is_served_its_exact_bytes() {
    let seen = run(Arm::Kept, true);
    judge_recovery(&seen, FILL).expect("the judgment passes with the fill retained");
}

/// A fill acknowledged under the outage whose block landed and was certified behind the outage's end, ahead of the
/// loss: the next recovery serves it with its exact bytes. A replay that reads a suffix from its certified end, and not
/// from its start, passes the case above and loses this fill.
#[test]
fn a_fill_whose_block_was_certified_behind_the_heal_is_served_its_exact_bytes() {
    let seen = run(Arm::Certified, true);
    judge_recovery(&seen, FILL).expect("the judgment passes with the fill retained");
}

/// A fill acknowledged under the outage whose record was in the open block at the loss: the next recovery installs the
/// checkpoint's entries, counts the suffix's unflushed tail and no other loss, and misses the fill.
#[test]
fn a_fill_left_in_the_open_block_at_the_loss_misses_behind_a_load_that_counts_a_tail() {
    let seen = run(Arm::Tail, false);
    judge_recovery(&seen, FILL - 1)
        .expect("the judgment passes with the fill off the retained set");
    assert_eq!(
        seen.d.report.warm.suffix_tails, 1,
        "D's load counts the unflushed tail of C's suffix"
    );
}

/// The control: the judge of `Kept` and `Certified` over a run placed as `Tail`, with the fill joined to the retained
/// set though its block never left C. The oracle fails that entry as a retained entry that D's load did not restore,
/// and D serves every other object. The same placement with the fill off the retained set passes in the case above, so
/// the join alone makes the failure.
#[test]
fn control_a_fill_joined_to_the_retained_set_with_its_block_off_the_medium_fails_retention() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    let seen = run(Arm::Tail, true);
    let Err(Verdict::Violation(broken)) = judge_recovery(&seen, FILL) else {
        panic!("the joined fill fails the oracle: {:?}", seen.judged);
    };
    // An op counts from the start of its key group's history, so it names the fill only where every other group passes.
    assert_eq!(
        seen.others,
        Ok(()),
        "every key group without the fill passes"
    );
    assert_eq!(
        (broken.obligation, broken.rule.text(), Some(broken.op)),
        (Obligation::Restart, lost, seen.joined),
        "the oracle fails the joined fill"
    );
    assert_eq!(
        seen.d.sweeps,
        swept(FILL - 1),
        "D serves every object but the fill"
    );
}
