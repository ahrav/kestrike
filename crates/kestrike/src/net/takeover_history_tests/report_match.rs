//! The report match: two legs that hold a load's own report to the history the harness wrote for it.
//!
//! The retention oracle judges the rows of a history: the restores of an activation against its retained set and
//! the reads against the restores. It reads no figure of a load's recovery report, so a change of a figure alone
//! leaves its verdict as it was. [`activate`] notes each load it records with a copy of the
//! owner's recovery report ([`Load`]), and [`World::judged`] runs [`judge`] over the history's rows and the notes,
//! behind the oracle and the ownership monitor. The legs read two figures of the report's warm report:
//!
//! - [`INSTALLED`]: the `Restore` rows of the load's tenure number the report's `installed`.
//! - [`FAILED_UNITS`]: the report's `failed_units` is the number of device units the load read of its checkpoint
//!   that a damage row of the load names and that neither a later restore read whole nor a later repair of the
//!   harness restored. Of those units, one that a read of the load's own bootstrap lied about counts ahead of
//!   both: no restore and no repair takes it out of the count.
//!
//! A load's damage rows are those behind the cut record of its cut and ahead of its `Activate` row, and those
//! `activate` wrote directly behind that row for the reads that lied to the load's own bootstrap. The leg counts
//! the units the load read: the units its checkpoint names under the layout of the warm read, and none where the
//! attach began no warm read, so such a load reports no failed unit. Of those units, one of which the tenure's
//! device delivered no read with success was read by no check of the load, by the device's own capture, and a
//! damage row on it names no failed unit. The capture is that evidence while it is whole: it passed no bound,
//! it holds a command for each one the device accepted, as a capture that was emptied behind the bootstrap's reads
//! does not, the device's count of accepted commands has not fallen below a count the tenure read of it, as
//! it falls where the device was rebased, which empties the capture and sets the device's counts to zero with it
//! (`Serving::rebased`), and it holds a command for each one the device accepted since it was built, which no
//! rebase restarts (`SimControl::accepted_since_built`): a rebased device that has since accepted as many commands
//! as the tenure had read of it shows no lower count. `activate` samples its
//! overflow as it notes the load: the world's ownership verdict then reads `Truncated` ahead of the legs, and a
//! direct judgment of the note stops.
//!
//! The leg counts every damaged unit the load read, whether or not the load's cut captured an entry on it, until
//! one of two things shows the unit whole behind its last damage row, and it holds `failed_units` to that count
//! exactly. A damage row between the cut record and the unit's first `Captured` row of the cut makes the unit
//! count like any other, where the oracle accounts damage on an entry's own unit to it only behind the entry's
//! capture.
//!
//! The first is the leg's own test for a restore that must have read the unit: a `Restore` row behind the unit's
//! last damage row, ahead of the load's activation or in the load's tenure, from the load's own cut, of an
//! object and label that the cut captured on the unit and on no other. The leg reads for it the cut's `Captured`
//! rows of that object and label ahead of the activation of the tenure that restored, and no later than the load's
//! own `Activate` row. It applies the test once for a unit, since a load reads a unit whole or fails it whole. A
//! restore of an entry that the cut captured on another unit, as another label of the object may be, shows nothing
//! of the unit. A restore from another cut read a unit of that cut's own checkpoint, and an entry that the cut
//! captured on two units leaves open which of them the restore read: neither shows the unit whole. The oracle's rule
//! for row-unit damage (`oracle::retention`, `damages`) takes a restore that passes this test for each entry on the
//! unit as well. Of the judged entry's own restore it does not ask for a capture on one unit alone: it takes the
//! restore of an entry captured on two units for a read of one of the two and judges the captures together.
//!
//! The leg reads the `Captured` rows by their place in the history. For a restore whose tenure has no `Activate`
//! row ahead of it, it takes the rows ahead of the `Restore` row. The oracle passes no history with such a restore,
//! since no activation named its cut to that tenure. The oracle also asks that the restore began behind the damage
//! row, since its restore row can hold an interval that was open at the damage. A `Restore` row of the harness is one
//! event with no interval, so the leg reads its place alone.
//!
//! The second is the harness's own record of a repair. The world keeps one image of the media as the capturing
//! tenure left them, taken where the world is built, and a unit is repaired where its bytes on the media equal
//! the image's whole. `World::land_again` lands the capturing tenure's write attempts of a unit again and
//! records each unit that the landing left so, and `World::corrupt` records the unit that its flip left so, as
//! the second of two flips does. The attempts are what lands and no reference, so a unit that an attempt a
//! history added to the list leaves with other bytes is not repaired. A load's note holds
//! the repairs that stood when the load's bootstrap started: a tenure copies them there, ahead of every read of
//! its load, and `activate` notes the load with the copy. `activate` stops a tenure whose world gained a repair
//! while its bootstrap was open, or behind its end and ahead of the activation: the rows do not tell whether the
//! load read the unit ahead of the landing, so such a history is stopped and not judged.
//! `activate` stops a tenure whose history gained a unit damage row in that time as well: the row would stand
//! ahead of the `Activate` row, and the rows do not tell whether the load read the unit ahead of it. A landing that
//! leaves a unit it covers with other bytes than the image's, where the unit held the image's bytes ahead of it,
//! writes a damage row of that unit. The capturing
//! tenure wrote the seeded checkpoint, so a noted repair of the unit behind the unit's last damage row shows the
//! unit whole to a load whose warm source carried that checkpoint, and to no other: the note holds which
//! checkpoint the load read, so the number a history gave the checkpoint's cut decides nothing. The repair shows
//! the unit whole with or without an entry on it: it holds for the slot's first unit, on which the cut captured
//! no entry, and for a unit none of whose entries the load restores. A repair is noted with the number of damage
//! rows of its unit
//! that the history held at the repair, and it stands behind the unit's last damage row where the rows ahead of
//! the `Activate` row hold no more damage rows of the unit than that. So a row of another kind that a history
//! sets anywhere moves no repair, and a damage row of the unit that a history sets by hand ahead of the
//! activation reads as later than every noted repair of the unit. A unit the load's own bootstrap was lied to
//! about counts whatever stands behind its damage row. The harness holds the lie's witness for that count: the
//! device delivered the lied read with success, and the bytes a misdirected read delivers, those of its copy's
//! unit, fail the lied unit's chunk checksum where the lie is armed and stand unchanged where `activate` checks
//! the lie spent (`World::arm_lies`, `World::lies_spent`).
//!
//! The legs judge a note whose activation names a cut, at its `Activate` row: the one `Activate` row of the noted
//! tenure and cut, at the noted index or where a history moved it. A load that named no cut read no
//! checkpoint and stays unjudged. The failed-units leg leaves a load unjudged when a whole-volume damage row
//! stands between its cut record and its `Activate` row, since that row names no unit, and when the load began a
//! warm read and the owner holds its loss account as undecided (`Volume::warm_decided`): the load ended ahead of
//! the stage that records the account, or stopped ahead of its commit, so its report holds no count of failed
//! units that its attach decided. A warm load that recorded its account and then ended refused, as unloadable,
//! collided or with failed metadata, is decided like one that committed, and the leg judges it. Both skips fall
//! behind every stop of the next paragraph and leave out the count alone, so a note the leg cannot judge stops
//! the judgment whether or not the owner decided its account: an undecided warm read under another layout than
//! the fixture's stops it as a decided one does, and so does an undecided load whose note holds a lie that the
//! rows behind its `Activate` row lack.
//!
//! A note the legs cannot judge stops the judgment with a sentence that names what it lacks ([`judge`]): no
//! `Activate` row of the note's tenure and cut or a second one, wherever it stands, no one cut record of its cut
//! ahead of its activation where a row the count reads, a damage row of a unit the load read or a whole-volume
//! row, stands between the places a record could stand, a warm read under another layout than the fixture's,
//! under which the harness writes its `Captured` rows, or one that does not hold its checkpoint's units, a
//! checkpoint the exclusive end of whose range of units no `u32` holds, a capture of its device that passed its
//! bound before `activate` noted the load, which shows no delivery behind the bound and so proves no unit unread,
//! or that holds fewer commands than the device accepted, as an emptied one does, or whose device accepted fewer
//! commands than the tenure had read of it or more since it was built than the capture holds, as a rebased one has,
//! or other damage rows behind its `Activate` row than those of its lies, which `activate` wrote there first: the
//! first damage rows, a whole-volume row among them, ahead of the next `Activate`, `Restore` or `Read` row of any
//! tenure and of the first row the tenure wrote behind its load, its own `LoadRefused` or `Dropped` row or a
//! `Publish` or `Invalidate` row tagged with it. Each is a fault of the history's own bookkeeping, as a row
//! rewritten by hand leaves it, and no figure of a report passes behind one. The lies' rows are compared by their units
//! alone, so a row of a lied unit that another fault wrote in that place passes for the lie's. The installed leg needs
//! the note's one `Activate` row and nothing else of these: the judge holds it for every noted load ahead of the
//! failed-units leg of any, so no such stop hides a load's installed count.
//!
//! The legs reach the loads of a history that `World::judged` judges and no other. `World::judged_history`,
//! `World::judged_group` and the cycles' own judgment of a window call the oracle without them. A history that
//! fails by the oracle or by the ownership monitor returns that verdict, and the legs do not run. The lies' damage rows
//! alone are asked for ahead of every verdict: the history that the oracle judges takes them by the same matcher
//! ([`Load::lie_rows`]), and stops with the same sentence where they are not there.
//!
//! A note also says for which units `activate` writes a `LoadRefused` row ([`Load::refused_on`]): the load
//! refused the whole cut on damage, two of its reads covered the unit, and a recorded fault names it. The units are the
//! journal's blocks, or the data units of the seeded checkpoint where none of them was whole. The oracle reads no figure
//! of a report, so the condition on the report stands there and nowhere else. A load of another checkpoint gets no row
//! for a data unit, since the harness knows no repair of its units.
//!
//! Two covering reads support such a row and are no proof that the unit failed its checks. One wrong refusal passes by
//! that. Two certified journal blocks are neighbours. Two flips of the first leave its bytes as they were behind two
//! damage rows, and the second is flipped with no damage row. The load reads both blocks in one command, finds the second
//! bad, and reads the two again. Its report counts one damaged suffix and names no block, so the first block gets the
//! row, and its undone fault excuses each member of a cut that an unrecorded fault cost. The world's image holds no
//! journal block, so the harness notes no repair of one.
//!
//! Two right holds and refusals can read as a loss of members that nothing else excuses, and each is a limit of the
//! note:
//!
//! - A damaged block at or above its suffix's certified end gets no row, so a refusal on it alone excuses no member. A
//!   replay takes such a hole for damage only where a whole block stands behind it, and for the unflushed tail
//!   otherwise. The note holds no reading of the blocks but the load's, and with a row for each such hole a load that
//!   refuses the cut on its plain tail would pass.
//! - A load that holds because two reads of one unit differed enters the history as an activation that restored
//!   nothing. The device's capture holds no bytes of a read, so only the load's own report says that the two differed,
//!   and no report excuses a member by itself. A case that arranges such a read holds the load to its hold by itself
//!   (`closed_end`).

use std::collections::BTreeMap;
use std::ops::Range;

use super::*;
use crate::failover::records::{Layout, Suffix as Recorded};
use crate::oracle::{OpId, RuleText, Violation};
use crate::storage::checkpoint::Plant;
use crate::storage::device::sim::{Attempt, Capture, Captured};
use crate::storage::warm_sim::{block_unit, region};

/// The rule of the installed leg.
const INSTALLED: &str = "a load's installed count differs from the restores of its tenure";
/// The rule of the failed-units leg.
const FAILED_UNITS: &str = "a load's failed units differ from the damaged units of its slot";

/// What a note lacks when the judgment stops on it: no one `Activate` row of its tenure and cut.
const NO_ROW: &str = "the report match lacks the one Activate row of a noted load's tenure and cut";
/// What a note lacks when the judgment stops on it: the one cut record of its cut ahead of its activation, where
/// the rows between the places a record could stand hold a row the count reads.
const NO_RECORD: &str =
    "the report match lacks the one cut record of a noted load's cut ahead of its activation";
/// What a note lacks when the judgment stops on it: a layout of its warm read that holds its checkpoint's units.
const NO_UNITS: &str =
    "the report match lacks the units of a noted load's checkpoint under its layout";
/// What a note lacks when the judgment stops on it: `Captured` rows under the layout of its warm read, which is
/// another than the fixture's, the one the harness writes those rows under.
const OTHER_LAYOUT: &str =
    "the report match lacks Captured rows under a noted load's layout, which is not the fixture's";
/// What a note lacks when the judgment stops on it: a `u32` for the exclusive end of its checkpoint's range of
/// units, which no `u32` holds.
const PAST_UNITS: &str =
    "the report match lacks a u32 for the exclusive end of a noted load's checkpoint units";
/// What a note lacks when the judgment stops on it: the damage rows of its lies as the first damage rows behind
/// its `Activate` row.
const NO_LIE_ROWS: &str =
    "the report match lacks the damage rows of a noted load's lies behind its Activate row";
/// What a note lacks when the judgment stops on it: the whole capture of its device. The capture passed its bound
/// before `activate` noted the load, so it shows no delivery behind the bound, or it was emptied: it holds fewer
/// commands than the device accepted, by its count now or since it was built, or the device's count of accepted
/// commands fell below one the tenure read, as a rebase leaves it. Each way it proves no unit unread.
const NO_CAPTURE: &str = "the report match lacks the whole capture of a noted load's device, which passed its bound or was emptied";

/// What [`Load::clipped`] presumes of a clipped load: the index in the world's events behind which its rows stand, its
/// tenure and cut, and the unit of each refusal row. A load with no unit held, and its `Activate` row goes out.
pub(super) type Clipped = (usize, (Tenure, CutId), Vec<u32>);

/// One load as [`activate`] noted it.
#[derive(Clone)]
pub(super) struct Load {
    /// The tenure that loaded, and the cut its activation names.
    tenure: Tenure,
    cut: Option<CutId>,
    /// The index of the load's `Activate` row in the world's events when `activate` noted it.
    at: usize,
    /// The units of the damage rows `activate` wrote directly behind the `Activate` row, in row order, one for each
    /// unit that the tenure's bootstrap was lied to about.
    lies: Vec<u32>,
    /// The device units the load read of the checkpoint its activation names: the units the checkpoint names in
    /// its slot under the layout of the warm read, and none where the attach began no warm read. For a checkpoint
    /// that names no such range, the sentence of what the note lacks, on which the judgment stops; a load that
    /// names no cut is not judged and holds [`NO_UNITS`].
    slot: Result<Range<u32>, &'static str>,
    unread: Vec<u32>,
    failed: (Vec<u32>, Vec<u64>),
    /// The device units of the journal blocks that the load read twice below their suffix's certified end: each at or
    /// above the record's cut and within one region of the suffix's start, outside which no replay reads and an LSN
    /// shares its unit with one a region away, whose unit the tenure's device delivered in two reads with success
    /// ([`Serving::journal`], [`confirmed_blocks`]). None where `slot` names no unit: the units are those of the
    /// fixture's layout, which places no block of a load that read under another one.
    journal: Vec<u32>,
    /// The units of `slot` that the tenure's device delivered in two reads with success.
    confirmed: Vec<u32>,
    /// Whether the device's capture held every event when `activate` noted the load: it passed no bound, it
    /// holds as many submitted commands as the device accepted, by its count now and since it was built, and the
    /// device's count of accepted commands had not fallen below a count the tenure read of it
    /// (`Serving::rebased`). A capture that passed its bound shows
    /// no delivery behind the bound, and one that was emptied, by a rebase of the device or with the device's
    /// counts left standing, shows none ahead of the emptying, so `unread` then proves no unit unread, and the
    /// judgment stops on the note.
    complete: bool,
    /// How the load ended.
    outcome: MetadataOutcome,
    /// Whether the load's count of failed units stands: its attach began no warm read, or the owner holds the
    /// warm load's loss account as decided (`Volume::warm_decided`), by its commit or by an ending refused as
    /// unloadable, collided or with failed metadata behind the stage that recorded the account. A load that began
    /// a warm read and ended ahead of that stage, or stopped ahead of its commit, holds no decided count, and the
    /// failed-units leg leaves its count unjudged, behind every stop of the leg.
    staged: bool,
    /// The owner's recovery report at the activation, of which the legs read the warm report.
    report: crate::storage::RecoveryReport,
    /// The repairs that stood when the load's bootstrap started, which the tenure copied there: each unit that a
    /// landing of
    /// `World::land_again` or a flip of `World::corrupt` left with the bytes of the world's image of the media as
    /// the capturing tenure left them,
    /// with the number of damage rows of that unit the history held at the repair.
    repairs: Vec<(u32, usize)>,
    /// Whether the load's warm source carried the checkpoint the capturing tenure wrote, whose write attempts
    /// `World::land_again` lands again. A noted repair shows a unit whole to such a load and to no other,
    /// whatever number the history gave the checkpoint's cut.
    seeded: bool,
}

/// The device units `named` names in its slot under `layout`.
///
/// # Errors
///
/// The sentence of what a note of the checkpoint lacks: [`NO_UNITS`] where the layout does not hold the slot, and
/// where the checkpoint names no unit or more units than a slot holds, and [`PAST_UNITS`] for a range whose
/// exclusive end no `u32` holds, so that no `Range<u32>` names it, as the range of the checkpoint whose one unit
/// is the last a `u32` names: a damage row names its unit in a `u32`, and
/// no world of the harness holds a device of that many units.
fn named_units(named: NamedCheckpoint, layout: &Layout) -> Result<Range<u32>, &'static str> {
    if !(1..=layout.slot_units).contains(&named.units) {
        return Err(NO_UNITS);
    }
    let first = layout.prefix_unit(named.slot, 0).ok_or(NO_UNITS)?;
    let first = u32::try_from(first).map_err(|_| PAST_UNITS)?;
    let end = first.checked_add(named.units).ok_or(PAST_UNITS)?;
    Ok(first..end)
}

/// The device units a load of `named` read, by the layout of the warm read its attach began: the units the
/// checkpoint names in its slot under that layout, and none where the attach began no warm read.
///
/// # Errors
///
/// [`OTHER_LAYOUT`] for a warm read under another layout than the fixture's, whatever the checkpoint names: the
/// harness writes its `Captured` rows under the fixture's layout, so such a load has no rows to be held to. For
/// a warm read under the fixture's layout, as [`named_units`] states.
fn read_units(named: NamedCheckpoint, layout: Option<Layout>) -> Result<Range<u32>, &'static str> {
    let fixture = crate::storage::warm_sim::layout();
    match layout {
        Some(layout) if layout != fixture => Err(OTHER_LAYOUT),
        Some(layout) => named_units(named, &layout),
        None => Ok(0..0),
    }
}

/// The device ranges of the reads the device delivered with success, by the commands and deliveries of a tenure's
/// device in `capture`: the device's evidence of what the load read.
fn read_ranges(capture: &[BoundaryEvent]) -> Vec<Range<u64>> {
    delivered(capture, true)
}

fn delivered(capture: &[BoundaryEvent], arrives: bool) -> Vec<Range<u64>> {
    let mut commands: Vec<(u64, bool, Range<u64>)> = Vec::new();
    let mut arrived: Vec<Range<u64>> = Vec::new();
    for event in capture {
        match event {
            BoundaryEvent::Submitted {
                token,
                write,
                start,
                len,
                ..
            } => commands.push((*token, *write, *start..*start + u64::from(*len))),
            BoundaryEvent::Delivered { token, success } if *success == arrives => {
                // A token names its latest command: a write delivered under a token an earlier read held
                // delivers no read.
                let command = commands.iter().rev().find(|(of, ..)| of == token);
                let read = command.filter(|(_, write, _)| !write);
                arrived.extend(read.map(|(.., bytes)| bytes.clone()));
            }
            BoundaryEvent::Delivered { .. } => {}
        }
    }
    arrived
}

fn failed_ranges(capture: &[BoundaryEvent], events: &[Captured]) -> Vec<Range<u64>> {
    let again = |event: &Captured| matches!(event, Captured::Delivered { status, .. } if status.unrecovered_read());
    let once = capture.iter().zip(events).filter(|(_, of)| !again(of));
    let once: Vec<BoundaryEvent> = once.map(|(event, _)| *event).collect();
    delivered(&once, false)
}

/// The device units of the journal blocks of `suffixes` below each one's certified end, at or above `from`, that two
/// ranges of `read` cover whole. The loader reads a block that failed its checks a second time, so one delivered read
/// is no confirmed damage.
fn confirmed_blocks(read: &[Range<u64>], from: u64, suffixes: &[Recorded]) -> Vec<u32> {
    let certified = suffixes.iter().flat_map(|suffix| {
        let end = suffix.certified.min(suffix.start.saturating_add(region()));
        suffix.start.max(from)..end
    });
    let units = certified.map(block_unit);
    units.filter(|&unit| read_twice(read, unit)).collect()
}

/// Whether two ranges of `read` cover device unit `unit` whole.
fn read_twice(read: &[Range<u64>], unit: u32) -> bool {
    undelivered(read, &(unit..unit + 1), 2).is_empty()
}

/// Whether one range of `read` covers device unit `unit` whole.
fn read_whole(read: &[Range<u64>], unit: u32) -> bool {
    undelivered(read, &(unit..unit + 1), 1).is_empty()
}

fn touches(ranges: &[Range<u64>], unit: u32) -> bool {
    let first = u64::from(unit) * IO_UNIT as u64;
    ranges.iter().any(|bytes| bytes.contains(&first))
}

/// Whether a load that read `units` of its checkpoint read under the fixture's layout, by which
/// [`block_unit`] places a journal block.
fn placed(units: Option<&Range<u32>>) -> bool {
    units.is_some_and(|units| !units.is_empty())
}

/// The units of `slot` that fewer than `times` ranges of `read` cover whole.
fn undelivered(read: &[Range<u64>], slot: &Range<u32>, times: usize) -> Vec<u32> {
    let whole = |unit: u32| {
        let first = u64::from(unit) * IO_UNIT as u64;
        let covers =
            |bytes: &&Range<u64>| bytes.start <= first && first + IO_UNIT as u64 <= bytes.end;
        read.iter().filter(covers).count()
    };
    (slot.clone()).filter(|unit| whole(*unit) < times).collect()
}

impl Load {
    /// The note of `serving`'s load, whose activation names `cut`, whose `Activate` row stands at index `at` of
    /// the world's events with one damage row for each unit of `lies` directly behind it. The note takes the
    /// repairs the tenure copied where its bootstrap started, which count for the load when `seeded`: its warm
    /// source carried the checkpoint the capturing tenure wrote. The checkpoint is the
    /// one the tenure's warm source carried, and the layout the one of the warm read the attach began.
    pub(super) fn noted(
        serving: &Serving<'_>,
        cut: Option<CutId>,
        rows: (usize, &[u32]),
        seeded: bool,
    ) -> Self {
        Self::of_capture(serving, &serving.control.capture(), cut, (rows, seeded))
    }

    fn of_capture(
        serving: &Serving<'_>,
        device: &Capture,
        cut: Option<CutId>,
        ((at, lies), seeded): ((usize, &[u32]), bool),
    ) -> Self {
        let loaded = serving.restores.filter(|_| cut.is_some());
        let layout = serving.owner.warm_layout();
        let slot = loaded.map_or(Err(NO_UNITS), |named| read_units(named, layout));
        let submitted = |event: &&Captured| matches!(event, Captured::Submitted { .. });
        let submitted = device.events.iter().filter(submitted).count() as u64;
        // A rebase empties the capture and sets the device's counts to zero with it, so a rebased capture agrees
        // with its device's count. The tenure's own count of the accepted commands shows the rebase until the
        // device has accepted as many again; the count since the device was built shows it from then on as well.
        let emptied = submitted != device.accepted
            || serving.rebased()
            || submitted != serving.control.accepted_since_built();
        let complete = !device.overflow && !emptied;
        let boundary = crate::net::adapters::boundary(device);
        let read = read_ranges(&boundary);
        let mut unread = slot
            .as_ref()
            .map_or_else(|_| Vec::new(), |units| undelivered(&read, units, 2));
        let refused = delivered(&boundary, false);
        unread.retain(|&unit| !read_whole(&read, unit) || touches(&refused, unit));
        let (from, suffixes) = &serving.journal;
        let suffixes = match placed(slot.as_ref().ok()) {
            true => suffixes.as_slice(),
            false => &[],
        };
        let journal = confirmed_blocks(&read, *from, suffixes);
        let units = slot.iter().cloned().flatten();
        let confirmed = units.filter(|&unit| read_twice(&read, unit)).collect();
        let failures = failed_ranges(&boundary, &device.events);
        let lost = |unit: &u32| touches(&failures, *unit);
        let replayed = suffixes.iter().enumerate().flat_map(|(level, suffix)| {
            let mut later = suffixes[level + 1..].iter();
            let end = match later.any(|later| later.session != suffix.session) {
                true => suffix.certified,
                false => suffix.end,
            };
            suffix.start.max(*from)..end.min(suffix.start.saturating_add(region()))
        });
        let failed = (
            slot.iter().cloned().flatten().filter(lost).collect(),
            replayed.filter(|&lsn| lost(&block_unit(lsn))).collect(),
        );
        let staged = serving.owner.warm_layout().is_none() || serving.owner.warm_decided();
        Self {
            tenure: serving.tenure,
            cut,
            at,
            lies: lies.to_vec(),
            slot,
            unread,
            failed,
            journal,
            confirmed,
            complete,
            outcome: serving.owner.volume_metadata_outcome(),
            staged,
            report: serving.owner.recovery_report(),
            repairs: serving.repairs.clone(),
            seeded,
        }
    }

    /// The load's tenure, the index of its `Activate` row in `events` and the indices of the damage rows of its lies
    /// behind that row ([`Load::lie_rows`]). `None` for a load that no read lied to, and for one that names no cut.
    ///
    /// # Panics
    ///
    /// As [`Load::judged`] states, and with [`NO_LIE_ROWS`] where the damage rows behind the `Activate` row are not
    /// those of the noted lies.
    pub(super) fn lied(&self, events: &[Event]) -> Option<(Tenure, usize, Vec<usize>)> {
        if self.lies.is_empty() {
            return None;
        }
        let (cut, at) = self.judged(events)?;
        let rows = self.lie_rows(events, (cut, at));
        let rows = rows.unwrap_or_else(|lack| panic!("{lack}"));
        Some((self.tenure, at, rows))
    }

    /// The indices in `events` of the damage rows of the noted lies, for the load of `cut` whose `Activate` row stands
    /// at index `at`.
    ///
    /// The rows behind the `Activate` row are read up to the first that ends the load's bootstrap: an `Activate`,
    /// `Restore` or `Read` row of any tenure, or a row the tenure wrote behind its load, its own `LoadRefused` or
    /// `Dropped` row or a `Publish` or `Invalidate` row tagged with it. The damage rows among them open with the noted
    /// lies, which `activate` writes ahead of them all. A whole-volume row is a damage row here as it is in the window:
    /// it names no unit, so one in a lie's place is not that lie's row.
    ///
    /// # Errors
    ///
    /// [`NO_LIE_ROWS`] when the first damage rows are not the damage rows of the noted lies.
    fn lie_rows(&self, events: &[Event], (cut, at): (CutId, usize)) -> Result<Vec<usize>, String> {
        let tenure = self.tenure;
        let behind = events.iter().enumerate().skip(at + 1);
        let behind = behind.take_while(|(_, event)| {
            let later = match event {
                Event::Activate { .. } | Event::Restore { .. } | Event::Read { .. } => true,
                Event::LoadRefused { tenure: by, .. } | Event::Dropped { tenure: by, .. } => {
                    *by == tenure
                }
                Event::Publish { tenure: by, .. } | Event::Invalidate { tenure: by, .. } => {
                    *by == Some(tenure)
                }
                _ => false,
            };
            !later
        });
        let mut damaged = behind.filter_map(|(row, event)| match event {
            Event::Damaged { unit } => Some((row, Some(*unit))),
            Event::VolumeLost => Some((row, None)),
            _ => None,
        });
        let lies = self.lies.iter();
        let rows = lies.map(|lie| damaged.next().filter(|(_, unit)| *unit == Some(*lie)));
        let rows: Option<Vec<usize>> = rows.map(|row| row.map(|(row, _)| row)).collect();
        let lies = &self.lies;
        rows.ok_or_else(|| format!("{NO_LIE_ROWS}: {tenure:?} of {cut:?}, lied about {lies:?}"))
    }

    /// For a refused load, `unread_on` returns the needed units the device failed when the report counts exactly those
    /// units.
    pub(super) fn unread_on(&self, outcome: MetadataOutcome) -> Option<Vec<u32>> {
        let warm = &self.report.warm;
        let refused =
            outcome == MetadataOutcome::Unloadable(LoadRefusal::Unreadable) && warm.installed == 0;
        let (slot, journal) = &self.failed;
        let missed = journal.len() as u64;
        let counted = u64::from(warm.unread_units) == slot.len() as u64
            && (warm.suffix_missed, warm.suffix_unread) == (missed, missed)
            && warm.first_unread_lsn == journal.iter().min().copied();
        let blocks = journal.iter().map(|&lsn| block_unit(lsn));
        let units: Vec<u32> = slot.iter().copied().chain(blocks).collect();
        let borne = counted && !units.is_empty();
        (refused && self.complete && borne).then_some(units)
    }

    /// The device units for which the load, which ended with `outcome`, gets a refusal row, each of which two or more
    /// reads of the load each delivered whole and a recorded fault names: the journal blocks below their suffix's
    /// certified end, where the report counts a damaged suffix, and every data unit of the seeded checkpoint, where the
    /// report counts as many failed units and each of them meets these conditions: the load then has no whole entry of
    /// the slot to install beside the suffixes'. The fault is one of the load's lies, or a damage row of `events` ahead
    /// of the load's `Activate` row and behind both the cut's record and the last restore from the cut that read the
    /// unit whole: for a journal block the last one of all, since a load that restored from the cut read each certified
    /// block of its own journal whole, and for a data unit the last one of an entry on it ([`read_whole_by`]). A fault
    /// of a data unit behind which the harness noted a repair is none ([`Load::repaired`]). A journal block is asked for
    /// no repair, since the world's image holds none to land again.
    ///
    /// None unless the load ended `Unloadable(StaleWrite)` with nothing installed and its report counts no unread, no
    /// missed and no disputed unit or block; none for a cut with no record; none under a device
    /// capture that is not whole; and none for a load that read no checkpoint unit under the fixture's layout, the one
    /// that places the note's journal blocks.
    ///
    /// The report counts damaged suffixes and names no block, so a row is a witness and shows no cause. Two covering
    /// reads support it and prove nothing, since the capture holds no bytes: a loader reads a block that failed its
    /// checks again, and it can read a whole one again beside it. A restore closes the window
    /// for every block, one outside the restoring load's certified journal included, and a fault it hides excuses
    /// nothing.
    pub(super) fn refused_on(&self, events: &[Event], outcome: MetadataOutcome) -> Vec<u32> {
        let warm = &self.report.warm;
        let refused =
            outcome == MetadataOutcome::Unloadable(LoadRefusal::StaleWrite) && warm.installed == 0;
        let read_alike = (warm.unread_units, warm.disputed_units) == (0, 0)
            && (warm.suffix_unread, warm.suffix_missed, warm.disputed_blocks) == (0, 0, 0);
        let units = match self.slot.as_ref() {
            Ok(units) if refused && read_alike && self.complete && !units.is_empty() => units,
            _ => return Vec::new(),
        };
        let of_cut = |cut: &CutId| Some(*cut) == self.cut;
        let recorded = |event: &Event| matches!(event, Event::Cut { cut } if of_cut(cut));
        let restored = |event: &Event| matches!(event, Event::Restore { cut, .. } if of_cut(cut));
        let ahead = &events[..self.at];
        let Some(record) = ahead.iter().rposition(recorded) else {
            return Vec::new();
        };
        // Whether a fault of `unit` stands behind the cut's record and behind the last restore that `read` it whole.
        let faulted = |unit: u32, read: &dyn Fn(usize) -> bool| {
            let whole = |&row: &usize| restored(&ahead[row]) && read(row);
            let since = (record..ahead.len()).rev().find(whole).unwrap_or(record);
            let names = |event: &Event| matches!(event, Event::Damaged { unit: of } if *of == unit);
            self.lies.contains(&unit) || ahead[since..].iter().any(names)
        };
        let journal = self.journal.iter().copied();
        let journal = journal.filter(|&unit| warm.suffix_damage > 0 && faulted(unit, &|_| true));
        // The slot's first unit holds counts and no entry.
        let data = units.start + 1..units.end;
        let failed = |unit: u32| {
            let read = |row| read_whole_by(ahead, row, self.at, unit);
            let repaired = !self.lies.contains(&unit) && self.repaired(ahead, unit);
            self.confirmed.contains(&unit) && faulted(unit, &read) && !repaired
        };
        let each = self.seeded
            && u64::from(warm.failed_units) >= data.len() as u64
            && data.clone().all(failed);
        journal.chain(data.filter(|_| each)).collect()
    }

    /// What a whole capture could have put into the history for a load that it clipped, where one of the two writers
    /// writes a row for the load's outcome. A load that refused the cut on damage gets a refusal row for each recorded
    /// fault ahead of its activation and for each of its lies, behind the rows of the lies. A load that held on an unread
    /// block gets an `Unread` row in place of its `Activate` row. `None` for every other load, and for a refusal with no
    /// recorded fault, which no whole capture explains either.
    pub(super) fn clipped(&self, events: &[Event]) -> Option<Clipped> {
        let refused = match self.outcome {
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite) => true,
            MetadataOutcome::Unloadable(LoadRefusal::Unreadable) if self.lies.is_empty() => false,
            _ => return None,
        };
        if self.complete || self.report.warm.installed > 0 {
            return None;
        }
        let (cut, at) = self.judged(events)?;
        let recorded = events[..at].iter().filter_map(|event| match event {
            Event::Damaged { unit } => Some(*unit),
            _ => None,
        });
        let faults = recorded.chain(self.lies.iter().copied());
        let faults: Vec<u32> = faults.filter(|_| refused).collect();
        if refused && faults.is_empty() {
            return None;
        }
        let lies = self.lie_rows(events, (cut, at)).ok()?;
        let behind = lies.last().copied().unwrap_or(at);
        Some((behind, (self.tenure, cut), faults))
    }

    /// The cut of a load the legs judge and the index of its `Activate` row in `events`: a load whose activation
    /// names a cut, at the one `Activate` row of the noted tenure and cut, at the noted index or where a history
    /// moved it. `None` for a load that names no cut.
    ///
    /// # Panics
    ///
    /// With [`NO_ROW`] when `events` holds no `Activate` row of the noted tenure and cut, or a second one wherever
    /// it stands: the rows then do not tell which one the noted load wrote.
    fn judged(&self, events: &[Event]) -> Option<(CutId, usize)> {
        let cut = self.cut?;
        let own = |event: &Event| match event {
            Event::Activate { tenure, cut: of } => (*tenure, *of) == (self.tenure, Some(cut)),
            Event::Unread {
                tenure, cut: of, ..
            } => (*tenure, *of) == (self.tenure, cut),
            _ => false,
        };
        let rows = events.iter().enumerate().filter(|(_, event)| own(event));
        let rows: Vec<usize> = rows.map(|(at, _)| at).collect();
        let [at] = rows[..] else {
            let (tenure, noted) = (self.tenure, self.at);
            panic!("{NO_ROW}: {tenure:?} of {cut:?}, noted at index {noted}, stands at {rows:?}");
        };
        Some((cut, at))
    }

    /// The index of the load's `Activate` row in `events`, whether the load's report breaks the installed leg
    /// against `events`, and whether it breaks the failed-units leg. `None` for a load that names no cut.
    ///
    /// # Errors
    ///
    /// The failed-units leg's part is the sentence of what the leg lacks, as [`Load::damaged_units`] states it.
    ///
    /// # Panics
    ///
    /// As [`Load::judged`] states.
    fn broken(&self, events: &[Event]) -> Option<(usize, bool, Result<bool, String>)> {
        let (cut, at) = self.judged(events)?;
        let warm = self.report.warm;
        let restored = |event: &&Event| matches!(event, Event::Restore { tenure, .. } if *tenure == self.tenure);
        let restores = events.iter().filter(restored).count() as u64;
        let installed = warm.installed != restores;
        let failed = u64::from(warm.failed_units);
        let held = |units: Option<u64>| units.is_some_and(|counted| counted != failed);
        let failed_units = self.damaged_units(events, (cut, at)).map(held);
        Some((at, installed, failed_units))
    }

    /// The number of damaged units the failed-units leg holds the report to, for the load of `cut` whose
    /// `Activate` row stands at index `at` of `events`, as the module states them: the units the load read of its
    /// checkpoint that a damage row of the load names and that neither a restore read whole nor a noted repair
    /// restored since, with each unit the load's own bootstrap was lied to about, where the load read that unit.
    /// `None` leaves the leg unjudged:
    /// the load began a warm read whose loss account the owner holds as undecided, or a whole-volume damage row
    /// stands between the cut record and the `Activate` row. Both are asked behind every stop below, the damage
    /// rows of the noted lies included, so they leave out the count alone.
    ///
    /// # Errors
    ///
    /// The sentence of what the leg lacks: the note's own, [`NO_UNITS`], [`OTHER_LAYOUT`] or [`PAST_UNITS`], when
    /// the note names no range of units, [`NO_CAPTURE`] when the capture of the load's device passed its bound
    /// before the load was noted, held fewer commands than the device accepted or stood on a rebased device,
    /// [`NO_RECORD`] when
    /// `events` holds no cut record of `cut` ahead of the activation, or more than one, and a row the count reads
    /// stands where the window's readings differ, and [`NO_LIE_ROWS`] when the first damage
    /// rows behind the `Activate` row are not the damage rows of the noted lies.
    fn damaged_units(
        &self,
        events: &[Event],
        (cut, at): (CutId, usize),
    ) -> Result<Option<u64>, String> {
        let tenure = self.tenure;
        // Every stop stands ahead of the skip of an undecided load, the note's own lack first: a note the leg
        // cannot judge stops the judgment whether or not the owner decided its account.
        let slot = match self.slot.as_ref() {
            Ok(slot) => slot,
            Err(lack) => return Err(format!("{lack}: {tenure:?} of {cut:?}")),
        };
        // A capture that passed its bound shows no delivery behind the bound, and one that was emptied shows none
        // ahead of the emptying, so it proves no unit of `unread`
        // unread, and the count of the units the load read has no ground.
        if !self.complete {
            return Err(format!("{NO_CAPTURE}: {tenure:?} of {cut:?}"));
        }
        let ahead = &events[..at];
        let read = |unit: &u32| slot.contains(unit) && !self.unread.contains(unit);
        let counts = |event: &Event| match event {
            Event::VolumeLost => true,
            Event::Damaged { unit } => read(unit),
            _ => false,
        };
        // The window opens behind the cut record. With no record, or with more than one, it opens where every
        // reading of them agrees: no row that the count reads stands where the readings differ.
        let recorded = |event: &Event| matches!(event, Event::Cut { cut: of } if *of == cut);
        let records = ahead
            .iter()
            .enumerate()
            .filter(|(_, event)| recorded(event));
        let records: Vec<usize> = records.map(|(row, _)| row).collect();
        let (differ, record) = match records[..] {
            [] => (0..at, at),
            [one] => (one..one, one + 1),
            [first, .., last] => (first + 1..last, last + 1),
        };
        if events[differ].iter().any(counts) {
            return Err(format!("{NO_RECORD}: {tenure:?} of {cut:?}"));
        }
        // The units the load's own bootstrap was lied to about and the load read: the device delivered those
        // reads, so each counts. The lie rows are asked for ahead of the look at the window, so a note whose lie
        // rows are missing stops the judgment where a whole-volume row stands in the window as well.
        self.lie_rows(events, (cut, at))?;
        let taken: BTreeSet<u32> = self.lies.iter().copied().filter(read).collect();
        // An undecided load holds no count of failed units that its attach decided. The skip leaves out the count
        // alone: every stop above holds for the note as for a decided one.
        if !self.staged {
            return Ok(None);
        }
        // Each damaged unit the load read with the index of the last damage row that names it.
        let mut damaged = BTreeMap::new();
        for (row, event) in events.iter().enumerate().take(at).skip(record) {
            match event {
                Event::VolumeLost => return Ok(None),
                Event::Damaged { unit } if read(unit) => {
                    damaged.insert(*unit, row);
                }
                _ => {}
            }
        }
        // A lied unit counts once, with or without a damage row of the window.
        for unit in &taken {
            damaged.remove(unit);
        }
        let whole = |unit: u32, since: usize| {
            events.iter().enumerate().any(|(row, event)| match event {
                Event::Restore {
                    tenure, cut: from, ..
                } => {
                    row > since
                        && (row < at || *tenure == self.tenure)
                        && *from == cut
                        && read_whole_by(events, row, at, unit)
                }
                _ => false,
            })
        };
        let failed =
            |(unit, since): (&u32, &usize)| !(whole(*unit, *since) || self.repaired(ahead, *unit));
        let failed = damaged.iter().filter(|unit| failed(*unit)).count();
        Ok(Some((taken.len() + failed) as u64))
    }

    /// Whether a noted repair stands behind the last damage row of `unit` in `ahead`, the rows ahead of the load's
    /// activation.
    ///
    /// A noted repair left a unit with the bytes the capturing tenure wrote, which are those of the seeded
    /// checkpoint, so it shows the unit whole to a load of that checkpoint alone, whatever number its cut has.
    /// The note holds the number of damage rows of the unit that stood at the repair, so the repair
    /// stands behind the unit's last damage row where the rows ahead of the activation hold no more of them: a
    /// row of another kind, wherever a history sets it, moves no repair.
    fn repaired(&self, ahead: &[Event], unit: u32) -> bool {
        let named = |event: &&Event| matches!(event, Event::Damaged { unit: of } if *of == unit);
        let rows = ahead.iter().filter(named).count();
        let behind = |(of, stood): &(u32, usize)| *of == unit && *stood >= rows;
        self.seeded && self.repairs.iter().any(behind)
    }
}

/// Whether the `Restore` row at index `row` of `events` read `unit` whole: its cut captured its entry on that row unit
/// and on no other, by the rows ahead of the activation of the tenure that restored, and no later than index `at`. A
/// restore reads what its cut captured before its tenure opened.
pub(super) fn read_whole_by(events: &[Event], row: usize, at: usize, unit: u32) -> bool {
    let Event::Restore {
        n,
        label,
        tenure: restorer,
        cut,
    } = events[row]
    else {
        return false;
    };
    let activated =
        |event: &Event| matches!(event, Event::Activate { tenure, .. } if *tenure == restorer);
    let own = events[..row].iter().rposition(activated);
    let opened = &events[..own.unwrap_or(row).min(at)];
    captured_on_alone(opened, (n, label, cut), unit)
}

/// Whether the `Captured` rows of `cut` for object `n` under `label` name `unit`, and no other, as their row unit.
fn captured_on_alone(events: &[Event], (n, label, cut): (u8, Label, CutId), unit: u32) -> bool {
    let mut units = events.iter().filter_map(|event| match event {
        Event::Captured {
            n: of,
            label: under,
            units: (row, _),
            cut: from,
            ..
        } if (*of, *under, *from) == (n, label, cut) => Some(*row),
        _ => None,
    });
    units.next() == Some(unit) && units.all(|of| of == unit)
}

/// A `Restart` violation of `rule` whose op is `at`, the index of a load's `Activate` row in the world's events.
/// The rule catalog of `net::world_tests::narrate::rules` holds each text a call passes.
fn violation(at: usize, rule: RuleText) -> Verdict {
    Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule,
    })
}

/// Judges the noted loads of `loads` against `events`, the world's history rows, in two passes, each in the order
/// `activate` noted the loads: the first holds the installed leg of every load, and the second the failed-units
/// leg of every load.
///
/// # Errors
///
/// A `Restart` violation whose rule is [`INSTALLED`] for the first load that breaks the installed leg, and, where
/// no load breaks it, [`FAILED_UNITS`] for the first load that breaks the failed-units leg. Its op is the index of
/// that load's `Activate` row in `events`, which is no row number of the oracle's history.
///
/// # Panics
///
/// When a noted load that names a cut lacks what the legs judge it by, with the sentence that names the lack:
/// [`NO_ROW`], which stops both legs at that load in the first pass, and [`NO_RECORD`], [`NO_UNITS`],
/// [`OTHER_LAYOUT`], [`PAST_UNITS`], [`NO_CAPTURE`] or
/// [`NO_LIE_ROWS`], which stop the failed-units leg in the second pass, behind the installed leg's judgment of
/// every load. Each stop of the second pass holds for a load whose loss account the owner holds as undecided as
/// for a decided one: the skip of an undecided load falls behind every stop, directly ahead of the count, and
/// leaves out the count alone ([`Load::damaged_units`]). The judgment of such a history stops, so no report passes
/// behind a note the legs cannot judge. The
/// first pass reads the row of every note that names a cut before it returns, so such a note with no one row
/// stops the judgment ahead of any leg's violation, an earlier load's broken installed leg included. A note that
/// names no cut has no row to read, and neither pass judges it.
pub(super) fn judge(events: &[Event], loads: &[Load]) -> Result<(), Verdict> {
    let judged = loads.iter().filter_map(|load| load.broken(events));
    let judged: Vec<_> = judged.collect();
    if let Some((at, ..)) = judged.iter().find(|(_, installed, _)| *installed) {
        return Err(violation(*at, rule!(INSTALLED)));
    }
    for (at, _, failed_units) in judged {
        match failed_units {
            Ok(true) => return Err(violation(at, rule!(FAILED_UNITS))),
            Ok(false) => {}
            Err(lack) => panic!("{lack}"),
        }
    }
    Ok(())
}

/// The row-unit arms of the injected-damage history under the reader's `plant`: tenure A's cut of 50 objects, the
/// unit of the last object's row flipped on the media with its damage row, and C's takeover, warm load and read of
/// every object ([`taken_over_under_lies`], with no lie listed). Returns the world, the load's outcome and the
/// objects with a row on the damaged unit.
fn lost_row_unit(plant: Option<Plant>) -> (World, MetadataOutcome, Vec<u8>) {
    let mut world = World::new(50, false);
    let last = world.objects.last().expect("an object").n;
    let (row, _) = world.units(last);
    let lost = world.on_unit(row);
    world.corrupt(row);
    let (outcome, ..) = taken_over_under_lies(&mut world, plant, None, "the row-unit arm");
    (world, outcome, lost)
}

/// A note built by hand: `tenure`'s load of [`CUT`] whose `Activate` row stands at index `at`, over a checkpoint
/// of the device units 9 to 11, the one the capturing tenure wrote, with a report that counts no install and no
/// failed unit.
fn note(tenure: Tenure, at: usize) -> Load {
    Load {
        tenure,
        cut: Some(CUT),
        at,
        lies: Vec::new(),
        slot: Ok(9..12),
        unread: Vec::new(),
        failed: Default::default(),
        journal: Vec::new(),
        confirmed: Vec::new(),
        complete: true,
        outcome: MetadataOutcome::Open,
        staged: true,
        report: Default::default(),
        repairs: Vec::new(),
        seeded: true,
    }
}

/// The rule of each leg the one load of `world` breaks, the installed leg first; none for an unjudged load.
///
/// # Panics
///
/// When the world holds no load or more than one; when its load names a cut and the rows hold no `Activate` row
/// of the load's tenure and cut, or a second one ([`Load::judged`]); and with the sentence of what the
/// failed-units leg lacks, where it lacks it.
fn broken(world: &World) -> Vec<&'static str> {
    assert_eq!(world.loads.len(), 1, "the loads of the history");
    let judged = world.loads[0].broken(&world.events);
    let legs = judged.map_or([false; 2], |(_, installed, failed_units)| {
        [
            installed,
            failed_units.unwrap_or_else(|lack| panic!("{lack}")),
        ]
    });
    let rules = [INSTALLED, FAILED_UNITS].into_iter().zip(legs);
    rules
        .filter_map(|(rule, broken)| broken.then_some(rule))
        .collect()
}

/// A load's report is held to the history by a leg for each figure, on the lost arm of the injected-damage history
/// with a row-unit fault: C's load loses the nine objects with a row on the damaged unit and restores the other 41.
///
/// - The true report, 41 installed and one failed unit, passes both legs, and the history passes the oracle with
///   the nine lost members excused. The rule catalog lists each leg's rule under the scope `oracle` and no other.
/// - With `installed` raised or lowered by one over the same rows, or counted as none, the history fails by the
///   installed leg and the failed-units leg passes.
/// - With `failed_units` raised or lowered by one over the same rows, the history fails by the failed-units leg
///   and the installed leg passes.
/// - Under the reader that refuses the whole slot on a damaged unit, the load is refused and the history fails by
///   the oracle's retention rule, ahead of the legs. The legs alone pass the refused load, which reads no `Restore`
///   row against 0 installed and counts the damaged unit failed. With no install counted, its report with no failed
///   unit fails by the failed-units leg alone, and with `installed` raised by one it fails by the installed leg.
///
/// The repaired arm, in which the landing's noted repair shows the damaged unit whole by itself, against 0 failed
/// units, is `injected_damage_loses_exactly_its_damage_set_and_a_repeated_landing_repairs_it`, which
/// `World::judged` judges with the legs.
#[test]
fn a_wrong_figure_of_a_loads_report_over_a_right_set_fails_by_the_leg_that_names_it() {
    let installed = "a load's installed count differs from the restores of its tenure";
    let failed_units = "a load's failed units differ from the damaged units of its slot";
    for rule in [installed, failed_units] {
        let scoped = crate::net::world_tests::narrate::rules::scoped();
        let scopes = scoped.filter_map(|(scope, text)| (text == rule).then_some(scope));
        let scopes: Vec<&str> = scopes.collect();
        assert_eq!(scopes, ["oracle"], "the catalog's scope of {rule}");
    }
    let (mut world, outcome, mut lost) = lost_row_unit(None);
    assert_eq!(outcome, MetadataOutcome::Open);
    lost.sort_unstable();
    let kept: Vec<u8> = (1..=50).filter(|n| !lost.contains(n)).collect();
    assert_eq!(
        (lost.len(), world.restored()),
        (9, kept),
        "the load loses the rows of the damaged unit alone"
    );
    assert_eq!(broken(&world), [""; 0], "the true report");
    let warm = world.loads[0].report.warm;
    assert_eq!(
        (warm.installed, warm.failed_units),
        (41, 1),
        "the true report"
    );
    let units = Ok(9..12);
    assert_eq!(world.loads[0].slot, units, "the checkpoint's three units");
    let account = account(world.judged());
    let mut excused: Vec<u8> = account.excused.iter().map(|(key, _)| key.0).collect();
    excused.sort_unstable();
    assert_eq!((account.members, account.served, excused), (50, 41, lost));

    world.loads[0].report.warm.installed += 1;
    assert_eq!(broken(&world), [installed], "installed raised by one");
    assert_eq!(violated(world.judged()), (Obligation::Restart, installed));
    world.loads[0].report.warm.installed = 40;
    assert_eq!(broken(&world), [installed], "installed lowered by one");
    world.loads[0].report.warm.installed = 0;
    assert_eq!(broken(&world), [installed], "no install counted");
    world.loads[0].report.warm = warm;
    world.loads[0].report.warm.failed_units += 1;
    assert_eq!(broken(&world), [failed_units], "failed_units raised by one");
    assert_eq!(
        violated(world.judged()),
        (Obligation::Restart, failed_units)
    );
    world.loads[0].report.warm.failed_units = 0;
    assert_eq!(
        broken(&world),
        [failed_units],
        "failed_units lowered by one"
    );

    let (mut refused, outcome, _) = lost_row_unit(Some(Plant::AllOrNothing));
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    assert_eq!(outcome, stale, "the control reader refuses the load");
    assert_eq!(
        refused.restored(),
        [0; 0],
        "a refused load restores nothing"
    );
    let counted = refused.loads[0].report.warm;
    assert_eq!(
        (counted.installed, counted.failed_units),
        (0, 1),
        "a refused load installs nothing and counts the damaged unit"
    );
    assert_eq!(broken(&refused), [""; 0], "the refused load");
    refused.loads[0].report.warm.failed_units = 0;
    assert_eq!(
        broken(&refused),
        [failed_units],
        "a refused load that counts no failed unit"
    );
    refused.loads[0].report.warm = counted;
    refused.loads[0].report.warm.installed += 1;
    assert_eq!(
        broken(&refused),
        [installed],
        "a refused load that counts one"
    );
    let retention = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(violated(refused.judged()), (Obligation::Restart, retention));
}

/// [`Load::refused_on`] names the journal block of a refused load only where the load's report counts a damaged
/// suffix, its device delivered a read of the block and a recorded fault names it, on the history of a [`suffixed`]
/// shard whose certified removal block is flipped
/// with its damage row. The load read both certified blocks, the flipped one twice, and that one is named. No block is named once one
/// of these departs: the load's outcome, each figure of the report the condition reads, the capture, the cut or the
/// layout of the note. Ahead of the load the rows name the block where its damage row stands behind the cut's record
/// and behind each restore from the cut, an earlier activation of the cut between them or not. A lie to the load
/// needs no damage row there, and with no record of the cut no fault names a block.
///
/// Where both certified blocks are flipped, the report counts two damaged suffixes and the history holds one row for
/// each block.
///
/// A row names the cut that its load activated. In the history of the same shard that names another checkpoint first,
/// the seeded capture's rows and its cut record stand under the second cut: the row of the load that refused on the
/// flipped removal block names that cut, and the history passes with the three members excused. With the row's cut
/// rewritten to the first cut, which the load did not activate, the history fails "a retained entry outside every
/// damage set was lost on host loss".
///
/// The note holds the blocks the load read twice below their suffix's certified end. Over an uncertified suffix, whose
/// block the load read, it holds the earlier suffix's certified block alone. A certified block that the device
/// delivered to no read is none of them, and neither is one below the record's cut, though the device delivered a
/// read of its unit.
#[test]
fn a_refused_load_names_a_block_only_where_its_report_its_reads_and_a_recorded_fault_agree() {
    let region = region();
    let (removal, replacement) = (block_unit(2 * region - 1), block_unit(region));
    let (mut landed, _) = suffixed(1, Suffix::Landed, Chain::Short);
    landed.corrupt(replacement);
    landed.corrupt(removal);
    let noted = serve_taken(&mut landed, c_host(), |_, serving, outcome| {
        assert_eq!(
            outcome,
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite)
        );
        let (from, suffixes) = serving.journal;
        let mut earlier = suffixes.as_slice()[0];
        (earlier.certified, earlier.end) = (region + 2, region + 2);
        let longer = Ancestry::new(&[earlier]).expect("one suffix");
        [(from, longer), (region + 1, suffixes)].map(|journal| {
            serving.journal = journal;
            Load::noted(serving, Some(CUT), (0, &[]), true).journal
        })
    });
    assert_eq!(landed.loads[0].journal, [replacement]);
    let [unread, below] = noted;
    assert_eq!(unread, [replacement], "a certified block no read delivered");
    assert_eq!(below, [0; 0], "a certified block below the cut");

    let (mut both, _) = suffixed(1, Suffix::Certified, Chain::Short);
    both.corrupt(replacement);
    both.corrupt(removal);
    let (tenure, (outcome, warm, held)) =
        serve_taken(&mut both, c_host(), |_, serving, outcome| {
            let warm = serving.owner.recovery_report().warm;
            (serving.tenure, (outcome, warm, serving.resident()))
        });
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    assert_eq!((outcome, warm.installed, warm.suffix_damage), (stale, 0, 2));
    assert_eq!(held, [], "the refused load left no entry resident");
    let mut rows = refusal_rows(&both);
    rows.sort_unstable_by_key(|(.., unit)| *unit);
    let mut expected = [replacement, removal].map(|unit| (tenure, CUT, unit));
    expected.sort_unstable_by_key(|(.., unit)| *unit);
    assert_eq!(rows, expected);
    let whole = account(both.judged());
    let counts = (whole.members, whole.served, whole.excused.len());
    assert_eq!(counts, (3, 0, 3));

    let (mut moved, _) = suffixed(1, Suffix::Certified, Chain::Short);
    let seeded = moved.checkpoint_named().expect("the seeded checkpoint");
    let other = NamedCheckpoint {
        capture: seeded.capture + 1,
        ..seeded
    };
    let second = CutId(CUT.0 + 1);
    *moved.named.borrow_mut() = vec![(other, CUT), (seeded, second)];
    moved.cuts = vec![(seeded, second)];
    for event in &mut moved.events {
        if let Event::Captured { cut, .. } | Event::Cut { cut } = event {
            *cut = second;
        }
    }
    moved.corrupt(removal);
    let ended = |_: &mut World, serving: &mut Serving<'_>, outcome| (serving.tenure, outcome);
    let (tenure, outcome) = serve_taken(&mut moved, c_host(), ended);
    assert_eq!(outcome, stale);
    assert_eq!(refusal_rows(&moved), [(tenure, second, removal)]);
    let whole = account(moved.judged());
    let counts = (whole.members, whole.served, whole.excused.len());
    assert_eq!(counts, (3, 0, 3));
    for event in &mut moved.events {
        if let Event::LoadRefused { cut, .. } = event {
            *cut = CUT;
        }
    }
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(violated(moved.judged()), (Obligation::Restart, lost));

    let (mut world, _) = suffixed(1, Suffix::Certified, Chain::Short);
    world.corrupt(removal);
    let outcome = serve_taken(&mut world, c_host(), |_, _, outcome| outcome);
    assert_eq!(outcome, stale);
    let load = world.loads[0].clone();
    assert_eq!(load.journal, [removal]);
    assert_eq!(load.refused_on(&world.events, stale), [removal]);
    let others = [
        MetadataOutcome::Open,
        MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
        MetadataOutcome::Unloadable(LoadRefusal::OtherEncoding),
    ];
    for outcome in others {
        let named = load.refused_on(&world.events, outcome);
        assert_eq!(named, [0; 0], "{outcome:?}");
    }
    type Edit = fn(&mut Load);
    let edits: [(&str, Edit); 11] = [
        ("an install", |load| load.report.warm.installed = 1),
        ("no damaged suffix", |load| {
            load.report.warm.suffix_damage = 0;
        }),
        ("an unread unit", |load| load.report.warm.unread_units = 1),
        ("a disputed unit", |load| {
            load.report.warm.disputed_units = 1;
        }),
        ("an unread LSN", |load| load.report.warm.suffix_unread = 1),
        ("a missed block", |load| load.report.warm.suffix_missed = 1),
        ("a disputed block", |load| {
            load.report.warm.disputed_blocks = 1;
        }),
        ("no whole capture", |load| load.complete = false),
        ("another cut", |load| load.cut = Some(CutId(CUT.0 + 1))),
        ("another layout", |load| load.slot = Err(OTHER_LAYOUT)),
        ("no unit of the checkpoint", |load| load.slot = Ok(0..0)),
    ];
    for (what, edit) in edits {
        let mut edited = load.clone();
        edit(&mut edited);
        let named = edited.refused_on(&world.events, stale);
        assert_eq!(named, [0; 0], "{what}");
    }

    let (tenure, cut) = (Tenure { g: 3, a: 8 }, CUT);
    let record = || Event::Cut { cut };
    let fault = |unit| Event::Damaged { unit };
    let activated = || Event::Activate {
        tenure,
        cut: Some(cut),
    };
    let restored_from = |cut| Event::Restore {
        n: 1,
        label: first(1),
        tenure,
        cut,
    };
    let restored = || restored_from(cut);
    let slot = row_unit(world.a.named, 0);
    let load = both.loads[0].clone();
    assert_eq!(load.journal, [replacement, removal]);
    // The rows ahead of the load's activation, the units of the load's lies and the units named.
    type Placed<'a> = (&'a str, Vec<Event>, &'a [u32], &'a [u32]);
    let placed: [Placed<'_>; 13] = [
        (
            "a fault between two restores",
            vec![record(), restored(), fault(removal), restored()],
            &[],
            &[],
        ),
        (
            "a fault between two records of the cut",
            vec![record(), fault(removal), record()],
            &[],
            &[],
        ),
        (
            "a fault behind a restore and ahead of a later record",
            vec![record(), restored(), fault(removal), record()],
            &[],
            &[],
        ),
        (
            "a fault ahead of a restore from another cut",
            vec![record(), fault(removal), restored_from(CutId(CUT.0 + 1))],
            &[],
            &[removal],
        ),
        (
            "a fault of a checkpoint unit",
            vec![record(), fault(slot)],
            &[],
            &[],
        ),
        (
            "a fault ahead of the cut record",
            vec![fault(removal), record()],
            &[],
            &[],
        ),
        (
            "an earlier load of the cut",
            vec![record(), fault(removal), activated()],
            &[],
            &[removal],
        ),
        (
            "an earlier load that restored from the cut",
            vec![record(), fault(removal), activated(), restored()],
            &[],
            &[],
        ),
        (
            "a fault behind an earlier restore",
            vec![record(), activated(), restored(), fault(removal)],
            &[],
            &[removal],
        ),
        (
            "the same with no cut record",
            vec![activated(), restored(), fault(removal)],
            &[],
            &[],
        ),
        (
            "a lie behind an earlier restore",
            vec![record(), activated(), restored()],
            &[removal],
            &[removal],
        ),
        (
            "a lie about one block and a fault of the other",
            vec![record(), fault(removal)],
            &[replacement],
            &[replacement, removal],
        ),
        (
            "a lie with no cut record",
            vec![activated(), restored()],
            &[removal],
            &[],
        ),
    ];
    for (what, rows, lies, named) in placed {
        let load = Load {
            at: rows.len(),
            lies: lies.to_vec(),
            ..load.clone()
        };
        assert_eq!(load.refused_on(&rows, stale), named, "{what}");
    }
}

#[test]
fn a_refused_load_is_unread_only_on_the_failed_units_it_needs_and_as_its_report_counts_them() {
    use crate::storage::device::DeviceStatus;
    use crate::storage::device::sim::Fault;
    let unreadable = MetadataOutcome::Unloadable(LoadRefusal::Unreadable);
    let error = DeviceStatus::Kernel(-5);
    let again = DeviceStatus::Nvme((2 << 9) | (0x81 << 1));
    let removal = block_unit(2 * region() - 1);
    let loaded =
        |suffix: Suffix, blocks: &[u32], status: DeviceStatus, [damaged, clipped]: [bool; 2]| {
            let (mut world, _) = suffixed(1, suffix, Chain::Short);
            let header = named_units(world.a.named, &crate::storage::warm_sim::layout());
            let victims = match blocks {
                [] if damaged => vec![header.expect("the slot's units").start],
                [] => vec![row_unit(world.a.named, 0)],
                blocks => blocks.to_vec(),
            };
            for victim in victims.iter().filter(|_| damaged) {
                world.corrupt(*victim);
            }
            let (taken, _) = world.takeover(c_host());
            let mut waiting = victims.clone();
            let round = |_: &mut World, serving: &mut Serving<'_>| {
                waiting.retain(|victim| {
                    let first = u64::from(*victim) * IO_UNIT as u64;
                    let events = serving.control.capture().events.into_iter();
                    let mut reads = events.filter_map(|event| match event {
                        Captured::Submitted {
                            token,
                            operation: Operation::Read,
                            device,
                            ..
                        } => (device.start() <= first && first < device.end()).then_some(token),
                        _ => None,
                    });
                    let read = reads.nth(usize::from(damaged));
                    if let Some(token) = read {
                        serving.control.fault(token, Fault::Status(status));
                    }
                    read.is_none()
                });
                if clipped && waiting.is_empty() {
                    serving.control.set_capture_bound(0);
                }
                serving.step();
            };
            let noted = |_: &mut World, serving: &mut Serving<'_>, outcome| {
                let note = |serving: &Serving<'_>| Load::noted(serving, Some(CUT), (0, &[]), true);
                let load = note(serving);
                if !blocks.is_empty() {
                    serving.journal.0 = 2 * region();
                    assert_eq!(note(serving).unread_on(unreadable), None, "below the cut");
                }
                (load, outcome)
            };
            let taken = taken.expect("the takeover");
            let (load, outcome) = serve_rounds(&mut world, taken, Source::Named, round, noted);
            assert!(
                waiting.is_empty(),
                "the device failed one read of each unit"
            );
            (load, outcome, world, victims)
        };

    let both = [block_unit(region()), removal];
    let arms: [(Suffix, &[u32]); 4] = [
        (Suffix::Certified, &[]),
        (Suffix::Certified, &[removal]),
        (Suffix::Landed, &[removal]),
        (Suffix::Certified, &both),
    ];
    for (suffix, blocks) in arms {
        let (load, outcome, mut world, victims) = loaded(suffix, blocks, error, [false; 2]);
        assert_eq!(outcome, unreadable);
        let entered = world.events.iter().find_map(|event| match event {
            Event::Unread { units, .. } => Some(units.clone()),
            _ => None,
        });
        assert_eq!(entered, Some(victims));
        assert_eq!(load.unread_on(unreadable), entered);
        assert_eq!(broken(&world), [""; 0]);
        world.loads[0].report.warm.failed_units = 1;
        assert_eq!(broken(&world), [FAILED_UNITS]);
        type Edit = fn(&mut Load);
        let edits: [(&str, Edit); 8] = [
            ("another first LSN", |load| {
                load.report.warm.first_unread_lsn = Some(0);
            }),
            ("no failed read and no count", |load| {
                let warm = &mut load.report.warm;
                (warm.unread_units, warm.suffix_unread, warm.suffix_missed) = (0, 0, 0);
                warm.first_unread_lsn = None;
                load.failed = Default::default();
            }),
            ("a unit more", |load| load.report.warm.unread_units += 1),
            ("an LSN more", |load| load.report.warm.suffix_unread += 1),
            ("a block more", |load| load.report.warm.suffix_missed += 1),
            ("no unit", |load| {
                let warm = &mut load.report.warm;
                (warm.unread_units, warm.suffix_unread, warm.suffix_missed) = (0, 0, 0);
            }),
            ("an install", |load| load.report.warm.installed = 1),
            ("no whole capture", |load| load.complete = false),
        ];
        for (what, edit) in edits {
            let mut edited = load.clone();
            edit(&mut edited);
            assert_eq!(edited.unread_on(unreadable), None, "{what}");
        }
        assert_eq!(load.unread_on(MetadataOutcome::Open), None);
    }

    let (mut load, ..) = loaded(Suffix::Certified, &both, error, [false; 2]);
    let warm = &mut load.report.warm;
    assert_eq!(warm.first_unread_lsn, Some(region()));
    warm.first_unread_lsn = Some(2 * region() - 1);
    assert_eq!(load.unread_on(unreadable), None, "the larger failed LSN");

    let (load, outcome, mut world, victims) = loaded(Suffix::Certified, &[], error, [true, false]);
    assert_eq!(outcome, unreadable);
    assert_eq!(load.unread_on(unreadable), Some(victims));
    assert_eq!(broken(&world), [""; 0], "a damaged header's second read");
    world.loads[0].report.warm.failed_units = 1;
    assert_eq!(broken(&world), [FAILED_UNITS]);

    let (load, outcome, world, _) = loaded(Suffix::Certified, &[], again, [false; 2]);
    assert_eq!(outcome, unreadable);
    assert_eq!(
        load.unread_on(unreadable),
        None,
        "a status the reader may read again"
    );
    let entered = |event: &Event| matches!(event, Event::Unread { .. });
    assert!(!world.events.iter().any(entered));

    let (load, outcome, world, _) = loaded(Suffix::Certified, &[], error, [false, true]);
    assert_eq!((outcome, load.unread_on(unreadable)), (unreadable, None));
    assert!(!world.events.iter().any(entered));
    assert_eq!(violated(world.judged_history()), LOST);
    let truncated = Verdict::Inconclusive(Inconclusive::Truncated);
    assert_eq!(world.judged().map(|_| ()), Err(truncated));
}

const LOST: (Obligation, &str) = (
    Obligation::Restart,
    "a retained entry outside every damage set was lost on host loss",
);

/// The units of the removal's and the replacement's certified blocks of a [`suffixed`] shard.
fn certified_units() -> (u32, u32) {
    (block_unit(2 * region() - 1), block_unit(region()))
}

/// A [`suffixed`] shard whose two suffixes are certified, behind `harm` and behind C's load of it, which refuses
/// `Unloadable(StaleWrite)`, with the ranges that C's device delivered whole reads of.
fn refused_load(harm: impl FnOnce(&mut World)) -> (World, Vec<Range<u64>>) {
    let (mut world, _) = suffixed(1, Suffix::Certified, Chain::Short);
    harm(&mut world);
    let read = serve_taken(&mut world, c_host(), |_, serving, outcome| {
        let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
        assert_eq!(outcome, stale);
        read_ranges(&crate::net::adapters::boundary(&serving.control.capture()))
    });
    (world, read)
}

fn row_units(world: &World) -> Vec<u32> {
    let rows = refusal_rows(world).into_iter();
    rows.map(|(.., unit)| unit).collect()
}

fn assert_each_member_excused(world: &World) {
    let whole = account(world.judged());
    let counts = (whole.members, whole.served, whole.excused.len());
    assert_eq!(counts, (3, 0, 3));
}

/// A load that read its damaged block once has confirmed no damage, so it gets no refusal row. The flipped removal
/// block of the history was read twice, and the history passes with each member excused. The note of a loader that reads
/// a block once holds the same report over the same capture short of the second read: no row names the block, and the
/// history fails "a retained entry outside every damage set was lost on host loss".
#[test]
fn a_load_that_read_its_damaged_block_once_gets_no_refusal_row() {
    let (removal, _) = certified_units();
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    let (mut world, _) = suffixed(1, Suffix::Certified, Chain::Short);
    world.corrupt(removal);
    let once = serve_taken(&mut world, c_host(), |world, serving, outcome| {
        assert_eq!(outcome, stale);
        let mut capture = serving.control.capture();
        let covered = |capture: &Capture| {
            let boundary = crate::net::adapters::boundary(capture);
            let read = read_ranges(&boundary);
            let covers = |of: &&Range<u64>| read_whole(std::slice::from_ref(of), removal);
            read.iter().filter(covers).count()
        };
        assert_eq!(
            covered(&capture),
            2,
            "the first read and the confirming one"
        );
        let second = (0..capture.events.len()).rev().find(|&at| {
            let mut short = capture.clone();
            let event = short.events.remove(at);
            matches!(event, Captured::Delivered { .. }) && covered(&short) == 1
        });
        capture
            .events
            .remove(second.expect("the confirming delivery"));
        let rows = (world.loads[0].at, &[][..]);
        Load::of_capture(serving, &capture, Some(CUT), (rows, true))
    });
    assert_eq!(row_units(&world), [removal]);
    assert_each_member_excused(&world);

    assert!(once.complete, "the capture holds every command");
    let (tenure, named) = (once.tenure, once.refused_on(&world.events, stale));
    world.loads[0] = once;
    (world.events).retain(|event| !matches!(event, Event::LoadRefused { .. }));
    let rows = named.into_iter().map(|unit| Event::LoadRefused {
        tenure,
        cut: CUT,
        unit,
    });
    world.events.extend(rows);
    assert_eq!(violated(world.judged()), LOST);
}

/// A fault that the injector undid explains no refusal. Two flips of the removal's block put its bytes back, so the
/// load reads the block once, and the replacement's block, flipped with no damage row, fails the load: no row names the
/// removal's block, and the history fails "a retained entry outside every damage set was lost on host loss". A third
/// flip damages the block again, its row names it, and the history passes with each member excused. A repair of the block
/// in the note of that load takes no row away: the world's image holds no journal block, so no such repair is one.
#[test]
fn a_block_that_the_injector_repaired_gets_no_refusal_row() {
    let (removal, replacement) = certified_units();
    let flipped = |flips: usize| {
        let harmed = refused_load(|world| {
            (0..flips).for_each(|_| world.corrupt(removal));
            world.flip(replacement);
        });
        harmed.0
    };
    let repaired = flipped(2);
    assert_eq!(row_units(&repaired), [0; 0]);
    assert_eq!(violated(repaired.judged()), LOST);
    let mut damaged = flipped(3);
    assert_eq!(row_units(&damaged), [removal]);
    assert_each_member_excused(&damaged);
    let load = &mut damaged.loads[0];
    load.repairs.push((removal, 3));
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    assert_eq!(load.refused_on(&damaged.events, stale), [removal]);
}

/// Where each data unit of the checkpoint failed, the load has no whole entry of the slot, and it installs nothing of
/// the suffixes beside them. The slot of this history has one data unit. Its refusal row names it, and the member that
/// the replacement's block holds is excused with the two on the slot. The same flip with no damage row leaves no row,
/// and the history fails "a retained entry outside every damage set was lost on host loss".
///
/// A repair that the note holds leaves the unit whole, so the unit gets no row, though a damage row names it, the load
/// read it twice and the report counts a failed unit: that is then the slot's first unit, which holds no entry.
#[test]
fn a_load_with_no_whole_data_unit_gets_a_refusal_row_for_each() {
    for recorded in [true, false] {
        let (mut world, _) = refused_load(|world| {
            let data = row_unit(world.a.named, 0);
            if recorded {
                world.corrupt(data);
            } else {
                world.flip(data);
            }
        });
        assert_eq!(world.a.named.units, 2, "one data unit behind the counts");
        let warm = world.loads[0].report.warm;
        assert_eq!((warm.suffix_damage, warm.failed_units), (0, 1));
        if recorded {
            let data = row_unit(world.a.named, 0);
            assert_eq!(row_units(&world), [data]);
            assert_each_member_excused(&world);
            let load = &mut world.loads[0];
            load.repairs.push((data, 1));
            let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
            assert_eq!(load.refused_on(&world.events, stale), [0; 0]);
        } else {
            assert_eq!(row_units(&world), [0; 0]);
            assert_eq!(violated(world.judged()), LOST);
        }
    }
}

/// A [`suffixed`] shard whose checkpoint has two data units, and those units.
fn two_data_units() -> (World, [u32; 2]) {
    let (world, _) = suffixed_of(50, 1, Suffix::Certified, Chain::Short);
    assert_eq!(world.a.named.units, 3, "two data units behind the counts");
    let first = row_unit(world.a.named, 0);
    (world, [first, first + 1])
}

/// `host`'s load of `world`, with the units of the refusal rows that `activate` wrote for it and the objects that its
/// index holds, read from its slots.
fn loaded(world: &mut World, host: Host) -> (MetadataOutcome, Vec<u32>, Vec<u8>) {
    let rows = row_units(world).len();
    let (outcome, held) = serve_taken(world, host, |world, serving, outcome| {
        let held = serving.resident().into_iter();
        let held = held.map(|(slot, _)| world.resident_object(serving, slot).n);
        let held: BTreeSet<u8> = held.collect();
        if outcome == MetadataOutcome::Open {
            serving.read_all(world);
        }
        (outcome, held.into_iter().collect())
    });
    (outcome, row_units(world).split_off(rows), held)
}

/// With both data units of the checkpoint bad, the load leaves out the one member that the suffix holds too. It gets a
/// row for each of the two, its index is empty, and the history passes with each member excused. So it does where a
/// certified block failed beside them and no damage row names it, since the two data units account for the refusal by
/// themselves. A fault of the slot's first unit, which holds no entry, stands for neither of them, and so does a read
/// of it, though the report counts two failed units; and a load of another checkpoint than the seeded one gets no such
/// row, since the harness knows no repair of its units. With one of the two sound
/// the load opens over the other, gets no row, and holds the member of the suffix and each of the sound unit.
#[test]
fn two_bad_data_units_get_a_row_each_and_one_gets_none() {
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    let (removal, _) = certified_units();
    for suffix_damage in [0, 1] {
        let (mut world, data) = two_data_units();
        data.into_iter().for_each(|unit| world.corrupt(unit));
        if suffix_damage > 0 {
            world.flip(removal);
        }
        assert_eq!(loaded(&mut world, c_host()), (stale, data.to_vec(), vec![]));
        let warm = world.loads[0].report.warm;
        assert_eq!((warm.suffix_damage, warm.failed_units), (suffix_damage, 2));
        let whole = account(world.judged());
        let counts = (whole.members, whole.served, whole.excused.len());
        assert_eq!(counts, (49, 0, 49));
        let header = data[0] - 1;
        for unit in data {
            let mut short = world.loads[0].clone();
            short.confirmed.push(header);
            let fault = |event: &Event| matches!(event, Event::Damaged { unit: of } if *of == unit);
            let at = world.events.iter().position(fault).expect("its fault");
            world.events[at] = Event::Damaged { unit: header };
            assert_eq!(short.refused_on(&world.events, stale), [0; 0]);
            world.events[at] = Event::Damaged { unit };
            assert_eq!(short.refused_on(&world.events, stale), data);
            short.confirmed.retain(|of| *of != unit);
            assert_eq!(short.refused_on(&world.events, stale), [0; 0]);
        }
        world.loads[0].seeded = false;
        assert_eq!(world.loads[0].refused_on(&world.events, stale), [0; 0]);
    }

    let (mut sound, data) = two_data_units();
    sound.corrupt(data[1]);
    let lost = sound.on_unit(data[1]);
    let (outcome, rows, held) = loaded(&mut sound, c_host());
    assert_eq!((outcome, rows), (MetadataOutcome::Open, vec![]));
    let kept: Vec<u8> = (1..=50).filter(|n| *n != 3 && !lost.contains(n)).collect();
    assert!(kept.contains(&2) && !lost.is_empty());
    assert_eq!(held, kept);
    assert_eq!(account(sound.judged()).excused.len(), lost.len());
}

/// A restore shows its own data unit whole and no other. C's load fails the first data unit and restores from the
/// second. The second fails behind C, and D refuses the cut: the first unit's fault stands ahead of C's restores, none
/// of which read it, so D's load gets a row for each, and the history passes.
#[test]
fn a_restore_from_one_data_unit_leaves_the_fault_of_the_other_standing() {
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    let (mut world, data) = two_data_units();
    world.corrupt(data[0]);
    let lost = world.on_unit(data[0]).len();
    let (outcome, rows, _) = loaded(&mut world, c_host());
    assert_eq!((outcome, rows), (MetadataOutcome::Open, vec![]));
    world.designate_fresh();
    world.corrupt(data[1]);
    assert_eq!(loaded(&mut world, d_host()), (stale, data.to_vec(), vec![]));
    let accounts = world.judged().expect("each loss has its cause");
    let counts = accounts.iter().map(|of| (of.members, of.excused.len()));
    assert_eq!(counts.collect::<Vec<_>>(), [(49, lost - 2), (49, 49)]);
}

/// A clipped device trace is no witness of a refused load's reads, so the load gets no refusal row, and the loss that
/// its history then reads has no ground: [`World::judged`] answers `Truncated`, and so it does for a load that held on an
/// unread block. The loss stays a loss, by the verdict of the history's own rows, where no fault is recorded ahead of
/// the load, where a live miss of an object that the world does not list shows the tenure in use, where a cold start
/// behind the load fails by another rule, and where the load ended on a limit, for which no row is written. The loss
/// beside a load that opened over a unit flipped with no damage row stays one as well.
#[test]
fn a_loss_beside_a_refused_load_with_a_clipped_trace_is_inconclusive() {
    let refused_with = |harm: fn(&mut World), behind: fn(Tenure) -> Option<Event>| {
        let (mut world, _) = refused_load(|world| {
            harm(world);
            world.capture_bound = Some(0);
        });
        let tenure = world.loads[0].tenure;
        world.events.extend(behind(tenure));
        world
    };
    let recorded = |world: &mut World| world.corrupt(certified_units().0);
    let unrecorded = |world: &mut World| world.flip(certified_units().0);
    let used = |tenure| {
        Some(Event::Read {
            n: 200,
            tenure,
            high_water: Some(tenure),
            answer: Answer::Missing,
        })
    };
    let cold = |tenure: Tenure| {
        let tenure = Tenure {
            a: tenure.a + 1,
            ..tenure
        };
        Some(Event::Activate { tenure, cut: None })
    };
    for world in [
        refused_with(unrecorded, |_| None),
        refused_with(recorded, used),
        refused_with(recorded, cold),
    ] {
        let first = world.judged_history();
        assert_eq!(violated(first.clone()), LOST);
        assert_eq!(world.judged(), first);
    }
    let ends = [
        (LoadRefusal::StaleWrite, true),
        (LoadRefusal::Unreadable, true),
        (LoadRefusal::Limits, false),
    ];
    for (refusal, answered) in ends {
        let mut world = refused_with(recorded, |_| None);
        world.loads[0].outcome = MetadataOutcome::Unloadable(refusal);
        let first = world.judged_history();
        assert_eq!(violated(first.clone()), LOST);
        let clipped = Err(Verdict::Inconclusive(Inconclusive::Truncated));
        let verdict = if answered { clipped } else { first };
        assert_eq!(world.judged(), verdict, "{refusal:?}");
    }

    let mut open = World::new(50, false);
    open.flip(row_unit(open.a.named, 0));
    open.capture_bound = Some(0);
    let outcome = serve_taken(&mut open, c_host(), |_, _, outcome| outcome);
    assert_eq!(outcome, MetadataOutcome::Open);
    assert_eq!(violated(open.judged()), LOST);
}

/// A clipped trace answers for the loss of its own load alone. C's load opens under a whole trace, and D's refuses the
/// cut on recorded damage under a clipped one, so D's loss is no verdict. With C's restore and hit of object 1 taken out
/// of the history, C has lost an object that no fault touched, and the history fails by that object's capture.
#[test]
fn a_clipped_trace_leaves_the_loss_of_another_load_standing() {
    let (removal, _) = certified_units();
    for lost in [false, true] {
        let (mut world, _) = suffixed(1, Suffix::Certified, Chain::Short);
        let (outcome, ..) = loaded(&mut world, c_host());
        assert_eq!(outcome, MetadataOutcome::Open);
        world.designate_fresh();
        world.corrupt(removal);
        world.capture_bound = Some(0);
        let (outcome, rows, _) = loaded(&mut world, d_host());
        let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
        assert_eq!((outcome, rows), (stale, vec![]));
        if lost {
            (world.events).retain(|event| !matches!(event, Event::Restore { n: 1, .. }));
            for event in &mut world.events {
                if let Event::Read { n: 1, answer, .. } = event {
                    *answer = Answer::Missing;
                }
            }
            let first = world.judged_history();
            assert_eq!(violated(first.clone()), LOST);
            assert_eq!(world.judged(), first);
        } else {
            let clipped = Verdict::Inconclusive(Inconclusive::Truncated);
            assert_eq!(world.judged().map(|_| ()), Err(clipped));
        }
    }
}

/// A load with no noted lie asks nothing of the rows behind its activation. With the cut taken out of its `Activate`
/// row, its restores name a checkpoint that no store named, and the history fails by that rule, ahead of every check of
/// the note.
#[test]
fn a_load_with_no_lie_leaves_an_edited_activation_to_the_history() {
    let mut world = World::new(2, false);
    let (outcome, ..) = loaded(&mut world, c_host());
    assert_eq!(outcome, MetadataOutcome::Open);
    for event in &mut world.events {
        if let Event::Activate { cut, .. } = event {
            *cut = None;
        }
    }
    let rule = "a recorded restore from a checkpoint the store did not name";
    assert_eq!(violated(world.judged()), (Obligation::History, rule));
}

/// A load that read under another layout than the note's, or whose suffix runs past the region, gets no refusal row:
/// the history of each fails the retention rule by its rows alone, though the load read the damaged replacement block
/// of a [`suffixed`] shard and a damage row names it.
///
/// In the first and the third the fixture's layout becomes another one behind the attach, under which the removal's
/// LSN has the unit of the replacement's block, so a note that placed blocks by it would hold that unit under a wrong
/// LSN: the note holds none. In the second and the third A's certified suffix ends one block past the region from its
/// start, and the load ends `Unloadable(Unreadable)`: the second's note holds each LSN of the region whose block the
/// load read twice, and not the one behind it, which has the unit of the suffix's first block.
#[test]
fn a_load_of_another_layout_or_of_an_overlong_suffix_gets_no_refusal_row() {
    use crate::storage::warm_sim::{regioned, shard_store_with};
    let lost = (
        Obligation::Restart,
        "a retained entry outside every damage set was lost on host loss",
    );
    let region = region();
    let (removal, replacement) = certified_units();
    for (other, overlong) in [(true, false), (false, true), (true, true)] {
        let name = format!("another layout {other}, an overlong suffix {overlong}");
        let (mut world, _) = suffixed(1, Suffix::Certified, Chain::Short);
        world.corrupt(replacement);
        world.corrupt(removal);
        let record = restart_tests::shard_now(&world.records);
        let mut suffixes = record.ancestry.as_slice().to_vec();
        let own = suffixes.last_mut().expect("A's suffix");
        let within = own.start..own.start + region;
        if overlong {
            (own.certified, own.end) = (within.end + 1, within.end + 1);
            let journal = (record.cut, &suffixes[..]);
            world.records = shard_store_with(world.a.named, false, record.attempts, journal);
            fence_page_zero(&world.records);
        }
        // The load reads the two flipped blocks twice and each other one once.
        let read = [region].into_iter().chain(within).map(block_unit);
        let read = read.filter(|unit| [removal, replacement].contains(unit));
        let read: Vec<u32> = read.collect();
        assert_eq!(read, [replacement, removal, replacement]);
        let (taken, _) = world.takeover(c_host());
        let taken = taken.expect("the takeover");
        let mut changed = None;
        let round = |_: &mut World, serving: &mut Serving<'_>| {
            if other && changed.is_none() {
                changed = Some(regioned(2 * region - 1));
                assert_eq!(block_unit(2 * region - 1), replacement, "{name}");
            }
            serving.step();
        };
        let ended = |_: &mut World, serving: &mut Serving<'_>, outcome| {
            let capture = crate::net::adapters::boundary(&serving.control.capture());
            let delivered = read_whole(&read_ranges(&capture), replacement);
            assert!(delivered, "{name}: the replacement's block was read");
            outcome
        };
        let outcome = serve_rounds(&mut world, taken, Source::Named, round, ended);
        drop(changed);
        let refusal = match overlong {
            true => LoadRefusal::Unreadable,
            false => LoadRefusal::StaleWrite,
        };
        assert_eq!(outcome, MetadataOutcome::Unloadable(refusal), "{name}");
        let load = &world.loads[0];
        if other {
            assert_eq!(load.slot, Err(OTHER_LAYOUT), "{name}");
            assert_eq!(load.journal, [0; 0], "{name}");
        } else {
            assert_eq!(load.journal, read, "{name}");
        }
        assert_eq!(refusal_rows(&world), [], "{name}");
        assert_eq!(violated(world.judged_group(&[1, 4])), lost, "{name}");
    }
}

/// A leg judges no load whose rows give it no ground, and the judgment stops on a note it cannot judge, on the
/// history of the lost arm with both figures of the report raised by one, which breaks both legs: `judge` names
/// the installed leg, the first, at the load's `Activate` row, and names it at the row's new index when an
/// unrelated row ahead of it moved it. A whole-volume damage row in the place of the unit's damage row leaves the
/// failed-units leg unjudged, and the installed leg still fails.
///
/// The judgment stops with the sentence that names what the note lacks: a note that names no unit of its
/// checkpoint, through `judge` and through `World::judged`, behind the installed leg, which still fails a raised
/// install count of that note; another cut's record in the place of the record of the
/// load's cut, with or without a record of the load's cut behind the activation; and an `Activate` row rewritten
/// to name another cut or another tenure, which leaves the note no row. With a second record of the load's cut
/// ahead of the first, the damage row stands behind both and still counts: the true report passes, and a report
/// of one failed unit more or of none fails by the failed-units leg.
#[test]
fn a_leg_judges_no_load_whose_rows_give_it_no_ground() {
    let (mut world, ..) = lost_row_unit(None);
    world.loads[0].report.warm.installed += 1;
    world.loads[0].report.warm.failed_units += 1;
    assert_eq!(broken(&world), [INSTALLED, FAILED_UNITS], "both figures");
    let row = |world: &World, of: fn(&Event) -> bool| {
        let at = world.events.iter().position(of);
        at.expect("a row of the kind")
    };
    let activation = row(&world, |event| matches!(event, Event::Activate { .. }));
    let first_leg = |at: usize| {
        Err(Verdict::Violation(Violation {
            obligation: Obligation::Restart,
            op: OpId(at as u32),
            rule: rule!(INSTALLED),
        }))
    };
    assert_eq!(judge(&world.events, &world.loads), first_leg(activation));
    let other = CutId(CUT.0 + 1);
    world.events.insert(0, Event::Cut { cut: other });
    assert_eq!(broken(&world), [INSTALLED, FAILED_UNITS], "a moved row");
    let moved = first_leg(activation + 1);
    assert_eq!(judge(&world.events, &world.loads), moved, "a moved row");
    world.events.remove(0);
    let damage = row(&world, |event| matches!(event, Event::Damaged { .. }));
    let unit = std::mem::replace(&mut world.events[damage], Event::VolumeLost);
    assert_eq!(broken(&world), [INSTALLED], "a whole-volume damage row");
    world.events[damage] = unit;

    let stopped = |world: &World, lack: &str, name: &str| {
        let stop = refusal(|| {
            let _ = judge(&world.events, &world.loads);
        });
        assert!(stop.starts_with(lack), "{name}: {stop}");
    };
    let slot = std::mem::replace(&mut world.loads[0].slot, Err(NO_UNITS));
    let ahead = first_leg(activation);
    assert_eq!(
        judge(&world.events, &world.loads),
        ahead,
        "the installed leg ahead of a stop"
    );
    world.loads[0].report.warm.installed -= 1;
    stopped(&world, NO_UNITS, "no unit of the checkpoint");
    let whole = refusal(|| {
        let _ = world.judged();
    });
    assert!(whole.starts_with(NO_UNITS), "World::judged: {whole}");
    world.loads[0].slot = slot;
    let record = row(&world, |event| matches!(event, Event::Cut { .. }));
    let cut = std::mem::replace(&mut world.events[record], Event::Cut { cut: other });
    stopped(&world, NO_RECORD, "no record of the load's cut");
    world.events.push(Event::Cut { cut: CUT });
    stopped(&world, NO_RECORD, "a record behind the activation");
    world.events.pop();
    world.events[record] = cut;
    assert_eq!(broken(&world), [FAILED_UNITS], "the rows again");
    world.events.insert(0, Event::Cut { cut: CUT });
    assert_eq!(broken(&world), [FAILED_UNITS], "a second record");
    // The damage row stands behind both records, where every reading of them opens the window: it still counts.
    let raised = world.loads[0].report.warm.failed_units;
    world.loads[0].report.warm.failed_units = raised - 1;
    assert_eq!(broken(&world), [""; 0], "a second record: the true report");
    world.loads[0].report.warm.failed_units = 0;
    let none = "a second record: no failed unit";
    assert_eq!(broken(&world), [FAILED_UNITS], "{none}");
    world.loads[0].report.warm.failed_units = raised;
    world.events.insert(1, Event::VolumeLost);
    stopped(&world, NO_RECORD, "a whole-volume row between two records");
    world.events.drain(..2);
    let tenure = world.loads[0].tenure;
    let rewritten = [(tenure, Some(other)), (Tenure { g: 3, a: 14 }, Some(CUT))];
    for (tenure, cut) in rewritten {
        world.events[activation] = Event::Activate { tenure, cut };
        stopped(&world, NO_ROW, &format!("{tenure:?} of {cut:?}"));
    }
}

/// `judge` judges each noted load and names the first one that fails a leg by the index of its `Activate` row,
/// the installed leg of every load ahead of the failed-units leg of any, over rows
/// built by hand: two tenures that each activate the cut and restore one entry. A report of one install for each
/// passes; two installs in the second load's report fail at its row; two in both fail at the first load's row; and
/// one failed unit in the first load's report, with no damage row, fails at that load's row by the failed-units
/// leg where the second load's installs match, and behind the second load's installs where they do not. With
/// both loads' installs matching, one failed unit in the second load's report alone fails at the second load's
/// row by the failed-units leg. With the second load's `Activate` row taken out of the rows, the judgment stops
/// for want of that note's one row, ahead of the first load's installed count, which is one too many. A note
/// whose `Activate` row stands off the noted index is judged where the row stands. With two rows of its tenure
/// and cut, one of them at the noted index or neither, and with no row of its tenure, the judgment stops for want
/// of the note's one row. A
/// load that names no cut is left unjudged whatever its report counts.
#[test]
fn the_judge_names_the_first_failing_load_by_its_activation_row() {
    let [earlier, later] = [10, 12].map(|a| Tenure { g: 3, a });
    let cut = Some(CUT);
    let activate = |tenure| Event::Activate { tenure, cut };
    let restore = |tenure| Event::Restore {
        n: 1,
        label: first(1),
        tenure,
        cut: CUT,
    };
    let events = [
        Event::Cut { cut: CUT },
        activate(earlier),
        restore(earlier),
        activate(later),
        restore(later),
    ];
    let judged = |installed: [u64; 2]| {
        let mut loads = [note(earlier, 1), note(later, 3)];
        for (load, count) in loads.iter_mut().zip(installed) {
            load.report.warm.installed = count;
        }
        judge(&events, &loads)
    };
    let failed = |at, rule| {
        Err(Verdict::Violation(Violation {
            obligation: Obligation::Restart,
            op: OpId(at),
            rule,
        }))
    };
    assert_eq!(judged([1, 1]), Ok(()), "one restore for each install");
    assert_eq!(
        judged([1, 2]),
        failed(3, rule!(INSTALLED)),
        "the second load"
    );
    assert_eq!(
        judged([2, 2]),
        failed(1, rule!(INSTALLED)),
        "the first of two failing loads"
    );
    let mut loads = [note(earlier, 1), note(later, 3)];
    loads[0].report.warm.installed = 1;
    loads[0].report.warm.failed_units = 1;
    loads[1].report.warm.installed = 2;
    assert_eq!(
        judge(&events, &loads),
        failed(3, rule!(INSTALLED)),
        "the second load's installs ahead of the first load's failed units"
    );
    loads[1].report.warm.installed = 1;
    assert_eq!(
        judge(&events, &loads),
        failed(1, rule!(FAILED_UNITS)),
        "the first load's failed units behind the installs of both"
    );
    (
        loads[0].report.warm.failed_units,
        loads[1].report.warm.failed_units,
    ) = (0, 1);
    assert_eq!(
        judge(&events, &loads),
        failed(3, rule!(FAILED_UNITS)),
        "the second load's failed units alone"
    );
    // The later note alone lacks its one `Activate` row, and the earlier load counts one install too many.
    let unrowed = [
        Event::Cut { cut: CUT },
        activate(earlier),
        restore(earlier),
        restore(later),
    ];
    let mut loads = [note(earlier, 1), note(later, 3)];
    loads[0].report.warm.installed = 2;
    loads[1].report.warm.installed = 1;
    let stop = refusal(|| {
        let _ = judge(&unrowed, &loads);
    });
    let named = format!("{NO_ROW}: {later:?} of {CUT:?}");
    let ahead = "the later note's missing row ahead of the earlier load's installs";
    assert!(stop.starts_with(&named), "{ahead}: {stop}");
    let events = [Event::Cut { cut: CUT }, activate(earlier)];
    let off = |at| {
        let mut moved = note(earlier, at);
        moved.report.warm.installed = 5;
        [moved]
    };
    assert_eq!(
        judge(&events, &off(0)),
        failed(1, rule!(INSTALLED)),
        "a row off the noted index is judged where it stands"
    );
    let events = [
        Event::Cut { cut: CUT },
        activate(earlier),
        activate(earlier),
        activate(later),
    ];
    for (name, events, at) in [
        ("two rows, one at the noted index", &events[..], 2),
        ("two rows off the noted index", &events[..], 3),
        ("no row of the noted tenure", &events[3..], 0),
    ] {
        let stop = refusal(|| {
            let _ = judge(events, &off(at));
        });
        assert!(stop.starts_with(NO_ROW), "{name}: {stop}");
    }
    let events = [Event::Activate {
        tenure: earlier,
        cut: None,
    }];
    let mut cold = note(earlier, 0);
    (cold.cut, cold.report.warm.installed) = (None, 5);
    assert_eq!(judge(&events, &[cold]), Ok(()), "a load that names no cut");
}

/// The installed leg of every noted load is judged ahead of any stop of the failed-units leg, over rows built by
/// hand: two tenures that each activate the cut and restore one entry, behind a damage row on a unit of the
/// checkpoint. The failed-units leg stops on a note with one of six sentences ([`NO_UNITS`], [`OTHER_LAYOUT`],
/// [`PAST_UNITS`], [`NO_CAPTURE`], [`NO_RECORD`], [`NO_LIE_ROWS`]), and the case takes three of them. The
/// earlier load's installed count matches, and its failed-units leg stops by [`NO_UNITS`], [`NO_RECORD`] or
/// [`NO_LIE_ROWS`]: its note names no unit of its checkpoint, the rows hold no cut record ahead of the damage
/// row, or the note holds a lie whose damage row the rows lack. With one install too many in the later load's
/// report, `judge` returns the installed leg's rule at the later load's `Activate` row in each. With the later
/// load's count matching, the judgment stops with the sentence of the earlier load's lack. Each of these three
/// holds for an earlier load whose account the owner decided and for one it holds as undecided: the skip of an
/// undecided load falls behind every stop.
#[test]
fn the_installed_leg_of_every_load_is_judged_ahead_of_a_stop_of_the_failed_units_leg() {
    let [earlier, later] = [10, 12].map(|a| Tenure { g: 3, a });
    let cut = Some(CUT);
    let activate = |tenure| Event::Activate { tenure, cut };
    let restore = |tenure| Event::Restore {
        n: 1,
        label: first(1),
        tenure,
        cut: CUT,
    };
    let recorded = [
        Event::Cut { cut: CUT },
        Event::Damaged { unit: 10 },
        activate(earlier),
        restore(earlier),
        activate(later),
        restore(later),
    ];
    let unnamed: fn(&mut Load) = |load| load.slot = Err(NO_UNITS);
    let lied: fn(&mut Load) = |load| load.lies = vec![11];
    let whole: fn(&mut Load) = |_| {};
    let table = [
        (
            "no unit of the checkpoint",
            NO_UNITS,
            &recorded[..],
            unnamed,
        ),
        ("no cut record", NO_RECORD, &recorded[1..], whole),
        ("no damage row of the lie", NO_LIE_ROWS, &recorded[..], lied),
    ];
    for (name, lack, events, spoil) in table {
        for staged in [true, false] {
            let first_row = events.len() - 4;
            let mut loads = [note(earlier, first_row), note(later, first_row + 2)];
            spoil(&mut loads[0]);
            loads[0].staged = staged;
            loads[0].report.warm.installed = 1;
            loads[1].report.warm.installed = 2;
            let raised = Verdict::Violation(Violation {
                obligation: Obligation::Restart,
                op: OpId(first_row as u32 + 2),
                rule: rule!(INSTALLED),
            });
            let name = format!("{name}, decided {staged}");
            assert_eq!(judge(events, &loads), Err(raised), "{name}");
            loads[1].report.warm.installed = 1;
            let stop = refusal(|| {
                let _ = judge(events, &loads);
            });
            assert!(stop.starts_with(lack), "{name}: {stop}");
        }
    }
}

/// A second `Activate` row of a note's tenure and cut stops the judgment wherever it stands, on the lost arm of
/// the injected-damage history, whose true report passes `judge`. With a second such row behind every row, ahead
/// of every row or directly behind the load's own row, which keeps the noted index, the judgment stops with the
/// sentence that names the tenure and the cut, and it stops as well where the report counts one install too
/// many, so no figure passes or fails behind it. An `Activate` row of the tenure that names another cut and one
/// of another tenure that names the cut are rows of other loads, and the true report passes beside each.
#[test]
fn a_second_activate_row_of_a_notes_tenure_and_cut_stops_the_judgment() {
    let (mut world, ..) = lost_row_unit(None);
    let (tenure, at) = (world.loads[0].tenure, world.loads[0].at);
    let activation = |tenure, cut| Event::Activate {
        tenure,
        cut: Some(cut),
    };
    let own = matches!(
        world.events[at],
        Event::Activate { tenure: of, cut } if (of, cut) == (tenure, Some(CUT))
    );
    assert!(own, "the load's row stands at the noted index");
    assert_eq!(judge(&world.events, &world.loads), Ok(()), "one row");
    let named = format!("{NO_ROW}: {tenure:?} of {CUT:?}");
    let places = [
        ("behind every row", world.events.len()),
        ("ahead of every row", 0),
        ("directly behind the load's row", at + 1),
    ];
    for (name, place) in places {
        world.events.insert(place, activation(tenure, CUT));
        for raised in [0, 1] {
            world.loads[0].report.warm.installed += raised;
            let stop = refusal(|| {
                let _ = judge(&world.events, &world.loads);
            });
            assert!(stop.starts_with(&named), "{name}, {raised}: {stop}");
            world.loads[0].report.warm.installed -= raised;
        }
        world.events.remove(place);
    }
    let others = [
        ("another cut", activation(tenure, CutId(CUT.0 + 1))),
        ("another tenure", activation(Tenure { g: 3, a: 14 }, CUT)),
    ];
    for (name, row) in others {
        world.events.push(row);
        let beside = judge(&world.events, &world.loads);
        assert_eq!(beside, Ok(()), "a row of {name}");
        world.events.pop();
    }
}

/// A history that the ownership monitor fails returns the monitor's verdict ahead of a broken leg, on the control
/// of the deposed fill with no fence: the legs pass the true reports and alone fail C's load, whose report is
/// raised by one install, at C's `Activate` row, and `World::judged` returns the monitor's rule.
#[test]
fn a_history_the_ownership_monitor_fails_returns_its_verdict_ahead_of_a_broken_leg() {
    let (mut world, ..) = deposed_fill(false, false);
    let units = Ok(9..11);
    assert_eq!(world.loads[0].slot, units, "a checkpoint of four entries");
    assert_eq!(
        judge(&world.events, &world.loads),
        Ok(()),
        "the true reports"
    );
    world.loads[0].report.warm.installed += 1;
    let activated = |event: &Event| matches!(event, Event::Activate { .. });
    let at = world.events.iter().position(activated).expect("C's row");
    let legs = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule: rule!(INSTALLED),
    });
    assert_eq!(judge(&world.events, &world.loads), Err(legs), "C's load");
    let fence =
        "a deposed tenure's medium command, accepted after its successor's fence, succeeded";
    assert_eq!(violated(world.judged()), (Obligation::Restart, fence));
}

/// The failed-units leg counts the units of the checkpoint that the load's damage rows name, and stops counting a
/// unit by the leg's own test for a restore that must have read it, over rows built by hand. The checkpoint names
/// the device units 9 to 11. The load's cut captured object 1's first label on unit 10 and its second label on
/// unit 11, a second cut captured the first label on unit 11, and a third captured it on unit 10. Each row of the
/// table gives the rows ahead of the cut record, between it and the `Activate` row, and behind that row; the
/// `Captured` rows stand ahead of them all, so the first of the rows between stands directly behind the cut record.
///
/// A damage row counts where it stands between the cut record and the `Activate` row and names a unit of the
/// checkpoint, once for each unit, whether or not the load's cut captured an entry on it, as it captured none on
/// the checkpoint's first unit; a whole-volume row outside those rows changes nothing.
/// A restore shows the unit read whole when it is a restore of object 1's first label from the load's own cut,
/// which captured it on the unit and on no other, behind the unit's last damage row and either ahead of the
/// activation or in the load's tenure. A restore from another cut shows nothing, also where that cut captured the
/// entry on the unit, as the third did and as a fourth does between two activations. A `Captured` row behind the
/// activation shows nothing. Where the load's cut captured the entry on a second unit as well, a restore shows
/// neither unit whole. A second unit's `Captured` row counts so ahead of the restoring tenure's activation, behind
/// another tenure's activation too, and it counts for nothing behind the restoring tenure's: that is the bound.
/// The first damage rows behind the `Activate` row
/// are the load's where they are the damage rows of the noted lies, as many as the note counts and in its order,
/// with a row of another kind passed over;
/// where they are other damage rows, the judgment stops for want of them. A whole-volume row is a damage row
/// there: in a lie's place it stops the judgment, and behind the matched lie rows it changes nothing. The lie rows
/// are asked for ahead of the look at the window, so a note whose lie row is missing stops the judgment where a
/// whole-volume row in the window would leave the leg unjudged, and with the lie row found that row leaves it
/// unjudged. The rows the lie rows are looked for in end at an `Activate`, `Restore` or `Read` row of any tenure
/// and at a row the load's tenure wrote behind its load, its own `LoadRefused` or `Dropped` row or a `Publish` or
/// `Invalidate` row tagged with it: with the lie row taken out, a later damage row of the lied unit behind such a row
/// stops the judgment. The same rows of another tenure and an untagged row are passed over.
///
/// A noted repair shows the unit whole where the history's next row at the repair stands behind the unit's last
/// damage row, with or without an entry on the unit. A repair ahead of the damage row, one ahead of the unit's
/// second damage row and one of another unit show nothing, and a unit the load was lied to about counts behind
/// a repair. A repair counts by the checkpoint the load read and not by the number of its cut: it shows the unit
/// whole to a load of the checkpoint the capturing tenure wrote under another cut's number, and nothing to a load
/// of another checkpoint, under another cut's number or under the seeded cut's.
///
/// A unit the load was lied to about counts ahead of the restore test as well. Where the load's own restore,
/// behind the lie row, names an entry that its cut captured on the lied unit, alone or on a second row unit as
/// well, the true report of one failed unit passes and a report of none fails by the leg.
#[test]
fn a_damaged_unit_stops_counting_only_behind_a_restore_that_read_it_whole() {
    let [earliest, earlier, tenure, later] = [8, 10, 12, 14].map(|a| Tenure { g: 3, a });
    let (unit, elsewhere) = (10, 11);
    let [other, third, fourth] = [1, 2, 3].map(|n| CutId(CUT.0 + n));
    let captured = |label, row, cut| Event::Captured {
        n: 1,
        label,
        units: (row, 40),
        cut,
        version: 0,
    };
    let restore = |n, label, tenure, cut| Event::Restore {
        n,
        label,
        tenure,
        cut,
    };
    let damaged = |unit| Event::Damaged { unit };
    // Each repair of `repairs` names its unit and the number of the rows between that stood at the repair; its
    // note holds the number of the unit's damage rows among the rows that stood then.
    let noted = |[before, ahead, behind]: [Vec<Event>; 3],
                 lies: &[u32],
                 repairs: &[(u32, usize)]| {
        let mut events = vec![
            captured(first(1), unit, CUT),
            captured(SECOND, elsewhere, CUT),
            captured(first(1), elsewhere, other),
            captured(first(1), unit, third),
        ];
        events.extend(before);
        events.push(Event::Cut { cut: CUT });
        let between = events.len();
        events.extend(ahead);
        let stood = |(unit, rows): &(u32, usize)| {
            let named = |event: &&Event| matches!(event, Event::Damaged { unit: of } if of == unit);
            (*unit, events[..between + rows].iter().filter(named).count())
        };
        let repairs: Vec<(u32, usize)> = repairs.iter().map(stood).collect();
        let load = Load {
            lies: lies.to_vec(),
            repairs,
            ..note(tenure, events.len())
        };
        events.push(Event::Activate {
            tenure,
            cut: Some(CUT),
        });
        events.extend(behind);
        let units = load.damaged_units(&events, (CUT, load.at));
        units.unwrap_or_else(|lack| panic!("{lack}"))
    };
    let counted = |rows: [Vec<Event>; 3], lies: &[u32]| noted(rows, lies, &[]);
    let behind = |units: &[u32]| {
        let rows = units.iter().map(|&unit| damaged(unit));
        [vec![], vec![], rows.collect()]
    };
    let lies = [
        ("the first of two rows", &[10, 12][..], &[10][..], 1),
        ("a first unit off the slot", &[12, 10][..], &[12][..], 0),
        ("two lie rows of three", &[10, 11, 9][..], &[10, 11][..], 2),
        ("three lie rows", &[10, 11, 9][..], &[10, 11, 9][..], 3),
        ("a lied unit of no entry", &[9][..], &[9][..], 1),
    ];
    for (name, rows, noted, units) in lies {
        assert_eq!(counted(behind(rows), noted), Some(units), "{name}");
    }
    let other_rows: [(&str, &[u32], &[u32]); 3] = [
        ("another unit's row behind the activation", &[10], &[11]),
        ("fewer rows than lies", &[10], &[10, 11]),
        ("the lie rows in another order", &[11, 10], &[10, 11]),
    ];
    for (name, rows, noted) in other_rows {
        let stop = refusal(|| {
            counted(behind(rows), noted);
        });
        assert!(stop.starts_with(NO_LIE_ROWS), "{name}: {stop}");
    }
    let passed_over = vec![Event::Cut { cut: other }, damaged(unit)];
    assert_eq!(
        counted([vec![], vec![], passed_over], &[unit]),
        Some(1),
        "a row of another kind ahead of the lie row"
    );
    let restored = vec![restore(1, SECOND, tenure, CUT), damaged(unit)];
    let stop = refusal(|| {
        counted([vec![], vec![], restored], &[unit]);
    });
    let behind_restores = "a damage row behind the tenure's restores";
    assert!(stop.starts_with(NO_LIE_ROWS), "{behind_restores}: {stop}");
    // A whole-volume row is a damage row to the matcher. In the lie's place it is not the lie's row, and with no
    // lie row the judgment stops though the whole-volume row in the window would leave the leg unjudged. Behind
    // the matched lie row it changes nothing, and with the lie row found the one in the window leaves the leg
    // unjudged.
    let lost = || Event::VolumeLost;
    // A row the tenure wrote behind its load ends the rows the lie rows are looked for in: its own `LoadRefused` or
    // `Dropped` row and a `Publish` or `Invalidate` row tagged with it. With the lie row taken out, a later damage
    // row of the lied unit behind such a row is not the lie's row. The same rows of another tenure, and an untagged
    // row, are rows of another kind and are passed over.
    let dropped = |tenure| Event::Dropped {
        tenure,
        cut: CUT,
        cause: LoadCause::Saved,
    };
    let published = |tenure| Event::Publish {
        n: 1,
        label: first(1),
        version: 0,
        tenure,
    };
    let invalidated = |tenure| Event::Invalidate {
        n: 1,
        covers: cover_of(interval()),
        tenure,
    };
    let refused = |tenure| Event::LoadRefused {
        tenure,
        cut: CUT,
        unit: 20,
    };
    let unmatched = [
        (
            "a damage row behind the tenure's own LoadRefused row",
            [vec![], vec![], vec![refused(tenure), damaged(unit)]],
        ),
        (
            "a whole-volume row in the lie's place",
            [vec![], vec![], vec![lost(), damaged(unit)]],
        ),
        (
            "a whole-volume row in the window and no lie row",
            [vec![], vec![lost()], vec![]],
        ),
        (
            "a damage row behind the tenure's own Dropped row",
            [vec![], vec![], vec![dropped(tenure), damaged(unit)]],
        ),
        (
            "a damage row behind a Publish row of the tenure",
            [vec![], vec![], vec![published(Some(tenure)), damaged(unit)]],
        ),
        (
            "a damage row behind an Invalidate row of the tenure",
            [
                vec![],
                vec![],
                vec![invalidated(Some(tenure)), damaged(unit)],
            ],
        ),
    ];
    for (name, rows) in unmatched {
        let stop = refusal(|| {
            counted(rows, &[unit]);
        });
        assert!(stop.starts_with(NO_LIE_ROWS), "{name}: {stop}");
    }
    let matched = [
        (
            "another tenure's LoadRefused row ahead of the lie row",
            [vec![], vec![], vec![refused(earlier), damaged(unit)]],
            Some(1),
        ),
        (
            "a whole-volume row behind the lie row",
            [vec![], vec![], vec![damaged(unit), lost()]],
            Some(1),
        ),
        (
            "a whole-volume row in the window and the lie row",
            [vec![], vec![lost()], vec![damaged(unit)]],
            None,
        ),
        (
            "another tenure's Dropped row ahead of the lie row",
            [vec![], vec![], vec![dropped(earlier), damaged(unit)]],
            Some(1),
        ),
        (
            "another tenure's Publish row ahead of the lie row",
            [
                vec![],
                vec![],
                vec![published(Some(earlier)), damaged(unit)],
            ],
            Some(1),
        ),
        (
            "an untagged Invalidate row ahead of the lie row",
            [vec![], vec![], vec![invalidated(None), damaged(unit)]],
            Some(1),
        ),
    ];
    for (name, rows, units) in matched {
        assert_eq!(counted(rows, &[unit]), units, "{name}");
    }
    let first_unit = [vec![], vec![damaged(9), damaged(unit)], vec![]];
    assert_eq!(
        counted(first_unit, &[]),
        Some(2),
        "the checkpoint's first unit holds no entry"
    );
    let elsewhere_cut = [vec![captured(SECOND, 9, other)], vec![damaged(9)], vec![]];
    assert_eq!(
        counted(elsewhere_cut, &[]),
        Some(1),
        "an entry of another cut alone on the unit"
    );
    let captured_later = [vec![], vec![damaged(9)], vec![captured(SECOND, 9, CUT)]];
    assert_eq!(
        counted(captured_later, &[]),
        Some(1),
        "an entry the load's cut captured behind the activation"
    );
    let hit = || vec![damaged(unit)];
    let twice = || vec![damaged(unit), damaged(unit)];
    let (none, lied): (&[u32], &[u32]) = (&[], &[unit]);
    let repairs = [
        ("a repair behind the damage row", hit(), none, (unit, 1), 0),
        (
            "a repair ahead of the damage row",
            hit(),
            none,
            (unit, 0),
            1,
        ),
        ("a repair of another unit", hit(), none, (elsewhere, 1), 1),
        ("a first unit repaired", vec![damaged(9)], none, (9, 1), 0),
        ("a unit damaged again", twice(), none, (unit, 1), 1),
        ("a repair behind both rows", twice(), none, (unit, 2), 0),
        ("a lie about a repaired unit", hit(), lied, (unit, 1), 1),
    ];
    for (name, ahead, lies, repair, units) in repairs {
        let lie_rows = lies.iter().map(|&unit| damaged(unit)).collect();
        let rows = [vec![], ahead, lie_rows];
        assert_eq!(noted(rows, lies, &[repair]), Some(units), "{name}");
    }
    // A repair counts by the checkpoint the load read, which the note holds, and not by the number of its cut.
    let sources = [
        (
            "another checkpoint under another cut's number",
            other,
            false,
            1,
        ),
        (
            "another checkpoint under the seeded cut's number",
            CUT,
            false,
            1,
        ),
        (
            "the seeded checkpoint under another cut's number",
            other,
            true,
            0,
        ),
    ];
    for (name, cut, seeded, units) in sources {
        let rows = [
            Event::Cut { cut },
            damaged(unit),
            Event::Activate {
                tenure,
                cut: Some(cut),
            },
        ];
        let load = Load {
            cut: Some(cut),
            repairs: vec![(unit, 1)],
            seeded,
            ..note(tenure, 2)
        };
        let counted = load.damaged_units(&rows, (cut, 2));
        assert_eq!(counted, Ok(Some(units)), "a repair under a load of {name}");
    }
    // A unit the load was lied to about counts ahead of the restore test: the load's own restore, behind the lie
    // row, names an entry its cut captured on the lied unit, alone or on another unit as well.
    let lied_rows = |twice: bool| {
        let mut events = vec![captured(first(1), unit, CUT)];
        events.extend(twice.then(|| captured(first(1), elsewhere, CUT)));
        events.push(Event::Cut { cut: CUT });
        events.push(Event::Activate {
            tenure,
            cut: Some(CUT),
        });
        events.extend([damaged(unit), restore(1, first(1), tenure, CUT)]);
        events
    };
    let restored_entry = [
        ("an entry on the lied unit, restored", false),
        ("an entry on the lied unit and on another, restored", true),
    ];
    for (name, twice) in restored_entry {
        let events = lied_rows(twice);
        let mut load = Load {
            lies: vec![unit],
            ..note(tenure, events.len() - 3)
        };
        let legs = |load: &Load| {
            let judged = load.broken(&events).expect("a judged load");
            (judged.1, judged.2)
        };
        (load.report.warm.installed, load.report.warm.failed_units) = (1, 1);
        assert_eq!(legs(&load), (false, Ok(false)), "{name}: the true report");
        load.report.warm.failed_units = 0;
        assert_eq!(legs(&load), (false, Ok(true)), "{name}: one unit fewer");
    }
    let whole = || restore(1, first(1), earlier, CUT);
    let own = |label, cut| vec![restore(1, label, tenure, cut)];
    let table = [
        ("no restore", [vec![], hit(), vec![]], 1),
        ("ahead of the cut record", [hit(), vec![], vec![]], 0),
        ("behind the activation", [vec![], vec![], hit()], 0),
        (
            "a whole-volume row ahead of the cut record",
            [vec![Event::VolumeLost], hit(), vec![]],
            1,
        ),
        (
            "a whole-volume row behind the activation",
            [vec![], hit(), vec![Event::VolumeLost]],
            1,
        ),
        (
            "a unit outside the checkpoint",
            [vec![], vec![damaged(12)], vec![]],
            0,
        ),
        (
            "two damage rows of one unit",
            [vec![], vec![damaged(unit), damaged(unit)], vec![]],
            1,
        ),
        (
            "two damaged units",
            [vec![], vec![damaged(unit), damaged(elsewhere)], vec![]],
            2,
        ),
        (
            "the load's own restore",
            [vec![], hit(), own(first(1), CUT)],
            0,
        ),
        (
            "an earlier tenure's restore behind the damage row",
            [vec![], vec![damaged(unit), whole()], vec![]],
            0,
        ),
        (
            "a restore ahead of the damage row",
            [vec![], vec![whole(), damaged(unit)], vec![]],
            1,
        ),
        (
            "a restore ahead of the unit's second damage row",
            [vec![], vec![damaged(unit), whole(), damaged(unit)], vec![]],
            1,
        ),
        (
            "a restore between the damage rows of two units",
            [
                vec![],
                vec![damaged(unit), whole(), damaged(elsewhere)],
                vec![],
            ],
            1,
        ),
        (
            "an earlier tenure's restore behind the activation",
            [vec![], hit(), vec![whole()]],
            1,
        ),
        (
            "a later tenure's restore",
            [vec![], hit(), vec![restore(1, first(1), later, CUT)]],
            1,
        ),
        (
            "a restore of the label captured on another unit",
            [vec![], hit(), own(SECOND, CUT)],
            1,
        ),
        (
            "a restore from the cut that captured on another unit",
            [vec![], hit(), own(first(1), other)],
            1,
        ),
        (
            "an earlier tenure's restore from a third cut that captured on the unit as well",
            [
                vec![],
                vec![damaged(unit), restore(1, first(1), earlier, third)],
                vec![],
            ],
            1,
        ),
        (
            "an earlier tenure's restore from a cut captured between another activation and its own",
            [
                vec![],
                vec![
                    damaged(unit),
                    Event::Activate {
                        tenure: earliest,
                        cut: Some(fourth),
                    },
                    captured(first(1), unit, fourth),
                    Event::Activate {
                        tenure: earlier,
                        cut: Some(fourth),
                    },
                    restore(1, first(1), earlier, fourth),
                ],
                vec![],
            ],
            1,
        ),
        (
            "the load's own restore of an entry its cut captured on two units",
            [
                vec![captured(first(1), elsewhere, CUT)],
                hit(),
                own(first(1), CUT),
            ],
            1,
        ),
        (
            "a second unit captured between another activation and that of the tenure that restored",
            [
                vec![],
                vec![
                    damaged(unit),
                    Event::Activate {
                        tenure: earliest,
                        cut: Some(CUT),
                    },
                    captured(first(1), elsewhere, CUT),
                    Event::Activate {
                        tenure: earlier,
                        cut: Some(CUT),
                    },
                    whole(),
                ],
                vec![],
            ],
            1,
        ),
        (
            "a second unit captured behind the activation of the tenure that restored",
            [
                vec![],
                vec![
                    damaged(unit),
                    Event::Activate {
                        tenure: earlier,
                        cut: Some(CUT),
                    },
                    captured(first(1), elsewhere, CUT),
                    whole(),
                ],
                vec![],
            ],
            0,
        ),
        (
            "a second unit captured behind the load's own activation",
            [
                vec![],
                hit(),
                vec![
                    captured(first(1), elsewhere, CUT),
                    restore(1, first(1), tenure, CUT),
                ],
            ],
            0,
        ),
        (
            "a restore of an entry the load's cut captured on another unit",
            [vec![], vec![damaged(elsewhere)], own(first(1), other)],
            1,
        ),
        (
            "a captured row of the load's cut behind the activation",
            [
                vec![],
                vec![damaged(elsewhere)],
                vec![
                    restore(1, first(1), tenure, CUT),
                    captured(first(1), elsewhere, CUT),
                ],
            ],
            1,
        ),
        (
            "a restore from another cut, with the load's cut's captured row behind the activation",
            [
                vec![],
                vec![damaged(elsewhere)],
                vec![
                    restore(1, first(1), tenure, other),
                    captured(first(1), elsewhere, CUT),
                ],
            ],
            1,
        ),
        (
            "a captured row of the restore's cut behind the activation",
            [
                vec![],
                hit(),
                vec![
                    restore(1, first(1), tenure, fourth),
                    captured(first(1), unit, fourth),
                ],
            ],
            1,
        ),
        (
            "a captured row behind the activation of the earlier tenure that restored",
            [
                vec![],
                vec![
                    damaged(unit),
                    Event::Activate {
                        tenure: earlier,
                        cut: Some(fourth),
                    },
                    captured(first(1), unit, fourth),
                    restore(1, first(1), earlier, fourth),
                ],
                vec![],
            ],
            1,
        ),
        (
            "a unit below the checkpoint",
            [vec![], vec![damaged(8)], vec![]],
            0,
        ),
        (
            "a restore of another object under that label",
            [vec![], hit(), vec![restore(2, first(1), tenure, CUT)]],
            1,
        ),
    ];
    for (name, rows, units) in table {
        assert_eq!(counted(rows, &[]), Some(units), "{name}");
    }
}

/// A checkpoint names units of its own slot alone. Under the fixture's layout slot 0 starts at device unit 9 and
/// each further slot one slot's width on, and under a layout of wider slots each slot starts where that layout
/// places it. A checkpoint of one unit and one of a whole slot name their units; a checkpoint of no unit, one of
/// more units than a slot holds and one in a slot past the layout name no range, so the failed-units leg judges no
/// load against the units of a neighbouring slot.
///
/// A load read the units its checkpoint names under the layout of its warm read where that layout is the
/// fixture's, and none where its attach began no warm read. Under the wider layout, which is another than the
/// fixture's, a checkpoint of one unit, one of a whole slot and one of no unit each give the sentence of the other
/// layout, ahead of what the checkpoint names there.
///
/// A range of units is held by its exclusive end, and the last number a `u32` holds is the last such end. Under
/// a layout of one-unit slots, the checkpoint whose range ends there is the last that fits: it names its unit,
/// and a load of it is judged and passes. The checkpoint one slot on, whose one unit is the last a `u32` names
/// and whose range would end one past it, and the checkpoint a further slot on name no range, and the judgment
/// of a load of the first stops with the sentence that names the end.
#[test]
fn a_checkpoint_names_units_of_its_own_slot_alone() {
    let fixture = crate::storage::warm_sim::layout();
    let wider = Layout {
        slot_units: fixture.slot_units + 1,
        ..fixture
    };
    let named = |slot, units| NamedCheckpoint {
        slot,
        session: 1,
        capture: 1,
        units,
    };
    for layout in [fixture, wider] {
        let width = layout.slot_units;
        for slot in 0..layout.slots {
            let start = 9 + slot * width;
            let units = |units| named_units(named(slot, units), &layout);
            assert_eq!(units(1), Ok(start..start + 1), "slot {slot}");
            assert_eq!(units(width), Ok(start..start + width), "slot {slot}");
            assert_eq!(units(0), Err(NO_UNITS), "no unit in slot {slot}");
            assert_eq!(units(width + 1), Err(NO_UNITS), "past slot {slot}");
        }
        let past = named_units(named(layout.slots, 1), &layout);
        assert_eq!(past, Err(NO_UNITS), "a slot past the layout");
    }
    let read = |units, layout| read_units(named(0, units), layout);
    assert_eq!(read(1, Some(fixture)), Ok(9..10), "the fixture's layout");
    assert_eq!(read(1, None), Ok(0..0), "no warm read");
    for units in [1, wider.slot_units, 0] {
        let other = read(units, Some(wider));
        assert_eq!(other, Err(OTHER_LAYOUT), "the wider layout: {units}");
    }

    // Slot `s` of this layout is device unit 9 + s.
    let long = Layout {
        slots: u32::MAX,
        slot_units: 1,
        ..fixture
    };
    let last = u32::MAX - 10;
    let fits = named_units(named(last, 1), &long);
    assert_eq!(fits, Ok(u32::MAX - 1..u32::MAX), "the last range that fits");
    let ends_past = named_units(named(last + 1, 1), &long);
    assert_eq!(ends_past, Err(PAST_UNITS), "the first range that does not");
    let starts_past = named_units(named(last + 2, 1), &long);
    assert_eq!(starts_past, Err(PAST_UNITS), "a range that starts past");
    let tenure = Tenure { g: 3, a: 12 };
    let events = [
        Event::Cut { cut: CUT },
        Event::Activate {
            tenure,
            cut: Some(CUT),
        },
    ];
    let of = |slot| {
        [Load {
            slot,
            ..note(tenure, 1)
        }]
    };
    assert_eq!(
        judge(&events, &of(fits)),
        Ok(()),
        "the last range that fits"
    );
    let stop = refusal(|| {
        let _ = judge(&events, &of(ends_past));
    });
    assert!(stop.starts_with(PAST_UNITS), "{stop}");
}

/// A load that began no warm read read no unit of its checkpoint, so the failed-units leg holds its report to no
/// failed unit, on the row-unit arm over media of an earlier build's format: C's warm attach is refused at its root
/// probes, ahead of any read of the slot, and its activation names the cut. The damage row of the flipped row unit
/// names no unit that load read: the true report, which counts no failed unit, passes both legs, and a report of
/// one failed unit fails by the failed-units leg.
#[test]
fn a_load_that_began_no_warm_read_reports_no_failed_unit() {
    let mut world = World::new(50, false);
    let last = world.objects.last().expect("an object").n;
    let (row, _) = world.units(last);
    world.corrupt(row);
    fleet::earlier_format(&world.a.media, false);
    let (outcome, ..) = taken_over_under_lies(&mut world, None, None, "the root-probe arm");
    let refused = matches!(outcome, MetadataOutcome::ForeignFormat { .. });
    assert!(refused, "{outcome:?}");
    let load = &world.loads[0];
    assert_eq!(
        (load.cut, load.slot.clone(), load.report.warm.failed_units),
        (Some(CUT), Ok(0..0), 0),
        "the load names the cut, read no unit and counts no failed unit"
    );
    assert_eq!(broken(&world), [""; 0], "the true report");
    world.loads[0].report.warm.failed_units = 1;
    assert_eq!(
        broken(&world),
        [FAILED_UNITS],
        "a failed unit of a slot the load never read"
    );
}

/// The failed-units leg judges a warm load by the owner's own decision of its loss account, which the note reads
/// from the owner, and not by the outcome the load ended in, on the row-unit fault: tenure A's cut of 50 objects
/// with the unit of the last object's row flipped, and C's takeover and bootstrap, each load noted from C's owner.
///
/// - The load that opens and the load that the reader of `Plant::AllOrNothing` refuses as unloadable are decided.
///   So is the load that opens and installs no entry, with every object invalidated before the loss: its commit
///   decides its account though it installs nothing. So is the load that ends `MetadataFailed` behind the stage
///   that recorded its account: the pool's gate is
///   poisoned ahead of the attach, so the load reads its slot, records one failed unit and fails at its first
///   hold of the pool. Each is judged: its own report passes, and with no failed unit counted it fails by the leg.
/// - The load that ends `MetadataFailed` ahead of that stage, where a slot job of its read panics, recorded no
///   account and is not decided: the leg leaves it unjudged, whatever failed units its report counts.
/// - The attach refused at its root probes began no warm read, so the leg asks no decision of it: it is judged
///   against no unit, and a report of one failed unit fails by the leg.
#[test]
fn a_warm_load_is_judged_by_the_owners_decision_of_its_account() {
    use crate::storage::RECOVERY_PANIC;
    use crate::storage::checkpoint::PLANT;
    // What a row changes of the world and of the grounds ahead of the attach.
    type Spoil = fn(&mut World, &Grounds);
    // C's load of the row-unit fault over a world and grounds that `spoil` changed ahead of the attach: the world
    // with the load's note, the outcome, and whether the attach began a warm read and the owner holds the load's
    // account as decided.
    let noted = |spoil: Spoil| {
        let mut world = World::new(50, false);
        let last = world.objects.last().expect("an object").n;
        let (row, _) = world.units(last);
        world.corrupt(row);
        let grounds = Grounds::over(storage(1));
        let pools = Pools::new(&grounds);
        spoil(&mut world, &grounds);
        let mut serving = attached_from(&mut world, (&grounds, &pools), Source::Named);
        PLANT.with(|planted| planted.set(None));
        RECOVERY_PANIC.with(|panic| panic.set(false));
        let outcome = activate(&mut world, &mut serving, Source::Named);
        let owner = &serving.owner;
        let decision = (owner.warm_layout().is_some(), owner.warm_decided());
        (world, outcome, decision)
    };
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    let decided: [(&str, Spoil, MetadataOutcome, u64); 4] = [
        ("a load that opens", |_, _| {}, MetadataOutcome::Open, 41),
        (
            "a load that opens and installs no entry",
            |world, _| (1..=50).for_each(|n| world.invalidate(n)),
            MetadataOutcome::Open,
            0,
        ),
        (
            "a load refused as unloadable",
            |_, _| PLANT.with(|planted| planted.set(Some(Plant::AllOrNothing))),
            stale,
            0,
        ),
        (
            "a load that fails behind the stage of its account",
            |_, grounds| crate::storage::owner_fixture::poison_pool(&grounds.storage),
            MetadataOutcome::MetadataFailed,
            0,
        ),
    ];
    for (name, spoil, ending, installed) in decided {
        let (mut world, outcome, decision) = noted(spoil);
        assert_eq!((outcome, decision), (ending, (true, true)), "{name}");
        let warm = world.loads[0].report.warm;
        let counted = (warm.installed, warm.failed_units);
        assert_eq!(counted, (installed, 1), "{name}: the load's report");
        assert!(world.loads[0].staged, "{name}: the note");
        assert_eq!(broken(&world), [""; 0], "{name}: the load's report");
        world.loads[0].report.warm.failed_units = 0;
        assert_eq!(broken(&world), [FAILED_UNITS], "{name}: no failed unit");
    }

    let name = "a load that fails ahead of the stage of its account";
    let (mut world, outcome, decision) = noted(|_, _| RECOVERY_PANIC.with(|panic| panic.set(true)));
    let ending = MetadataOutcome::MetadataFailed;
    assert_eq!((outcome, decision), (ending, (true, false)), "{name}");
    assert!(!world.loads[0].staged, "{name}: the note");
    for failed_units in [0, 1, 5] {
        world.loads[0].report.warm.failed_units = failed_units;
        assert_eq!(broken(&world), [""; 0], "{name}: {failed_units}");
    }

    let name = "an attach refused at its root probes";
    let (mut world, outcome, decision) = noted(|world, _| {
        fleet::earlier_format(&world.a.media, false);
    });
    let refused = matches!(outcome, MetadataOutcome::ForeignFormat { .. });
    assert!(refused, "{name}: {outcome:?}");
    assert_eq!(decision, (false, false), "{name}");
    assert!(world.loads[0].staged, "{name}: the note");
    assert_eq!(broken(&world), [""; 0], "{name}: the load's report");
    world.loads[0].report.warm.failed_units = 1;
    assert_eq!(broken(&world), [FAILED_UNITS], "{name}: one failed unit");
}

/// A capture that passed its bound is no evidence that a unit went unread, on the lost arm of the injected-damage
/// history with a row-unit fault. The history lowers the capture of C's device to no event ahead of C's bootstrap,
/// so the capture shows no delivery of the damaged unit, which the warm load read and counted: the load opens and
/// its report counts 41 installs and one failed unit.
///
/// `activate` samples the overflow as it notes the load. `World::judged`, called while C's tenure is live and has
/// read every object, returns `Truncated` ahead of the legs, and the note holds that its capture is not whole. A
/// direct judgment of the note stops with the sentence that names the capture, for the load's own report and for
/// a report of no failed unit, so neither passes or fails by a unit the capture left unwitnessed; a raised install
/// count is named ahead of the stop.
///
/// With one lie listed under the lowered bound, on the unit arm of the lying-read history, the capture shows no
/// delivery of the lied read: `activate` samples the overflow ahead of its check of the lie and asks for no
/// delivery, so the load is noted with its lied unit, `World::judged` returns `Truncated`, and a direct judgment
/// stops with the capture's sentence.
///
/// A capture that was emptied between the bootstrap and the activation passed no bound and shows no read of the
/// bootstrap. It holds fewer commands than the device accepted, so the note takes it as not whole, and a direct
/// judgment stops with the capture's sentence for the load's own report and for a report of no failed unit.
///
/// A rebase of the device between the bootstrap and the activation empties the capture and sets the device's
/// counts to zero with it, so the capture holds as many commands as the device reads accepted: none. The tenure
/// read a higher count in the bootstrap's turns, so the note takes the capture as not whole, and a direct
/// judgment stops with the capture's sentence for the load's own report and for a report of no failed unit.
///
/// A rebase behind the activation is followed by as many GETs as the tenure had read commands of its device, each
/// with one read of the medium and none in a turn whose count the tenure reads. The capture then holds as many
/// commands as the device reads accepted and as the tenure had read, and no read of the bootstrap. A note taken
/// there is not whole, by the count of the commands the device accepted since it was built, and a direct judgment
/// stops as it does behind the rebase alone.
#[test]
fn a_capture_past_its_bound_is_no_evidence_of_an_unread_unit() {
    let mut world = World::new(50, false);
    let last = world.objects.last().expect("an object").n;
    let (row, _) = world.units(last);
    world.corrupt(row);
    world.capture_bound = Some(0);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("the takeover");
    let live = serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open);
            let served = serving.read_all(world);
            assert_eq!(served.len(), 41, "the objects off the damaged unit");
            let overflow = serving.control.capture().overflow;
            assert!(overflow, "the capture passed its bound");
            world.judged().map(|_| ())
        },
    );
    let truncated = Verdict::Inconclusive(Inconclusive::Truncated);
    assert_eq!(live, Err(truncated), "World::judged in the live tenure");
    let load = &world.loads[0];
    let warm = load.report.warm;
    let counted = (warm.installed, warm.failed_units);
    assert_eq!(counted, (41, 1), "the load's own report");
    let noted = (load.complete, load.slot.clone());
    assert_eq!(noted, (false, Ok(9..12)), "the note");
    let unwitnessed = load.unread.contains(&row);
    assert!(unwitnessed, "the capture shows no delivery of unit {row}");
    let named = format!("{NO_CAPTURE}: {:?} of {CUT:?}", load.tenure);
    for failed_units in [1, 0] {
        world.loads[0].report.warm.failed_units = failed_units;
        let stop = refusal(|| {
            let _ = judge(&world.events, &world.loads);
        });
        assert!(stop.starts_with(&named), "{failed_units} failed: {stop}");
    }
    world.loads[0].report.warm.installed += 1;
    let raised = Err(violation(world.loads[0].at, rule!(INSTALLED)));
    let ahead = "the installed leg ahead of the stop";
    assert_eq!(judge(&world.events, &world.loads), raised, "{ahead}");

    // One lie listed under the lowered bound, on the unit arm of the lying-read history: the capture shows no
    // delivery of the lied read, and `activate` asks for none.
    let name = "a lie under the lowered bound";
    let drawn = Drawn::of(LYING_ROOTS[0]);
    let (mut lied, _) = suffixed_of(drawn.count, 1, Suffix::Certified, Chain::Short);
    let unit = row_unit(lied.a.named, 0) - 1 + drawn.data;
    lied.lie_about_unit(unit, drawn.byte);
    lied.capture_bound = Some(0);
    let (taken, _) = lied.takeover(c_host());
    let taken = taken.expect("the takeover");
    let live = serve(
        &mut lied,
        taken,
        Source::Named,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "{name}");
            serving.read_all(world);
            world.judged().map(|_| ())
        },
    );
    assert_eq!(live, Err(truncated), "{name}: World::judged");
    let load = &lied.loads[0];
    let noted = (load.complete, load.lies.as_slice());
    assert_eq!(noted, (false, &[unit][..]), "{name}: the note");
    assert_eq!(load.report.warm.failed_units, 1, "{name}: the report");
    let stop = refusal(|| {
        let _ = judge(&lied.events, &lied.loads);
    });
    assert!(stop.starts_with(NO_CAPTURE), "{name}: {stop}");

    // The note of an emptied capture is not whole, and the judgment stops on it for the load's own report and for a
    // report of no failed unit.
    let stopped = |world: &mut World, name: &str| {
        let load = &world.loads[0];
        let warm = load.report.warm;
        let counted = (warm.installed, warm.failed_units);
        assert_eq!(counted, (41, 1), "{name}: the load's own report");
        let noted = (load.complete, load.slot.clone());
        assert_eq!(noted, (false, Ok(9..12)), "{name}: the note");
        let named = format!("{NO_CAPTURE}: {:?} of {CUT:?}", load.tenure);
        for failed_units in [1, 0] {
            world.loads[0].report.warm.failed_units = failed_units;
            let stop = refusal(|| {
                let _ = judge(&world.events, &world.loads);
            });
            assert!(stop.starts_with(&named), "{name}: {failed_units}: {stop}");
        }
    };

    // A capture emptied between the bootstrap and the activation passed no bound and shows no read of the
    // bootstrap: it holds fewer commands than the device accepted.
    let name = "an emptied capture";
    let mut world = World::new(50, false);
    world.corrupt(row);
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut serving = attached_from(&mut world, (&grounds, &pools), Source::Named);
    serving.control.clear_capture();
    let emptied = serving.control.capture();
    let held = (emptied.overflow, emptied.events.len(), emptied.accepted > 0);
    assert_eq!(held, (false, 0, true), "{name}: the capture");
    let outcome = activate(&mut world, &mut serving, Source::Named);
    assert_eq!(outcome, MetadataOutcome::Open, "{name}");
    stopped(&mut world, name);
    drop(serving);

    // A rebase between the bootstrap and the activation empties the capture and sets the device's counts to zero
    // with it: the capture holds as many commands as the device reads accepted, and the tenure read more.
    let name = "a rebased capture";
    let mut world = World::new(50, false);
    world.corrupt(row);
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut serving = attached_from(&mut world, (&grounds, &pools), Source::Named);
    assert!(serving.accepted > 0, "{name}: the bootstrap's commands");
    serving.control.rebase();
    let emptied = serving.control.capture();
    let held = (emptied.overflow, emptied.events.len(), emptied.accepted);
    assert_eq!(held, (false, 0, 0), "{name}: the capture");
    let outcome = activate(&mut world, &mut serving, Source::Named);
    assert_eq!(outcome, MetadataOutcome::Open, "{name}");
    stopped(&mut world, name);
    drop(serving);

    // Behind the rebase the device accepts as many commands as the tenure had read of it, in rounds in which the
    // tenure reads no count: the capture then agrees with each count of the device that the rebase set to zero, and
    // the tenure reads no lower one. The count since the device was built alone shows the commands ahead of it.
    let name = "a capture refilled behind a rebase";
    let mut world = World::new(50, false);
    world.corrupt(row);
    let refilled = serve_taken(&mut world, c_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "{name}");
        let read = serving.accepted;
        serving.control.rebase();
        for n in world.restored().into_iter().take(read as usize) {
            let (key, now) = (object_key(n), serving.time());
            let get = (serving.client).get(key, 1 << 16, 1 << 20, now, 30_000_000);
            let get = get.expect("an admitted GET");
            let ended = (0..8_000).any(|_| {
                let now = serving.begin_round();
                serving.poll_client();
                serving.round_device();
                serving.owner.poll(now);
                serving.turn += 1;
                collect(&mut serving.client, get, &mut Vec::new());
                serving.client.terminal(get).is_some()
            });
            assert!(ended, "{name}: the GET of object {n}");
            let _ = serving.client.retire(get);
        }
        let capture = serving.control.capture();
        let submitted = |event: &&Captured| matches!(event, Captured::Submitted { .. });
        let submitted = capture.events.iter().filter(submitted).count() as u64;
        let held = (capture.overflow, submitted, capture.accepted);
        assert_eq!(held, (false, read, read), "{name}: the capture");
        assert!(
            !serving.rebased(),
            "{name}: the tenure reads no lower count"
        );
        Load::noted(serving, Some(CUT), (world.loads[0].at, &[]), true)
    });
    world.loads = vec![refilled];
    stopped(&mut world, name);
}

/// The failed-units leg judges a live load whose bootstrap took a lie, on the unit arm of the lying-read history
/// under its first pinned root. The note holds the lied unit, whose damage row `activate` wrote directly behind the
/// `Activate` row, and the true report, one failed unit, passes `World::judged`. With no failed unit counted,
/// `World::judged` returns the failed-units leg's rule at the load's row, and returns it as well with a row of
/// another kind between the `Activate` row and the lie's damage row. With a damage row of another unit ahead of
/// the lie's, the first damage rows behind the activation are not the ones `activate` wrote, and the judgment
/// stops for want of them. `World::judged` holds both: it takes the lie for a fault that the load met also where a row
/// of another kind stands ahead of its damage row, and it stops ahead of every verdict where the lie's row is not there.
///
/// The count of a lied unit rests on the bytes the lie's read delivered. With the unit's own bytes put on the
/// copy's unit ahead of the takeover, the misdirected read would deliver a whole unit and the load would count no
/// failed unit: the arming refuses the lie with the sentence that names the copy, and the history ends there.
#[test]
fn a_lied_unit_of_a_live_load_fails_a_report_that_counts_none() {
    let drawn = Drawn::of(LYING_ROOTS[0]);
    let (mut world, _) = suffixed_of(drawn.count, 1, Suffix::Certified, Chain::Short);
    let unit = row_unit(world.a.named, 0) - 1 + drawn.data;
    let copy = world.lie_about_unit(unit, drawn.byte);
    let (outcome, ..) = taken_over_under_lies(&mut world, None, Some(copy), "the lied unit");
    assert_eq!(outcome, MetadataOutcome::Open);
    let (lies, failed) = (
        &world.loads[0].lies,
        world.loads[0].report.warm.failed_units,
    );
    assert_eq!((lies.as_slice(), failed), (&[unit][..], 1), "the lied unit");
    assert!(world.judged().is_ok(), "the true report");
    world.loads[0].report.warm.failed_units = 0;
    let c = world.loads[0].tenure;
    let activated = |event: &Event| matches!(event, Event::Activate { tenure, .. } if *tenure == c);
    let at = world.events.iter().position(activated).expect("C's row");
    let leg = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule: rule!(FAILED_UNITS),
    });
    assert_eq!(world.judged().expect_err("no failed unit counted"), leg);
    let other = CutId(CUT.0 + 1);
    world.events.insert(0, Event::Cut { cut: other });
    let moved = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32 + 1),
        rule: rule!(FAILED_UNITS),
    });
    let lie_behind = judge(&world.events, &world.loads);
    assert_eq!(lie_behind, Err(moved), "the lie row behind a moved row");
    world.events.remove(0);
    world.events.insert(at + 1, Event::Cut { cut: other });
    let passed_over = judge(&world.events, &world.loads);
    let leg = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule: rule!(FAILED_UNITS),
    });
    assert_eq!(
        passed_over,
        Err(leg),
        "a row of another kind ahead of the lie row"
    );
    world.loads[0].report.warm.failed_units = 1;
    let behind_a_row = account(world.judged());
    assert!(!behind_a_row.excused.is_empty(), "the lie, one row later");
    world.events[at + 1] = Event::Damaged { unit: unit + 1 };
    let stop = refusal(|| {
        let _ = judge(&world.events, &world.loads);
    });
    assert!(stop.starts_with(NO_LIE_ROWS), "{stop}");
    let stop = refusal(|| {
        let _ = world.judged();
    });
    assert!(stop.starts_with(NO_LIE_ROWS), "no verdict: {stop}");

    let name = "the unit's own bytes on the copy's unit";
    let (mut whole, _) = suffixed_of(drawn.count, 1, Suffix::Certified, Chain::Short);
    let copy = whole.lie_about_unit(unit, drawn.byte);
    whole.land(copy, &whole.unit(unit));
    let stop = refusal(|| {
        taken_over_under_lies(&mut whole, None, Some(copy), name);
    });
    let fails = format!("the copy of unit {unit} on unit {copy} fails the unit's chunk checksum");
    assert_eq!(stop, fails, "{name}");
    assert!(whole.loads.is_empty(), "{name}: no load is noted");
}

/// `activate` notes every load of a history and `World::judged` judges each, on the deposed fill under the fence,
/// in which C's load and D's each activate the cut: the notes are the two activations in their order, the history
/// passes, and with D's report raised by one install `World::judged` returns the installed leg's rule at D's
/// `Activate` row.
#[test]
fn a_later_load_of_a_history_is_noted_and_fails_at_its_own_row() {
    let (mut world, ..) = deposed_fill(true, true);
    let activations = world.events.iter().enumerate();
    let activations = activations.filter_map(|(at, event)| match event {
        Event::Activate { tenure, cut } => Some((at, *tenure, *cut)),
        _ => None,
    });
    let activations: Vec<(usize, Tenure, Option<CutId>)> = activations.collect();
    let noted = world
        .loads
        .iter()
        .map(|load| (load.at, load.tenure, load.cut));
    assert_eq!(
        noted.collect::<Vec<_>>(),
        activations,
        "a note for each load"
    );
    let cut = Some(CUT);
    let [(_, c, _), (at, d, _)] = activations[..] else {
        panic!("two activations: {activations:?}");
    };
    assert_ne!(c, d, "two tenures");
    assert!(world.judged().is_ok(), "the true reports");
    world.loads[1].report.warm.installed += 1;
    let leg = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule: rule!(INSTALLED),
    });
    assert_eq!(world.loads[1].cut, cut, "D's load names the cut");
    assert_eq!(world.judged().expect_err("D's raised report"), leg);
}

/// The failed-units leg holds a report to the count of the rows exactly and counts no unit the load never read,
/// over rows built by hand. With one damaged unit of the slot, with or without an entry of the cut on it, the
/// report must count one failed unit; where the tenure's device delivered no read of that unit with success, the
/// report must count none, whatever unread units it counts itself; a unit beside the damaged one of which the
/// device delivered no read leaves the damaged unit counted. The units a device delivered no
/// read of are those no successful read covers whole: a read that ended in an error, a write, a write delivered
/// under the token of that failed read, a read of a neighbouring unit, and a read of half a unit, alone or with
/// the whole unit beside it, deliver none.
///
/// A load whose account the owner holds as undecided is left unjudged where its note names the units of its
/// checkpoint and its capture is whole. Where the capture is not whole, and where the note names no range, for a
/// layout that does not hold the checkpoint's units or for
/// another layout than the fixture's, the judgment stops with the note's sentence ahead of that skip, and behind
/// the installed leg, which names a raised install count first.
#[test]
fn a_report_is_held_to_the_count_of_the_rows_and_no_unread_unit_counts() {
    let tenure = Tenure { g: 3, a: 12 };
    let rows = |unit| {
        [
            Event::Captured {
                n: 1,
                label: first(1),
                units: (10, 40),
                cut: CUT,
                version: 0,
            },
            Event::Cut { cut: CUT },
            Event::Damaged { unit },
            Event::Activate {
                tenure,
                cut: Some(CUT),
            },
        ]
    };
    let failed_leg = |unit, unread: &[u32], (failed_units, unread_units)| {
        let mut load = note(tenure, 3);
        load.unread = unread.to_vec();
        let warm = &mut load.report.warm;
        (warm.failed_units, warm.unread_units) = (failed_units, unread_units);
        let (_, installed, failed_units) = load.broken(&rows(unit)).expect("a judged load");
        [installed, failed_units.expect("the leg's rows")]
    };
    let (read, unread, beside): (&[u32], &[u32], &[u32]) = (&[], &[10], &[11]);
    let table = [
        (10, read, (1, 0), false),
        (10, read, (0, 0), true),
        (10, read, (2, 0), true),
        (10, read, (0, 1), true),
        (10, unread, (0, 1), false),
        (10, unread, (0, 0), false),
        (10, unread, (1, 0), true),
        (10, beside, (1, 1), false),
        (10, beside, (0, 1), true),
        (9, read, (0, 0), true),
        (9, read, (1, 0), false),
        (9, read, (2, 0), true),
    ];
    for (unit, unread, counts, broken) in table {
        let legs = failed_leg(unit, unread, counts);
        assert_eq!(legs, [false, broken], "unit {unit}, {unread:?}: {counts:?}");
    }
    let mut undecided = note(tenure, 3);
    (undecided.staged, undecided.report.warm.failed_units) = (false, 5);
    let unjudged = undecided.broken(&rows(10)).map(|(_, _, leg)| leg);
    assert_eq!(
        unjudged,
        Some(Ok(false)),
        "a load whose account the owner holds as undecided"
    );
    // The same note with a capture that is not whole: the stop stands ahead of the skip.
    undecided.complete = false;
    let legs = undecided.broken(&rows(10));
    let legs = legs.map(|(_, installed, leg)| (installed, leg));
    let named = format!("{NO_CAPTURE}: {tenure:?} of {CUT:?}");
    assert_eq!(legs, Some((false, Err(named))), "undecided: the capture");
    undecided.complete = true;
    // The same note with no range of its checkpoint's units: the stop stands ahead of the skip and behind the
    // installed leg.
    for lack in [NO_UNITS, OTHER_LAYOUT] {
        undecided.slot = Err(lack);
        let legs = undecided.broken(&rows(10));
        let legs = legs.map(|(_, installed, leg)| (installed, leg));
        let named = format!("{lack}: {tenure:?} of {CUT:?}");
        assert_eq!(legs, Some((false, Err(named))), "undecided: {lack}");
    }
    undecided.report.warm.installed = 1;
    let raised = judge(&rows(10), std::slice::from_ref(&undecided));
    let ahead = "the installed leg ahead of the stop";
    assert_eq!(raised, Err(violation(3, rule!(INSTALLED))), "{ahead}");
    undecided.report.warm.installed = 0;
    let stop = refusal(|| {
        let _ = judge(&rows(10), std::slice::from_ref(&undecided));
    });
    assert!(stop.starts_with(OTHER_LAYOUT), "undecided: {stop}");
    let unrecorded = [Event::Activate {
        tenure,
        cut: Some(CUT),
    }];
    let mut bare = note(tenure, 0);
    bare.report.warm.failed_units = 1;
    let counted = bare.broken(&unrecorded).map(|(_, _, leg)| leg);
    assert_eq!(counted, Some(Ok(true)), "no record and no damage row");

    let unit = IO_UNIT as u64;
    let submitted = |token, at: u64, units: u32| BoundaryEvent::Submitted {
        token,
        write: false,
        start: at * unit,
        len: units * IO_UNIT as u32,
        ordinal: token,
    };
    let wrote = BoundaryEvent::Submitted {
        token: 4,
        write: true,
        start: 11 * unit,
        len: IO_UNIT as u32,
        ordinal: 4,
    };
    let delivered = |token, success| BoundaryEvent::Delivered { token, success };
    let reused = BoundaryEvent::Submitted {
        token: 2,
        write: true,
        start: 10 * unit,
        len: IO_UNIT as u32,
        ordinal: 5,
    };
    let capture = [
        submitted(1, 9, 1),
        delivered(1, true),
        submitted(2, 10, 1),
        delivered(2, false),
        reused,
        delivered(2, true),
        submitted(3, 12, 2),
        delivered(3, true),
        wrote,
        delivered(4, true),
    ];
    let read = read_ranges(&capture);
    assert_eq!(undelivered(&read, &(9..14), 1), [10, 11], "9 to 13");
    let none = read_ranges(&capture[..1]);
    assert_eq!(undelivered(&none, &(9..10), 1), [9], "no delivery");
    // A successful read that covers part of a unit delivers no read of the unit: the first half of unit 14, and
    // the second half of unit 15 with the whole of unit 16.
    let half = IO_UNIT as u32 / 2;
    let short = BoundaryEvent::Submitted {
        token: 6,
        write: false,
        start: 14 * unit,
        len: half,
        ordinal: 6,
    };
    let across = BoundaryEvent::Submitted {
        token: 7,
        write: false,
        start: 15 * unit + u64::from(half),
        len: half + IO_UNIT as u32,
        ordinal: 7,
    };
    let partial = [short, delivered(6, true), across, delivered(7, true)];
    let unread = undelivered(&read_ranges(&partial), &(14..17), 1);
    assert_eq!(unread, [14, 15], "a read of part of a unit");
}

/// The failed-units leg counts a damaged unit until the harness landed it again. In each history of the list
/// below, units
/// of the seeded checkpoint are damaged before C's takeover, the load opens, and the load's own report passes
/// both legs and `World::judged`:
///
/// - The first unit, on which the cut captured no entry, landed again: the load restores every object and counts
///   no failed unit, the note holds the repair, and a report of one failed unit fails by the failed-units leg, as
///   the rows stand and behind a row that moved the `Activate` row.
/// - The first unit left flipped: the load restores every object and counts the unit, and a report of no failed
///   unit fails by the leg.
/// - The first unit flipped twice: the second flip puts the first bytes back, the note holds a repair behind
///   both damage rows, the load counts no failed unit, and a report of one fails by the leg.
/// - A row unit whose one entry A invalidated before the loss, landed again: the load restores no entry of the
///   unit and counts no failed unit, and a report of one fails by the leg.
/// - A row unit landed again and flipped once more: the load loses the unit's rows and counts the unit, and a
///   report of no failed unit fails by the leg. With a row of another kind set between the second damage row and
///   the `Activate` row, the repair still stands ahead of that damage row: a report of no failed unit still
///   fails, and the load's own report passes.
/// - The first unit and a row unit left flipped: the load counts both, and a report of one failed unit fails by
///   the leg.
/// - The first unit and the first row unit flipped, and the row unit landed again by a write attempt that covers
///   both, which the case adds to A's by hand since each write of the capturing tenure covers one unit: the note
///   holds a repair of each unit, the load counts no failed unit, and a report of one fails by the leg. No restore
///   shows the first unit whole, so the load's own report passes by the repair noted for that unit.
/// - The first unit flipped and landed again, and then left stale by a second landing: A's list holds, ahead of
///   A's own writes, an attempt over the first unit and the first row unit whose bytes of the first unit are
///   stale. The landing of the first unit ends with A's own write of it and notes its repair; the landing of the
///   row unit lands the stale attempt and not that write, so it writes a damage row of the first unit behind the
///   repair. The load counts one failed unit, and a report of none fails by the leg.
/// - An attempt of other bytes added behind A's writes: A's list gains, behind A's own write of the first unit, an
///   attempt of that unit whose first byte differs. The landing of the flipped unit ends with the added attempt,
///   so the unit holds other bytes than the image's: the note holds no repair, the load counts one failed unit,
///   and a report of none fails by the leg.
/// - A unit that A's attempts cover in part, torn in the covered part: A's list keeps one attempt of the first row
///   unit, over its first half. A tear of a row in that half is landed again and the unit equals the image whole,
///   though no attempt covers its second half: the note holds the repair, the load restores every object and
///   counts no failed unit, and a report of one fails by the leg.
/// - The same unit flipped whole: the landing puts back its first half alone. The note holds no repair, the load
///   loses the unit's rows and counts the unit, and a report of no failed unit fails by the leg.
/// - A landing that leaves a unit stale in its last byte: an attempt over both row units, whose bytes of the first
///   differ in that unit's last byte, stands ahead of A's writes. The landing of the flipped second row unit
///   leaves the first stale: it writes a damage row of the first and notes a repair of the second alone. The load
///   loses the first unit's rows and counts one failed unit, and a report of none fails by the leg.
///
/// A landing records no repair of a unit that it leaves with other bytes than the image's, and writes a
/// damage row of that unit where it held the image's bytes ahead of the landing: an attempt of two units that A's
/// own write of the first unit followed leaves that unit stale.
///
/// A load's note holds the repairs of its bootstrap's start, and `activate` stops a tenure whose world gained a
/// repair since, with the sentence that names the tenure and the repair; no load is noted. The rows do not
/// order such a landing against the load's read of the unit, so the history is stopped and not judged, with
/// the first unit flipped before C's takeover and landed again in either of two places:
///
/// - Behind C's open, ahead of every command of C's device: the bootstrap reads the unit whole, and its report
///   counts every install and no failed unit.
/// - Behind the end of C's bootstrap, ahead of the activation: the bootstrap read the unit flipped, and its
///   report counts one failed unit.
///
/// A flip behind the bootstrap's end would write a damage row ahead of the `Activate` row for a unit the
/// load read whole, and `activate` stops the tenure with the sentence that names the unit; no load is noted.
#[test]
fn a_unit_the_harness_landed_again_counts_no_longer_and_one_left_flipped_counts() {
    // C's load of a world whose history `damage` wrote, which opens, with the load's installed count and failed
    // units.
    let loaded = |mut world: World, damage: &dyn Fn(&mut World), name: &str| {
        damage(&mut world);
        let (outcome, ..) = taken_over_under_lies(&mut world, None, None, name);
        assert_eq!(outcome, MetadataOutcome::Open, "{name}");
        let warm = world.loads[0].report.warm;
        (world, (warm.installed, warm.failed_units))
    };
    let header = |world: &World| row_unit(world.a.named, 0) - 1;
    let last_row = |world: &World| {
        let last = world.objects.last().expect("an object").n;
        (world.units(last).0, last)
    };
    let landed = |world: &mut World, unit: u32| {
        world.corrupt(unit);
        assert!(world.land_again(unit) > 0, "A wrote unit {unit}");
    };
    let wrong = |mut world: World, failed_units: u32, name: &str| {
        assert_eq!(broken(&world), [""; 0], "{name}: the true report");
        assert!(world.judged().is_ok(), "{name}: the true report");
        world.loads[0].report.warm.failed_units = failed_units;
        assert_eq!(broken(&world), [FAILED_UNITS], "{name}: {failed_units}");
        world
    };

    let name = "the first unit landed again";
    let repaired = |world: &mut World| {
        let first_unit = header(world);
        landed(world, first_unit);
    };
    let (world, counts) = loaded(World::new(50, false), &repaired, name);
    let first_unit = header(&world);
    let slot = world.loads[0].slot.clone();
    assert_eq!(slot.map(|units| units.start), Ok(first_unit), "{name}");
    assert_eq!(counts, (50, 0), "{name}");
    assert_eq!(world.loads[0].repairs, [(first_unit, 1)], "{name}");
    let mut world = wrong(world, 1, name);
    let other = CutId(CUT.0 + 1);
    world.events.insert(0, Event::Cut { cut: other });
    assert_eq!(broken(&world), [FAILED_UNITS], "{name}: a moved row");
    world.loads[0].report.warm.failed_units = 0;
    assert_eq!(broken(&world), [""; 0], "{name}: a moved row");

    let name = "the first unit left flipped";
    let flipped = |world: &mut World| {
        let first_unit = header(world);
        world.corrupt(first_unit);
    };
    let (world, counts) = loaded(World::new(50, false), &flipped, name);
    assert_eq!(counts, (50, 1), "{name}");
    wrong(world, 0, name);

    let name = "the first unit left flipped under a loader that reads it once";
    let mut world = World::new(50, false);
    flipped(&mut world);
    let (outcome, report, _) =
        taken_over_under_lies(&mut world, Some(Plant::Unconfirmed), None, name);
    let counts = (report.warm.installed, report.warm.failed_units);
    assert_eq!(
        (outcome, counts),
        (MetadataOutcome::Open, (50, 0)),
        "{name}"
    );
    assert_eq!(broken(&world), [FAILED_UNITS], "{name}");

    let name = "the first unit flipped twice";
    let twice = |world: &mut World| {
        let first_unit = header(world);
        world.corrupt(first_unit);
        world.corrupt(first_unit);
    };
    let (world, counts) = loaded(World::new(50, false), &twice, name);
    assert_eq!(counts, (50, 0), "{name}");
    let world = wrong(world, 1, name);
    let noted = [(header(&world), 2)];
    assert_eq!(world.loads[0].repairs, noted, "{name}");

    let name = "a unit whose one entry the load does not restore";
    let covered = |world: &mut World| {
        let (row, last) = last_row(world);
        assert_eq!(world.on_unit(row), [last], "one entry on unit {row}");
        world.invalidate(last);
        landed(world, row);
    };
    let (world, counts) = loaded(World::new(42, false), &covered, name);
    let (_, last) = last_row(&world);
    assert!(!world.restored().contains(&last), "{name}");
    assert_eq!(counts, (41, 0), "{name}");
    wrong(world, 1, name);

    let name = "a unit landed again and flipped once more";
    let again = |world: &mut World| {
        let (row, _) = last_row(world);
        landed(world, row);
        world.corrupt(row);
    };
    let (world, counts) = loaded(World::new(50, false), &again, name);
    assert_eq!(counts, (41, 1), "{name}");
    let mut world = wrong(world, 0, name);
    // A row set between the second damage row and the `Activate` row moves the activation alone: the repair
    // still stands ahead of that damage row, and the unit still counts.
    let activated = |event: &Event| matches!(event, Event::Activate { .. });
    let at = world.events.iter().position(activated).expect("C's row");
    let second = matches!(world.events[at - 1], Event::Damaged { .. });
    assert!(
        second,
        "{name}: the second damage row stands ahead of C's row"
    );
    world.events.insert(at, Event::Cut { cut: other });
    let set = "a row set ahead of the Activate row";
    assert_eq!(broken(&world), [FAILED_UNITS], "{name}: {set}: 0");
    world.loads[0].report.warm.failed_units = 1;
    assert_eq!(broken(&world), [""; 0], "{name}: {set}: 1");

    let name = "the first unit and a row unit left flipped";
    let both = |world: &mut World| {
        let (first_unit, (row, _)) = (header(world), last_row(world));
        world.corrupt(first_unit);
        world.corrupt(row);
    };
    let (world, counts) = loaded(World::new(50, false), &both, name);
    assert_eq!(counts, (41, 2), "{name}");
    wrong(world, 1, name);

    let name = "a landing whose attempt covers two units";
    let two_units = |world: &World, row: u32| Attempt {
        start: u64::from(row - 1) * IO_UNIT as u64,
        bytes: [world.unit(row - 1), world.unit(row)].concat(),
    };
    let wide = |world: &mut World| {
        let row = header(world) + 1;
        let attempt = two_units(world, row);
        world.a.attempts.push(attempt);
        world.corrupt(row - 1);
        world.corrupt(row);
        assert_eq!(world.land_again(row), 2, "A's write and the wide one");
    };
    let (world, counts) = loaded(World::new(50, false), &wide, name);
    let row = header(&world) + 1;
    assert_eq!(world.loads[0].repairs, [(row - 1, 1), (row, 1)], "{name}");
    assert_eq!(counts, (50, 0), "{name}");
    wrong(world, 1, name);

    let name = "a second landing that leaves the first unit stale behind its repair";
    let relanded = |world: &mut World| {
        let first_unit = header(world);
        let mut stale = two_units(world, first_unit + 1);
        stale.bytes[0] ^= 0xFF;
        world.a.attempts.insert(0, stale);
        world.corrupt(first_unit);
        let first = world.land_again(first_unit);
        assert_eq!(
            first, 2,
            "the stale attempt, then A's write of the first unit"
        );
        let second = world.land_again(first_unit + 1);
        assert_eq!(second, 2, "the stale attempt and A's write of the row unit");
    };
    let (world, counts) = loaded(World::new(50, false), &relanded, name);
    assert_eq!(counts, (50, 1), "{name}");
    let world = wrong(world, 0, name);
    let first_unit = header(&world);
    let noted = [(first_unit, 1), (first_unit + 1, 0), (first_unit + 1, 0)];
    assert_eq!(world.loads[0].repairs, noted, "{name}");
    let rows = |event: &&Event| matches!(event, Event::Damaged { unit } if *unit == first_unit);
    let rows = world.events.iter().filter(rows).count();
    assert_eq!(rows, 2, "{name}: the flip's row and the stale landing's");

    let name = "an attempt of other bytes added behind A's writes";
    let added = |world: &mut World| {
        let first_unit = header(world);
        let mut other = Attempt {
            start: u64::from(first_unit) * IO_UNIT as u64,
            bytes: world.unit(first_unit),
        };
        other.bytes[0] ^= 0xFF;
        world.a.attempts.push(other);
        world.corrupt(first_unit);
        let landed = world.land_again(first_unit);
        assert_eq!(landed, 2, "A's write and the added attempt");
    };
    let (world, counts) = loaded(World::new(50, false), &added, name);
    assert_eq!(counts, (50, 1), "{name}");
    let world = wrong(world, 0, name);
    assert!(world.loads[0].repairs.is_empty(), "{name}: no repair");

    // A's list keeps one attempt of the first row unit, over the unit's first half; returns the unit.
    let halved = |world: &mut World| {
        let row = header(world) + 1;
        let covering = |attempt: &Attempt| attempt.covers(u64::from(row));
        world.a.attempts.retain(|attempt| !covering(attempt));
        let half = Attempt {
            start: u64::from(row) * IO_UNIT as u64,
            bytes: world.unit(row)[..IO_UNIT / 2].to_vec(),
        };
        world.a.attempts.push(half);
        row
    };
    let name = "a unit covered in part and torn in the covered part";
    let torn = |world: &mut World| {
        let row = halved(world);
        let n = world.rows_on(row).next().expect("a row").n;
        world.tear(row, n);
        assert_eq!(world.land_again(row), 1, "the half attempt");
    };
    let (world, counts) = loaded(World::new(50, false), &torn, name);
    assert_eq!(counts, (50, 0), "{name}");
    let world = wrong(world, 1, name);
    let row = header(&world) + 1;
    assert_eq!(world.loads[0].repairs, [(row, 1)], "{name}");

    let name = "a unit covered in part and flipped whole";
    let half_landed = |world: &mut World| {
        let row = halved(world);
        world.corrupt(row);
        assert_eq!(world.land_again(row), 1, "the half attempt");
    };
    let (world, counts) = loaded(World::new(50, false), &half_landed, name);
    assert_eq!(counts, (9, 1), "{name}");
    let world = wrong(world, 0, name);
    assert!(world.loads[0].repairs.is_empty(), "{name}: no repair");

    let name = "a landing that leaves a unit stale in its last byte";
    let last_byte = |world: &mut World| {
        let (row, _) = last_row(world);
        let mut stale = two_units(world, row);
        stale.bytes[IO_UNIT - 1] ^= 0xFF;
        world.a.attempts.insert(0, stale);
        world.corrupt(row);
        let landed = world.land_again(row);
        assert_eq!(landed, 2, "the stale attempt and A's write of the row unit");
    };
    let (world, counts) = loaded(World::new(50, false), &last_byte, name);
    assert_eq!(counts, (9, 1), "{name}");
    let world = wrong(world, 0, name);
    let (row, _) = last_row(&world);
    assert_eq!(world.loads[0].repairs, [(row, 1)], "{name}");
    assert_eq!(world.damage_rows(row - 1), 1, "{name}: the unit left stale");

    let name = "a landing that leaves the unit beside it stale";
    let mut world = World::new(50, false);
    let (row, _) = last_row(&world);
    let mut stale = two_units(&world, row);
    stale.bytes[0] ^= 0xFF;
    world.a.attempts.insert(0, stale);
    world.corrupt(row);
    assert_eq!(world.land_again(row), 2, "{name}");
    assert_eq!(world.repairs, [(row, 1)], "{name}");
    let left = world.events.last();
    let left = matches!(left, Some(Event::Damaged { unit }) if *unit == row - 1);
    assert!(left, "{name}: a damage row of the unit left stale");

    // A landing made while C's bootstrap is open stops the tenure: the rows do not tell whether the load read the
    // unit ahead of the landing. This landing stands ahead of every command of C's device, so the bootstrap reads
    // the unit whole.
    let name = "the first unit landed again ahead of the bootstrap's reads";
    let mut world = World::new(50, false);
    let first_unit = header(&world);
    world.corrupt(first_unit);
    let gained = format!("the world gained the repairs [({first_unit}, 1)] while");
    {
        let grounds = Grounds::over(storage(1));
        let pools = Pools::new(&grounds);
        let (taken, _) = world.takeover(c_host());
        let taken = taken.expect("the takeover");
        let mut serving = open(&mut world, (&grounds, &pools), taken, Source::Named, 0);
        let accepted = accepted_by(&serving.control);
        assert_eq!(accepted, 0, "{name}: the commands at the open");
        assert!(world.land_again(first_unit) > 0, "{name}");
        let inline = Inline::set();
        for _ in 0..2_000 {
            if !serving.owner.readiness().initializing() {
                break;
            }
            serving.step();
        }
        drop(inline);
        let ended = !serving.owner.readiness().initializing();
        assert!(ended, "{name}: the bootstrap finished");
        let warm = serving.owner.recovery_report().warm;
        assert_eq!((warm.installed, warm.failed_units), (50, 0), "{name}");
        let stop = refusal(|| {
            activate(&mut world, &mut serving, Source::Named);
        });
        assert!(stop.starts_with(&gained), "{name}: {stop}");
    }
    assert_eq!(world.repairs, [(first_unit, 1)], "{name}: the world");
    assert!(world.loads.is_empty(), "{name}: no load is noted");

    // The same stop for a landing behind the end of C's bootstrap, which read the unit flipped.
    let name = "the first unit landed again behind the bootstrap's end";
    let mut world = World::new(50, false);
    world.corrupt(first_unit);
    {
        let grounds = Grounds::over(storage(1));
        let pools = Pools::new(&grounds);
        let mut serving = attached_from(&mut world, (&grounds, &pools), Source::Named);
        let warm = serving.owner.recovery_report().warm;
        assert_eq!((warm.installed, warm.failed_units), (50, 1), "{name}");
        assert!(world.land_again(first_unit) > 0, "{name}");
        let stop = refusal(|| {
            activate(&mut world, &mut serving, Source::Named);
        });
        assert!(stop.starts_with(&gained), "{name}: {stop}");
    }
    assert_eq!(world.repairs, [(first_unit, 1)], "{name}: the world");
    assert!(world.loads.is_empty(), "{name}: no load is noted");

    let name = "the first unit flipped behind the bootstrap's end";
    let mut world = World::new(50, false);
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut serving = attached_from(&mut world, (&grounds, &pools), Source::Named);
    world.corrupt(first_unit);
    let stop = refusal(|| {
        activate(&mut world, &mut serving, Source::Named);
    });
    let gained = format!("the history gained damage rows of the units [{first_unit}] while");
    assert!(stop.starts_with(&gained), "{name}: {stop}");
    assert!(world.loads.is_empty(), "{name}: no load is noted");
}
