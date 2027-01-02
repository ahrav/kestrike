//! Hand-written histories of an owner that is cut behind an INVALIDATE that got no answer and whose own host starts
//! again over what the cut left.
//!
//! C takes the volume over, loads warm from the checkpoint that A captured, and serves objects 1 to 4. A client asks
//! C to invalidate [`OBJECT`], C removes the object, and C is cut with no INVALIDATED sent. C's host then restarts
//! under the record that still names it owner and loads warm. The client reads every object, asks for the same
//! INVALIDATE again, receives its INVALIDATED, and reads every object once more.
//!
//! | The page write at the cut | The removal's record on the media | Required of the start |
//! | --- | --- | --- |
//! | begun and never applied | none | the object's exact old bytes, and a miss fails |
//! | committed with an unknown reply | none | the covered version is not served |
//! | begun and never applied | whole, behind the missing block of its own command | the object's exact old bytes |
//! | committed with an unknown reply | the same | the covered version is not served |
//!
//! In each arm the start serves the objects that nobody invalidated, and behind the later answer no GET returns the
//! covered version.
//!
//! The agreed properties are those of the fifth exclusion of `docs/durability-guarantees.md`:
//!
//! - UNRECORDED-INVALIDATE: an INVALIDATE that got no answer, whose entry no coverage write committed and whose
//!   removal the recovery reads in no record that it applies, is not an invalidation, so the object is an eligible
//!   one and the start owes its exact bytes.
//! - RETAINED-OR-REFUSED of `storage::volume::warm`: a load omits a version that its tenure's fenced coverage covers.
//! - FRONTIER of `storage::recovery::delta_replay`: a tail hole ends its suffix's exclusions, so a record behind it
//!   excludes nothing.
//! - An acknowledged INVALIDATE holds from its INVALIDATED on.
//!
//! The torn command ([`torn`]) is C's own. C's log hands two sealed blocks to one write, so each block names the
//! command's first block as the log writes it. The device holds that write, C is cut with no completion of it, and its
//! second block alone then lands. The whole record therefore stands behind the first missing block of its own command.
//!
//! What the INVALIDATE left is read from the stored page ([`covered`]) and from the media ([`removal_anywhere`]), behind
//! the cut and again behind the start's fence of the page, and the history hands it to the oracle. [`removal`] reads the
//! suffix in order and ends at the missing block, so it meets no record in any arm, and [`removal_anywhere`] finds the
//! one behind that block. So the history hands on that record as no exclusion, and the load's report shows the missing
//! block as the tail with one whole block behind it.
//!
//! The oracle judges the history twice, ahead of the second INVALIDATE and at the end. An INVALIDATE that the start's
//! own tenure acknowledges takes an entry that the tenure never restored out of the oracle's members
//! (`oracle::preservation`), so the judgment at the end alone passes a start that left the object out.
//!
//! Each wrong start is planted once and fails [`holds`] by the assertion that names it, and one of the oracle's two
//! judgments refuses the same history.
//!
//! Limits: simulation results over the simulated device and the store double. One member at version 0, one cut at
//! each page outcome, a torn command of two blocks, and no certified end above the suffix's start.

use super::failed_tail::clear_page;
use super::held_write::hold_the_picked_write;
use super::readmitted::{Tenured, UNSERVED, firsts, loaded, read_sweep, restart_of, rule_of, told};
use super::spent_page::Turned;
use super::stale_owner::{Cut, covered, cut_at, removal, removal_anywhere};
use super::*;
use crate::storage::volume_fixture::MAINTENANCE_LEN;
use crate::storage::warm_sim::{block_unit, whole_block_records};

/// The object the client asks to invalidate, one of the checkpoint's four.
const OBJECT: u8 = 2;
/// The fills of a torn arm: the first one's record lands whole ahead of the torn command, and the missing block held
/// the second one's.
const AHEAD: u8 = 5;
const MISSING: u8 = 6;
/// The LSN of the torn command's first block; the block behind it holds the removal's record.
const TORN: u64 = 1;

/// The assertions of [`holds`] that a planted wrong start fails.
const LEFT_OUT: &str = "the start left out an object that no exclusion names";
const UNAPPLIED: &str =
    "the start took the outcome from a removal record that its replay does not apply";
const COVERED: &str = "the start served the covered version behind its committed page write";
const ANSWERED: &str = "the start served the covered version behind the later answer";

/// What the cut left of the INVALIDATE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Arm {
    /// [`Cut::Begun`] or [`Cut::Unknown`]: the page write never applied, or committed.
    cut: Cut,
    /// Whether the removal's record stands whole behind the missing block of its own command. Without it no block of
    /// C's suffix was written.
    torn: bool,
}

const fn arm(cut: Cut, torn: bool) -> Arm {
    Arm { cut, torn }
}

/// A planted wrong start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    /// The start reads the other arm's coverage page: behind the reading at the cut, which the history records, the
    /// begun page write is applied or the committed entry is taken out.
    Misread,
    /// The client's second INVALIDATE counts as answered, and the owner leaves the object mapped.
    Mapped,
}

/// The members the oracle counted for each tenure, or the rule that the history fails.
type Judged = Result<Vec<u32>, String>;

/// What one history showed of the start, with the oracle's judgment ahead of the second INVALIDATE and at the end.
struct Ran {
    start: Tenured,
    judged: [Judged; 2],
}

/// The client asks C to invalidate [`OBJECT`], and C takes the INVALIDATE and removes the object.
fn asks(c: &mut Serving<'_>) {
    let sent = c.client.invalidate(object_key(OBJECT), 0, 0);
    sent.expect("premise: the link takes the INVALIDATE");
    for _ in 0..8 {
        if c.owner.held_invalidations() == 1 {
            break;
        }
        c.step();
    }
    let (held, mapped) = (c.owner.held_invalidations(), World::fill_unit(c, OBJECT));
    assert_eq!(
        (held, mapped),
        (1, None),
        "premise: C holds the entry and maps the object no more"
    );
}

/// C's journal command of two blocks that C's device never completes, as the bytes of its second block. C writes
/// [`AHEAD`]'s record in block 0, and while that write is held C seals [`MISSING`]'s record and the removal's into
/// one block each, so its next command carries both.
fn torn(world: &mut World, c: &mut Serving<'_>) -> Vec<u8> {
    let unit = |lsn: u64| block_unit(lsn)..block_unit(lsn) + 1;
    assert!(c.fill(world, AHEAD), "premise: C publishes a fill");
    c.capture_pass();
    let (first, _) = hold_the_picked_write(c, unit(0));
    assert!(c.fill(world, MISSING), "premise: C publishes a second fill");
    c.capture_pass();
    asks(c);
    c.capture_pass();
    c.control.release(first);
    let (command, _) = hold_the_picked_write(c, unit(TORN));
    let bytes = c.control.submitted(command);
    let mut bytes = bytes.expect("premise: the held write carries its bytes");
    assert_eq!(bytes.len(), 2 * IO_UNIT, "premise: one command, two blocks");
    assert!(
        world.join_fill(c, AHEAD),
        "premise: the fill is resident at the cut"
    );
    bytes.split_off(IO_UNIT)
}

/// Runs the history of `arm`, with the start planted wrong as `plant` states.
fn run(arm: Arm, plant: Option<Plant>) -> Ran {
    let mut world = World::new(4, false);
    // An owner takes an INVALIDATE from a client that holds its PUT grant.
    world.uploads = true;
    let page = world.page_key(OBJECT);
    // Each owner's maintenance buffer holds two blocks, so a command of its log can carry two.
    MAINTENANCE_LEN.set(2 * IO_UNIT as u32);
    let (lost, late, begun) = serve_taken(&mut world, c_host(), |world, c, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert_eq!(c.read_all(world), [1, 2, 3, 4], "premise: C serves the cut");
        assert!(c.open_suffix(&world.records), "premise: C's suffix opens");
        let late = if arm.torn {
            Some(torn(world, c))
        } else {
            asks(c);
            None
        };
        let begun = cut_at(world, c, page, arm.cut, "the same host");
        // An INVALIDATED that C had queued would reach the client in these rounds.
        for _ in 0..4 {
            c.step();
        }
        let answer = c.client.take_invalidated();
        assert_eq!(answer, None, "premise: the client has no answer at the cut");
        (c.tenure, late, begun)
    });
    if let Some(block) = &late {
        world.land(block_unit(TORN + 1), block);
    }
    let session = crate::net::ownership::session_of(lost.g as u32, lost.a as u32);
    let missing = whole_block_records(&world.unit(block_unit(TORN)), session, TORN);
    let read = removal(&world, lost, OBJECT);
    assert_eq!(
        (missing, read, removal_anywhere(&world, lost, OBJECT)),
        (None, None, arm.torn),
        "premise: the removal's record stands behind the missing block, or nowhere"
    );
    let left = |fence| {
        let behind = removal_anywhere(&world, lost, OBJECT);
        (covered(&world, fence, OBJECT), behind)
    };
    let stood = left(session);
    if plant == Some(Plant::Misread) {
        match begun {
            Some(write) => drop(write.run(&mut store_client(&world.records))),
            None => clear_page(&world, OBJECT),
        }
    }
    let (restarted, _) = restart_of(&world, c_host());
    let restarted = restarted.expect("premise: C's host restarts");
    let fenced = left(restarted.session().get());
    assert_eq!(
        fenced == stood,
        plant != Some(Plant::Misread),
        "premise: the start's fence leaves the page as the cut left it, and the plant alone changes it"
    );
    world.events.push(Event::Unanswered {
        n: OBJECT,
        label: first(OBJECT),
        tenure: lost,
        left: Some(if stood.0 {
            Left::Covered
        } else {
            Left::Neither
        }),
    });
    let members = |judged: Result<Vec<Preserved>, Verdict>| -> Judged {
        rule_of(judged).map(|accounts| accounts.iter().map(|of| of.members).collect())
    };
    let (start, ahead) = serve(&mut world, restarted, Source::Named, |world, c, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "the start loads warm");
        let mut start = loaded(c, outcome);
        assert!(c.open_suffix(&world.records), "the start's suffix opens");
        read_sweep(world, c, &mut start);
        let ahead = members(world.judged_history());
        if plant != Some(Plant::Mapped) {
            let pages = store_client(&world.records);
            let mut client = Turned { serving: c, pages };
            client.invalidate(object_key(OBJECT), 0);
        }
        let tenure = Some(c.tenure);
        world.events.push(Event::Invalidate { n: OBJECT, tenure });
        read_sweep(world, c, &mut start);
        (start, ahead)
    });
    MAINTENANCE_LEN.set(0);
    Ran {
        start,
        judged: [ahead, members(world.judged())],
    }
}

/// Requires of `arm`'s history what the module's table states, with the assertions a planted start fails first.
fn holds(arm: Arm, plant: Option<Plant>) {
    let Ran { start, judged } = run(arm, plant);
    let told = format!(
        "{arm:?}, planted {plant:?}: {}; judged ahead {:?}, judged at the end {:?}",
        told(&start),
        judged[0],
        judged[1]
    );
    println!("same-host: {told}");
    let [ahead, behind] = &start.sweeps[..] else {
        panic!("premise: a sweep of GETs on each side of the later answer: {told}");
    };
    for sweep in [ahead, behind] {
        assert!(
            sweep.inexact.is_empty(),
            "a hit returned other bytes: {told}"
        );
    }
    let served = |hits: &[(u8, u64)]| hits.contains(&(OBJECT, first(OBJECT).0));
    match (arm.cut == Cut::Unknown, arm.torn) {
        (true, _) => assert!(!served(&ahead.hits), "{COVERED}: {told}"),
        (false, false) => assert!(served(&ahead.hits), "{LEFT_OUT}: {told}"),
        (false, true) => assert!(served(&ahead.hits), "{UNAPPLIED}: {told}"),
    }
    assert!(!served(&behind.hits), "{ANSWERED}: {told}");

    let mut kept = vec![1, 3, 4];
    kept.extend(arm.torn.then_some(AHEAD));
    let mut owed = kept.clone();
    owed.extend((arm.cut == Cut::Begun).then_some(OBJECT));
    owed.sort_unstable();
    assert_eq!(
        (&ahead.hits, &behind.hits),
        (&firsts(&owed), &firsts(&kept)),
        "the start serves every other object of the cut on each side of the answer: {told}"
    );
    let (warm, omitted) = (start.report.warm, u64::from(arm.cut == Cut::Unknown));
    assert_eq!(
        (warm.installed, warm.omitted),
        (owed.len() as u64, omitted),
        "the load installs what it owes and omits the covered entry alone: {told}"
    );
    assert_eq!(
        (warm.suffix_tails, warm.suffix_behind, warm.suffix_damage),
        (1, u64::from(arm.torn), 0),
        "the load ends C's suffix at the unwritten tail, a torn command's whole block behind it: {told}"
    );
    let members = Ok(vec![4, owed.len() as u32]);
    assert_eq!(
        judged,
        [members.clone(), members],
        "the oracle passes the history on each side of the answer and counts each member: {told}"
    );
}

/// With no record of the removal on the media, the page alone decides what the start of the same host serves: the
/// exact old bytes where the page write never applied, and not the covered version where it committed.
#[test]
fn a_start_of_the_same_host_serves_an_unanswered_invalidates_object_exactly_where_its_page_write_never_applied()
 {
    holds(arm(Cut::Begun, false), None);
    holds(arm(Cut::Unknown, false), None);
}

/// A whole removal record behind the missing block of its own command decides nothing: the start serves the exact old
/// bytes where the page write never applied, and not the covered version where it committed.
#[test]
fn a_removal_record_behind_the_missing_block_of_its_own_command_hides_no_object_from_a_start_of_the_same_host()
 {
    holds(arm(Cut::Begun, true), None);
    holds(arm(Cut::Unknown, true), None);
}

/// Requires `red`, the failure of a planted history, to open with the assertion `named` and to show that the oracle's
/// judgment `at` refuses the same history by `rule`.
fn fails_by(red: &str, named: &str, (at, rule): (&str, &str)) {
    println!("same-host, planted: {red}");
    assert!(red.starts_with(named), "{red}");
    assert!(red.contains(&format!("judged {at} Err({rule:?})")), "{red}");
}

/// Plant: the start reads the never applied page write as committed, so it leaves the object out.
#[test]
fn control_a_start_that_leaves_out_an_object_no_exclusion_names_fails() {
    let red = refusal(|| holds(arm(Cut::Begun, false), Some(Plant::Misread)));
    fails_by(&red, LEFT_OUT, ("ahead", UNSERVED));
}

/// Plant: the replay applies the exclusions behind a tail hole, so the record behind the missing block hides the
/// object.
#[test]
fn control_a_start_that_applies_a_removal_record_behind_the_missing_block_fails() {
    let red = failure_under(DeltaReplayPlant::ExcludeBehindHole, || {
        holds(arm(Cut::Begun, true), None);
    });
    fails_by(&red, UNAPPLIED, ("ahead", UNSERVED));
}

/// Plant: the start reads the committed page without the entry, so it restores and serves the covered version.
#[test]
fn control_a_start_that_serves_the_version_its_committed_page_covers_fails() {
    let red = refusal(|| holds(arm(Cut::Unknown, false), Some(Plant::Misread)));
    let rule = "a recovery-safe exclusion was revived after restart";
    fails_by(&red, COVERED, ("ahead", rule));
}

/// Plant: the second INVALIDATE counts as answered while the object stays mapped, so a GET behind the answer returns
/// the covered version.
#[test]
fn control_a_start_that_serves_the_covered_version_behind_the_later_answer_fails() {
    let red = refusal(|| holds(arm(Cut::Begun, false), Some(Plant::Mapped)));
    let rule = "a hit of a version an acknowledged invalidation covered";
    fails_by(&red, ANSWERED, ("at the end", rule));
}
