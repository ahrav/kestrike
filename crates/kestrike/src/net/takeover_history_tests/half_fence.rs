//! Hand-written histories of an owner that is lost inside an invalidation, a successor that is lost between the fence
//! of two coverage pages, and a third owner that takes over, serves and is read.
//!
//! C takes the volume over, writes a checkpoint of its own that holds objects 1 to [`OBJECTS`], and takes three
//! INVALIDATEs: it acknowledges the one of object `a`, the page write of `b` commits and its reply is lost, and the
//! page write of `c` is begun and no store request leaves C. C is lost there, and no block of its suffix was written.
//! D takes over and is lost in its own fence ([`half_fenced`]): coverage page 0 holds D's session and page 1 still
//! holds C's. D serves nothing. The host of the capturing tenure then takes over, fences both pages, loads and serves,
//! and a client reads every object once.
//!
//! The objects are chosen by the page function. `a` and `b` stand on one page and `c` on the other, in two layouts, so
//! each of the three stands once on the page that D fenced and once on the page that it did not. `b` and `c` share no
//! page: the committed write of `b` raises the version of its page, so the store would refuse a late write of `c` on
//! that page for its version, whether or not D had fenced it.
//!
//! | The page of `c` | The page write of `c` | Required of the store and of the third owner |
//! | --- | --- | --- |
//! | fenced by D | never applied | `c` is served with its exact bytes, and a miss fails |
//! | not fenced by D | never applied | the same |
//! | fenced by D | arrives behind the loss of D | the store refuses it, and `c` is served with its exact bytes |
//! | not fenced by D | arrives behind the loss of D | the store takes it, and `c` is not served |
//!
//! In each row `a` and `b` are not served, and every object that no INVALIDATE names is served with its exact bytes.
//!
//! The agreed properties are those of `docs/durability-guarantees.md` on an invalidation and its recovery:
//!
//! - An acknowledged invalidation holds across every later owner, the first of the recovery events.
//! - CARRY-FORWARD of `storage::cache::coverage`: a page write of an earlier tenure either commits ahead of a
//!   successor's fence of that page, whose read then carries its entry, or fails its version condition.
//! - UNRECORDED-INVALIDATE: an INVALIDATE that got no answer, whose entry no coverage write committed ahead of the
//!   successor's fence and whose removal stands in no record and no checkpoint that the recovery reads, is no
//!   invalidation, so the recovery owes the object's exact bytes.
//!
//! [`left`] reads what each INVALIDATE left, under the session that fenced its page ahead of the third owner, and again
//! behind the third owner's fence of both pages. The two readings agree, and the history hands them to the oracle behind
//! that fence. A plant that changes the page in between leaves the first reading as the history's.
//!
//! Each wrong start and the wrong store are planted once, and each fails by the assertion that names it.
//!
//! Limits: simulation results over the simulated device and the store double. Two coverage pages, members at version 0,
//! one INVALIDATE of each outcome, and a fence that is cut between its two writes alone.

use super::cycles::readmit;
use super::failed_tail::clear_page;
use super::readmitted::{Tenured, UNSERVED, firsts, loaded, published, read_sweep, rule_of, told};
use super::stale_owner::{Cut, cut_at, left, removal};
use super::*;
use crate::failover::takeover::tests::designate;
use crate::net::ownership::session_of;
use crate::storage::store::Key;
use crate::storage::store::sim::{Arm, MemLog, Point, hooked};

/// The objects of C's checkpoint.
const OBJECTS: u8 = 8;
/// The coverage page that D fences, and the one it is lost ahead of.
const FENCED: u16 = 0;
const OTHER: u16 = 1;
/// The end of D's takeover.
const LOST: &str = "D is lost ahead of its fence of the other page";

/// The assertions that a planted wrong start or the planted store fails.
const PASSED: &str = "the store took C's page write behind D's fence of the page";
const UNREAD: &str = "the third owner served a covered version of the page that D had not fenced";
const SKIPPED: &str = "the third owner served a covered version of the page that D had fenced";
const LEFT_OUT: &str =
    "the third owner left out an object that no page and no applied record names";
const TAKEN: &str =
    "the third owner served a version whose page write committed ahead of its fence";

/// Where `c` stands, and whether its page write arrives behind the loss of D.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Row {
    page: u16,
    late: bool,
}

impl Row {
    /// Whether the store takes the page write of `c`: it arrives, and D had not fenced its page.
    fn taken(self) -> bool {
        self.late && self.page == OTHER
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    /// The third owner's fence reads the page of `a` and `b` with no entry on it, as a start holds a page that it
    /// leaves unread. Where D had fenced the other page alone, that start takes D's fence for a finished one; where D
    /// had fenced this page, it takes the entries of the pages of its own fence alone.
    Unread,
    /// The third owner drops `c` behind its load, and nothing on a page or on the media names `c`.
    Dropped,
    /// The store applies the late page write of `c` whatever its version condition says.
    Passes,
}

/// What one history showed: the three objects, the third owner's load and its one answer to a GET of each object, and
/// the members that the oracle counted for C and for the third owner or the rule that the history fails.
struct Ran {
    named: [u8; 3],
    third: Tenured,
    judged: Result<Vec<u32>, String>,
}

/// D's takeover, lost between its two fence writes. The product's fence reads both pages and writes them in page
/// order, and the store hook unwinds the takeover ahead of the write of page [`OTHER`], so D takes no turn behind it.
/// Returns D's session.
fn half_fenced(world: &mut World) -> u64 {
    world.designate_fresh();
    let (mut card, local) = world.host(d_host());
    fence_ahead(&world.records, world.shard, d_host());
    let other = Key::Page(world.shard, OTHER);
    let store = hooked(&world.records, other, Point::BeforeWrite, || {
        panic!("{LOST}")
    });
    let mut client = StoreClient::open(store, MemLog::default()).expect("a client");
    let path = takeover_of(&world.records, d_host());
    let ended = refusal(|| drop(path.run(&mut client, &local, &mut card)));
    assert_eq!(ended, LOST, "premise: D is lost inside its fence");
    let record = restart_tests::shard_now(&world.records);
    assert_eq!(record.owner, d_host(), "premise: the record names D");
    session_of(record.generation.get() as u32, record.attempts * 2)
}

/// Runs the history of `row`, with the wrong start or the wrong store that `plant` states.
fn run(row: Row, plant: Option<Plant>) -> Ran {
    let mut world = World::new(OBJECTS, false);
    let page_of = |world: &World, n: u8| match world.page_key(n) {
        Key::Page(_, page) => page,
        key => panic!("{key:?} is no coverage page"),
    };
    let (beside, alone): (Vec<u8>, Vec<u8>) =
        (1..=OBJECTS).partition(|&n| page_of(&world, n) != row.page);
    assert!(
        beside.len() > 2 && alone.len() > 1,
        "premise: each page also holds an object that no INVALIDATE names: {beside:?} and {alone:?}"
    );
    let named @ [a, b, c] = [beside[0], beside[1], alone[0]];

    let (lost, write) = serve_taken(&mut world, c_host(), |world, owner, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        drop(published(world, owner, c_host()));
        let served = owner.read_all(world).len();
        assert_eq!(served, usize::from(OBJECTS), "premise: C serves them all");
        owner.idle_device();
        for (n, cut) in [(a, Cut::Acknowledged), (b, Cut::Unknown)] {
            assert_eq!(hold(owner, n), Ok(true), "premise: C removes the object");
            cut_at(
                world,
                owner,
                world.page_key(n),
                cut,
                "the half-finished fence",
            );
        }
        assert_eq!(hold(owner, c), Ok(true), "premise: C removes the object");
        // C begins a write of each page it holds an entry on, in page order: that of `c`, and the retry of `b`.
        let begun = [FENCED, OTHER].map(|page| {
            let page = Key::Page(world.shard, page);
            cut_at(world, owner, page, Cut::Begun, "the half-finished fence")
        });
        let write = (begun.into_iter().flatten()).find(|write| write.page() == row.page);
        (owner.tenure, write.expect("premise: the begun write of c"))
    });
    for n in named {
        let removal = removal(&world, lost, n);
        assert_eq!(removal, None, "premise: the media hold no removal record");
    }

    let second = half_fenced(&mut world);
    let key = world.page_key(c);
    let commits = |world: &World| world.records.0.borrow().commit_count(&key);
    let before = commits(&world);
    if row.late {
        if plant == Some(Plant::Passes) {
            world.records.schedule(Arm::DoubleWin);
        }
        drop(write.run(&mut store_client(&world.records)));
    }
    let took = commits(&world) > before;
    assert!(!(took && row.page == FENCED), "{PASSED}: {row:?}");
    assert_eq!(
        took,
        row.taken(),
        "premise: the store takes C's write on C's own page"
    );

    // `left` holds each page to the session that fenced it: D's on the one page and C's on the other.
    let first_owner = session_of(lost.g as u32, lost.a as u32);
    let stood = named.map(|n| {
        let fenced = page_of(&world, n) == FENCED;
        left(&world, lost, if fenced { second } else { first_owner }, n)
    });
    let of_c = match row.taken() {
        true => Left::Covered,
        false => Left::Neither,
    };
    assert_eq!(
        stood,
        [Left::Covered, Left::Covered, of_c],
        "premise: what the three INVALIDATEs left"
    );
    if plant == Some(Plant::Unread) {
        clear_page(&world, a);
    }

    let host = restart_tests::host();
    readmit(&mut world, host);
    designate(&world.records, Some(host));
    let (taken, _) = world.takeover(host);
    let taken = taken.expect("premise: the third owner takes over");
    let session = taken.session().get();
    let fenced = named.map(|n| left(&world, lost, session, n));
    assert_eq!(
        fenced == stood,
        plant != Some(Plant::Unread),
        "premise: the third owner fences both pages as they stood, and the plant alone changes one"
    );
    let tenure = Some(lost);
    world.events.push(Event::Invalidate { n: a, tenure });
    for (n, left) in [(b, stood[1]), (c, stood[2])] {
        world.events.push(Event::Unanswered {
            n,
            label: first(n),
            tenure: lost,
            left: Some(left),
        });
    }
    let third = serve(&mut world, taken, Source::Named, |world, owner, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "the third owner loads warm");
        let mut third = loaded(owner, outcome);
        if plant == Some(Plant::Dropped) {
            assert!(
                owner.open_suffix(&world.records),
                "premise: its suffix opens"
            );
            assert!(owner.drop_entry(c), "premise: the plant takes effect");
        }
        read_sweep(world, owner, &mut third);
        third
    });
    let judged = rule_of(world.judged());
    Ran {
        named,
        third,
        judged: judged.map(|accounts| accounts.iter().map(|of| of.members).collect()),
    }
}

/// Requires of `row`'s history what the module's table states, with the assertions a planted start fails first.
fn holds(row: Row, plant: Option<Plant>) {
    let Ran {
        named: [a, b, c],
        third,
        judged,
    } = run(row, plant);
    let told = format!(
        "{row:?}, planted {plant:?}, a {a}, b {b}, c {c}: {}; judged {judged:?}",
        told(&third)
    );
    println!("half-fence: {told}");
    let [sweep] = &third.sweeps[..] else {
        panic!("premise: the client reads every object once: {told}");
    };
    assert!(
        sweep.inexact.is_empty(),
        "a hit returned other bytes: {told}"
    );
    let served = |n: u8| sweep.hits.contains(&(n, first(n).0));
    let covered = if row.page == FENCED { UNREAD } else { SKIPPED };
    assert!(!served(a) && !served(b), "{covered}: {told}");
    match row.taken() {
        true => assert!(!served(c), "{TAKEN}: {told}"),
        false => assert!(served(c), "{LEFT_OUT}: {told}"),
    }

    let owed: Vec<u8> = (1..=OBJECTS)
        .filter(|&n| n != a && n != b && (n != c || !row.taken()))
        .collect();
    assert_eq!(
        sweep.hits,
        firsts(&owed),
        "the third owner serves every other object: {told}"
    );
    let (warm, kept) = (third.report.warm, owed.len() as u64);
    assert_eq!(
        (warm.installed, warm.omitted),
        (kept, u64::from(OBJECTS) - kept),
        "the load installs what it owes and omits the covered entries alone: {told}"
    );
    assert_eq!(
        (warm.suffix_tails, warm.suffix_behind, warm.suffix_damage),
        (1, 0, 0),
        "the load meets C's suffix as the unwritten tail: {told}"
    );
    assert_eq!(
        judged,
        Ok(vec![u32::from(OBJECTS), kept as u32]),
        "the oracle passes the history and counts each member: {told}"
    );
}

/// Behind a fence that was cut between its two pages, the third owner serves neither the acknowledged nor the
/// committed INVALIDATE's object, on either page, and serves the object whose page write never applied with its exact
/// bytes, on either page.
#[test]
fn a_third_owner_behind_a_half_finished_fence_leaves_out_exactly_what_the_pages_name_on_either_page()
 {
    for page in [FENCED, OTHER] {
        holds(Row { page, late: false }, None);
    }
}

/// C's page write that arrives behind the loss of D decides its object on the page that D had not fenced alone: there
/// the store takes it and the third owner leaves the object out. Behind D's fence the store refuses it, and the third
/// owner serves the exact bytes.
#[test]
fn a_late_page_write_of_the_first_owner_takes_its_object_out_exactly_where_the_lost_fence_had_not_reached()
 {
    for page in [FENCED, OTHER] {
        holds(Row { page, late: true }, None);
    }
}

/// Requires `red`, the failure of a planted history, to open with the assertion `named` and to show that the oracle
/// refuses the same history by `rule`.
fn fails_by(red: &str, named: &str, rule: &str) {
    println!("half-fence, planted: {red}");
    assert!(red.starts_with(named), "{red}");
    assert!(red.contains(&format!("judged Err({rule:?})")), "{red}");
}

const RESTORED: &str = "a recorded restore of a covered version";

/// Plant: a start takes the broken-off fence for a finished one and holds no entry of the page that D had not fenced.
#[test]
fn control_a_third_owner_that_leaves_the_page_behind_the_lost_fence_unread_fails() {
    let row = Row {
        page: FENCED,
        late: false,
    };
    let red = refusal(|| holds(row, Some(Plant::Unread)));
    fails_by(&red, UNREAD, RESTORED);
}

/// Plant: a start holds the entries of the page of its own fence alone, and none of the page that D had fenced.
#[test]
fn control_a_third_owner_that_skips_the_page_the_lost_fence_had_reached_fails() {
    let row = Row {
        page: OTHER,
        late: false,
    };
    let red = refusal(|| holds(row, Some(Plant::Unread)));
    fails_by(&red, SKIPPED, RESTORED);
}

/// Plant: a start leaves out the object whose page write never applied, with nothing that names it.
#[test]
fn control_a_third_owner_that_leaves_out_an_object_nothing_names_fails() {
    for page in [FENCED, OTHER] {
        let row = Row { page, late: false };
        let red = refusal(|| holds(row, Some(Plant::Dropped)));
        fails_by(&red, LEFT_OUT, UNSERVED);
    }
}

/// Plant: the store applies C's late page write over D's fence.
#[test]
fn control_a_store_that_takes_a_page_write_of_the_first_owner_behind_the_lost_fence_fails() {
    let row = Row {
        page: FENCED,
        late: true,
    };
    let red = refusal(|| holds(row, Some(Plant::Passes)));
    println!("half-fence, planted: {red}");
    assert!(red.starts_with(PASSED), "{red}");
}
