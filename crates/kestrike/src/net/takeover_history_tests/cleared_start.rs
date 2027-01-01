//! After D clears the shard record's checkpoint, cut and chain, D restarts cold on a volume whose delta units
//! still hold C's blocks.

use super::closed_end::{rewrites_suffix, seals, tenure};
use super::readmitted::{
    DEPOSED, StageDuties, Tenured, firsts, hold_to, loaded, published, read_sweep, rule_of, told,
};
use super::*;
use crate::failover::records::Suffix as Recorded;
use crate::failover::retire::Stale;
use crate::failover::serving::State;
use crate::storage::AuthorityRefusal;
use crate::storage::checkpoint::suffix_start;
use crate::storage::store::{Key, StoreError};
use crate::storage::warm_sim::block_unit;

const CUT_OBJECTS: u8 = 4;
const EARLIER: [u8; 3] = [5, 9, 10];
const REMOVED_LATE: u8 = 1;
const FIRST: u8 = 6;
const KEPT: u8 = 7;
const SECOND_FILL: u8 = 8;
const WRITTEN: u64 = 2;
const TURNS: u64 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clear {
    Given,
    Other,
    Withheld,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    Stopped,
    Fenced,
    Unfenced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Published,
    Reserved,
    Wrote,
}

#[derive(Debug, Clone, Copy)]
struct Arm {
    before: u64,
    clear: Clear,
    reach: Reach,
    late: Late,
}

#[derive(Debug)]
struct Ran {
    refused: Option<Result<ShardRecord, StoreError>>,
    records: [ShardRecord; 2],
    reopened: Option<Recorded>,
    late: Option<Attempt>,
    stale: Vec<u64>,
    again: Option<Tenured>,
    last: ShardRecord,
    ownership: Result<(), String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Attempt {
    lsn: u64,
    changed: Vec<u32>,
    state: State,
    refusal: Option<AuthorityRefusal>,
}

fn record_now(world: &World) -> ShardRecord {
    restart_tests::shard_now(&world.records)
}

fn chain(record: &ShardRecord) -> Vec<(u64, u64, u64)> {
    let suffixes = record.ancestry.as_slice().iter();
    suffixes
        .map(|suffix| (suffix.start, suffix.certified, suffix.end))
        .collect()
}

fn predecessor(world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome, before: u64) {
    assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
    assert!(c.open_suffix(&world.records), "premise: C's suffix opens");
    for (lsn, n) in (0..before).zip(EARLIER) {
        assert!(c.fill(world, n), "premise: C publishes fill {n}");
        seals(c, lsn + 1);
        if lsn == 0 {
            rewrites_suffix(world, c, None);
        }
    }
    assert_eq!(
        chain(&record_now(world)),
        [(0, 1, SUFFIX_STEP)],
        "premise: C's suffix starts at LSN 0 with its first block certified"
    );
    c.idle_device();
}

fn refusing(
    world: &mut World,
    d: &mut Serving<'_>,
    outcome: MetadataOutcome,
    clear: Clear,
) -> Option<Result<ShardRecord, StoreError>> {
    let refused = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    assert_eq!(outcome, refused, "premise: D's warm load refuses the block");
    let warm = d.owner.recovery_report().warm;
    assert_eq!(
        (warm.cause, warm.suffix_damage),
        (Some(crate::storage::LoadCause::Saved), 1),
        "premise: the refusal is of the saved state"
    );
    let named = d
        .restores
        .expect("premise: D's warm source names a checkpoint");
    let given = match clear {
        Clear::Given => named,
        Clear::Other => NamedCheckpoint {
            slot: named.slot + 1,
            ..named
        },
        Clear::Withheld => return None,
    };
    let mut client = store_client(&world.records);
    let read = client.read::<ShardRecord>(Key::Shard(world.shard));
    let read = read.expect("premise: the record reads");
    let account = crate::failover::report::FellBack {
        refusal: LoadRefusal::StaleWrite,
        cause: crate::storage::LoadCause::Saved,
    };
    let written = client.drop_checkpoint(&read, d.owner.tenure(), given, account);
    if written.is_ok() {
        world.record_drop(d.tenure, named, LoadCause::Saved);
    }
    Some(written.map(|read| *read.value()))
}

fn idles<'w>(serving: &mut Serving<'w>, duties: &mut StageDuties<'w>) {
    for _ in 0..64 {
        if let Ok(counter) = serving.storage.start_capture(1024, true, 1024) {
            let visited =
                |storage: &Storage<TestPlatform>| storage.capture_visit(counter, 64, |_| {});
            while visited(serving.storage).expect("premise: a capture batch") > 0 {}
            let finished = crate::storage::finish_test_capture(serving.storage, counter);
            finished.expect("premise: the pass finishes");
            return;
        }
        let now = serving.step();
        let exit = duties.turn(&mut serving.owner, now);
        assert_eq!(exit, None, "premise: the duties keep the tenure serving");
    }
    panic!("premise: the duties' capture pass ends");
}

fn cold(
    world: &mut World,
    d: &mut Serving<'_>,
    outcome: MetadataOutcome,
    reach: Reach,
) -> Option<Recorded> {
    assert_eq!(outcome, MetadataOutcome::Open, "premise: D attaches cold");
    assert!(d.fill(world, FIRST), "premise: D publishes its first fill");
    let mut duties = published(world, d, d_host());
    let named = record_now(world);
    assert_eq!(
        (named.cut, chain(&named)),
        (0, Vec::new()),
        "premise: D's checkpoint cuts at LSN 0 over an empty chain"
    );
    if reach == Reach::Published {
        return None;
    }
    for _ in 0..TURNS {
        if d.storage.with_suffix(|log| log.is_open()) == Ok(true) {
            break;
        }
        let now = d.step();
        let exit = duties.turn(&mut d.owner, now);
        assert_eq!(exit, None, "premise: the duties keep the tenure serving");
    }
    idles(d, &mut duties);
    drop(duties);
    let reopened = record_now(world);
    let [own] = *reopened.ancestry.as_slice() else {
        panic!("premise: the record holds D's suffix alone");
    };
    assert_eq!(
        (reopened.cut, chain(&reopened)),
        (0, vec![(0, 0, SUFFIX_STEP)]),
        "premise: D's duties record its suffix from LSN 0"
    );
    let journal = d.storage.with_suffix(|log| log.is_open());
    assert_eq!(journal, Ok(true), "premise: D's journal is open");
    if reach == Reach::Reserved {
        return Some(own);
    }
    assert!(d.fill(world, KEPT), "premise: D publishes block 0's fill");
    seals(d, 1);
    assert!(
        d.fill(world, SECOND_FILL),
        "premise: D publishes block 1's fill"
    );
    let held = hold_to(d, FIRST, 0);
    assert_eq!(held, Ok(true), "premise: D holds the INVALIDATE");
    let mut client = store_client(&world.records);
    let acknowledged = publish(world, d, FIRST, &mut client);
    assert!(acknowledged, "premise: D acknowledges the INVALIDATE");
    seals(d, WRITTEN);
    Some(own)
}

fn late_write(world: &World, c: &mut Serving<'_>, late: Late) -> Option<Attempt> {
    if late == Late::Stopped {
        return None;
    }
    c.fence(late == Late::Fenced);
    let head = c.storage.with_suffix(|log| log.durable());
    let lsn = head.expect("premise: C's log stands open");
    let before = world.a.media.borrow().clone();
    let held = hold_to(c, REMOVED_LATE, 0);
    assert_eq!(held, Ok(true), "premise: C removes an object it holds");
    c.capture_pass();
    c.run_until_quiet();
    let authority = c.owner.authority_report();
    let changed: Vec<u32> = (0..before.len() / IO_UNIT)
        .map(|unit| unit as u32)
        .filter(|unit| world.unit(*unit)[..] != before[*unit as usize * IO_UNIT..][..IO_UNIT])
        .collect();
    Some(Attempt {
        lsn,
        changed,
        state: authority.state,
        refusal: authority.refusal,
    })
}

fn started_again(world: &mut World, d: &mut Serving<'_>, outcome: MetadataOutcome) -> Tenured {
    let mut tenured = loaded(d, outcome);
    if outcome == MetadataOutcome::Open {
        read_sweep(world, d, &mut tenured);
        assert!(
            d.open_suffix(&world.records),
            "premise: the start's suffix opens"
        );
    }
    tenured
}

fn run(arm: Arm) -> Ran {
    let _owing = Owing::set();
    let mut world = World::new(CUT_OBJECTS, false);
    let taken = tenure(&world, c_host());
    let within = serve(&mut world, taken, Source::Named, |world, c, outcome| {
        predecessor(world, c, outcome, arm.before);
        let left: Vec<Vec<u8>> = (0..arm.before)
            .map(|lsn| world.unit(block_unit(lsn)))
            .collect();
        world.corrupt(block_unit(0));
        world.designate_fresh();
        let taken = tenure(world, d_host());
        assert!(c.deposed(), "premise: D's preempt removed C's registration");
        let fenced = record_now(world);
        let refused = serve(world, taken, Source::Named, |world, d, outcome| {
            refusing(world, d, outcome, arm.clear)
        });
        let settled = record_now(world);
        let restarted = tenure(world, d_host());
        let reopened = match settled.checkpoint {
            None => serve(world, restarted, Source::Cold, |world, d, outcome| {
                cold(world, d, outcome, arm.reach)
            }),
            Some(_) => serve(world, restarted, Source::Named, |_, _, outcome| {
                let refused = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
                assert_eq!(outcome, refused, "premise: D's restart refuses the block");
                None
            }),
        };
        let late = late_write(world, c, arm.late);
        let stale = (1..arm.before)
            .filter(|lsn| world.unit(block_unit(*lsn)) == left[*lsn as usize])
            .collect();
        (refused, [fenced, settled], reopened, late, stale)
    });
    let (refused, records, reopened, late, stale) = within;
    let again = records[1].checkpoint.is_none().then(|| {
        let restarted = tenure(&world, d_host());
        serve(&mut world, restarted, Source::Named, started_again)
    });
    Ran {
        refused,
        records,
        reopened,
        late,
        stale,
        again,
        last: record_now(&world),
        ownership: rule_of(world.ownership()),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Start {
    opened: bool,
    damage: u32,
    tails: u32,
    omitted: u64,
    ends: Vec<u64>,
    hits: Vec<u8>,
    missed: Vec<u8>,
}

fn start(ran: &Ran) -> Start {
    let tenured = ran.again.as_ref().expect("premise: D restarts again");
    let warm = tenured.report.warm;
    let [sweep] = tenured.sweeps.as_slice() else {
        panic!("premise: the start answers one sweep: {}", told(tenured));
    };
    assert_eq!(sweep.hits, firsts(&hits_of(sweep)), "{}", told(tenured));
    assert!(sweep.inexact.is_empty(), "{}", told(tenured));
    Start {
        opened: tenured.outcome == MetadataOutcome::Open,
        damage: warm.suffix_damage,
        tails: warm.suffix_tails,
        omitted: warm.omitted,
        ends: tenured.ends.iter().map(|(_, end)| *end).collect(),
        hits: hits_of(sweep),
        missed: sweep.missed.clone(),
    }
}

fn hits_of(sweep: &super::readmitted::Sweep) -> Vec<u8> {
    sweep.hits.iter().map(|(n, _)| *n).collect()
}

fn cleared(ran: &Ran) {
    let [fenced, settled] = ran.records;
    let cleared = ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: crate::host::fallback::tests::accounting("LoadRefusal::StaleWrite cause=Saved"),
        ..fenced
    };
    assert_eq!(
        (ran.refused, settled),
        (Some(Ok(cleared)), cleared),
        "premise: the clear keeps every other field"
    );
    let reopened = ran.reopened.map(|own| (own.start, own.end));
    assert_eq!(
        reopened,
        Some((0, SUFFIX_STEP)),
        "premise: D's cold suffix starts at LSN 0"
    );
}

const WROTE: Arm = Arm {
    before: 1,
    clear: Clear::Given,
    reach: Reach::Wrote,
    late: Late::Fenced,
};

#[test]
fn a_deposed_owner_s_write_behind_a_clear_and_a_reopening_at_lsn_0_moves_no_byte() {
    let ran = run(WROTE);
    cleared(&ran);
    let refused = Attempt {
        lsn: 1,
        changed: Vec::new(),
        state: State::Withdrawn,
        refusal: Some(AuthorityRefusal::Conflict),
    };
    assert!(refused.lsn < WRITTEN, "the LSN holds a block D wrote");
    assert_eq!(ran.late, Some(refused), "C's write ends in a conflict");
    let whole = Start {
        opened: true,
        damage: 0,
        tails: 1,
        omitted: 0,
        ends: vec![WRITTEN],
        hits: vec![KEPT, SECOND_FILL],
        missed: vec![1, 2, 3, 4, EARLIER[0], FIRST],
    };
    assert_eq!(start(&ran), whole, "D's restart reads both of its blocks");
    assert_eq!(ran.ownership, Ok(()));
}

#[test]
fn control_with_the_fence_s_script_cleared_the_deposed_owner_s_block_lands_and_reads_as_a_hole() {
    let ran = run(Arm {
        late: Late::Unfenced,
        ..WROTE
    });
    cleared(&ran);
    let landed = Attempt {
        lsn: 1,
        changed: vec![block_unit(1)],
        state: State::Serving,
        refusal: None,
    };
    assert_eq!(ran.late, Some(landed), "C's block lands on D's block 1");
    let cut_short = Start {
        opened: true,
        damage: 0,
        tails: 1,
        omitted: 1,
        ends: vec![1],
        hits: vec![KEPT],
        missed: vec![1, 2, 3, 4, EARLIER[0], FIRST, SECOND_FILL],
    };
    assert_eq!(
        start(&ran),
        cut_short,
        "D's suffix ends at C's block, which holds the session of C at D's LSN 1; block 1's fill is lost, and \
         the coverage page alone keeps the invalidated fill out"
    );
    assert_eq!(ran.ownership, Err(DEPOSED.to_string()));
}

const LEFT: Arm = Arm {
    before: 3,
    late: Late::Stopped,
    ..WROTE
};

#[test]
fn a_deposed_owner_s_block_at_an_lsn_the_reopened_suffix_reserved_reads_as_a_hole() {
    let ran = run(LEFT);
    cleared(&ran);
    assert_eq!(ran.stale, [WRITTEN], "C's block 2 stands at D's LSN 2");
    let tail = Start {
        opened: true,
        damage: 0,
        tails: 1,
        omitted: 0,
        ends: vec![WRITTEN],
        hits: vec![KEPT, SECOND_FILL],
        missed: vec![1, 2, 3, 4, EARLIER[0], FIRST, EARLIER[1], EARLIER[2]],
    };
    assert_eq!(
        start(&ran),
        tail,
        "D's suffix ends at C's block, and the start serves no fill of C's blocks"
    );
    assert_eq!(ran.ownership, Ok(()));
}

#[test]
fn control_with_no_clear_given_or_another_checkpoint_named_the_record_keeps_its_reserved_end() {
    let target = Err(StoreError::Stale(Stale::Target));
    for (clear, refused) in [(Clear::Withheld, None), (Clear::Other, Some(target))] {
        let ran = run(Arm { clear, ..LEFT });
        let [fenced, settled] = ran.records;
        assert_eq!(ran.refused, refused, "{clear:?}: the writer's answer");
        assert_eq!(settled, fenced, "{clear:?}: D's tenure leaves the record");
        let bumped = ShardRecord {
            attempts: fenced.attempts + 1,
            ..fenced
        };
        assert_eq!(ran.last, bumped, "{clear:?}: D's restart raises E alone");
        assert_eq!(
            (suffix_start(&ran.last), ran.reopened, ran.again.is_some()),
            (SUFFIX_STEP, None, false),
            "{clear:?}: the next suffix starts at C's reserved end, and each start refuses the block"
        );
    }
}

#[test]
fn control_an_ordinary_standby_reads_the_blocks_as_history_and_opens_at_the_reserved_end() {
    let mut world = World::new(CUT_OBJECTS, false);
    let taken = tenure(&world, c_host());
    serve(&mut world, taken, Source::Named, |world, c, outcome| {
        predecessor(world, c, outcome, LEFT.before);
    });
    world.designate_fresh();
    let taken = tenure(&world, d_host());
    let tenured = serve(&mut world, taken, Source::Named, started_again);
    let ran = Ran {
        refused: None,
        records: [record_now(&world); 2],
        reopened: None,
        late: None,
        stale: Vec::new(),
        again: Some(tenured),
        last: record_now(&world),
        ownership: rule_of(world.ownership()),
    };
    let history = Start {
        opened: true,
        damage: 0,
        tails: 1,
        omitted: 0,
        ends: vec![LEFT.before],
        hits: vec![1, 2, 3, 4, EARLIER[0], EARLIER[1], EARLIER[2]],
        missed: Vec::new(),
    };
    assert_eq!(start(&ran), history, "D serves the cut and C's three fills");
    let ends = [
        (0, LEFT.before, SUFFIX_STEP),
        (SUFFIX_STEP, SUFFIX_STEP, 2 * SUFFIX_STEP),
    ];
    assert_eq!(
        chain(&ran.last),
        ends,
        "D's suffix starts at C's reserved end"
    );
    assert_eq!(ran.ownership, Ok(()));
}

#[test]
fn control_a_restart_that_ends_ahead_of_its_reservation_leaves_lsn_0_and_one_behind_it_keeps_its_reserved_end()
 {
    let ahead = run(Arm {
        reach: Reach::Published,
        ..LEFT
    });
    assert_eq!(ahead.reopened, None, "premise: D recorded no suffix");
    let alone = Start {
        opened: true,
        damage: 0,
        tails: 0,
        omitted: 0,
        ends: Vec::new(),
        hits: vec![FIRST],
        missed: vec![1, 2, 3, 4, EARLIER[0], EARLIER[1], EARLIER[2]],
    };
    assert_eq!(
        start(&ahead),
        alone,
        "ahead: the start serves D's checkpoint"
    );
    assert_eq!(
        chain(&ahead.last),
        [(0, 0, SUFFIX_STEP)],
        "ahead: the start's own suffix takes LSN 0"
    );
    let behind = run(Arm {
        reach: Reach::Reserved,
        ..LEFT
    });
    cleared(&behind);
    assert_eq!(behind.stale, [1, 2], "behind: C's blocks stand at D's LSNs");
    let unwritten = Start { tails: 1, ..alone };
    assert_eq!(
        start(&behind),
        unwritten,
        "behind: the start counts one tail and serves no fill of C's blocks"
    );
    let ends = [
        (0, 0, SUFFIX_STEP),
        (SUFFIX_STEP, SUFFIX_STEP, 2 * SUFFIX_STEP),
    ];
    assert_eq!(
        chain(&behind.last),
        ends,
        "behind: the start's own suffix starts at the reserved end"
    );
}
