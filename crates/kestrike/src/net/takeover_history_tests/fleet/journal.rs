//! The settlement of the INVALIDATEs that a lost tenure held and never acknowledged, by its journal read to its end.
//!
//! A right load of the next tenure owes exactly the entries that the journal leaves of the named checkpoint: each entry
//! that no record removes, and each that a record inserts and none removes, the lost tenure's FILLs among them. Once a
//! removal record settled an INVALIDATE, a successor that leaves the object out can pass, so from then on the cell asks
//! for each entry of the cut that the successor loads ([`Cell::rows_of`]), refuses each that is gone ([`Cell::revived`])
//! and reads the journal of each later tenure that another follows ([`Cell::unread`]). Where no journal settled the cell,
//! each of these leaves every check as it is.
//!
//! A lost tenure whose journal settles nothing leaves its FILLs to the next load all the same: that load owes each one
//! that the shard record certifies ([`Cell::join_certified`]).

use super::super::{Answer, Event, Left};
use super::*;
use crate::oracle::{CutId, Label};
use crate::storage::CaptureEntry;
use crate::storage::owner_fixture::left_by;
use crate::storage::warm_sim::{block_unit, checkpoint_entries, payload_unit};

/// What the journal of `tenure` can settle behind its close: the objects of the INVALIDATEs that it never acknowledged,
/// with the named checkpoint's cut and entries. `resident` holds the payload unit of each entry that the tenure's index
/// held at the close, without the FILLs whose record lay at or above the log's durable end then, and `pending` tells
/// whether the log had a record pending.
pub(super) struct Held {
    pub(super) tenure: Tenure,
    pub(super) objects: BTreeSet<u8>,
    pub(super) cut: CutId,
    pub(super) rows: Vec<CaptureEntry>,
    pub(super) resident: BTreeSet<u32>,
    pub(super) pending: bool,
}

/// What the journals of a cell's lost tenures told, each read to its end.
#[derive(Default)]
pub(super) struct Settled {
    /// The tenures whose journals were read since the first that settled an INVALIDATE by its removal record.
    read: BTreeSet<Tenure>,
    /// Each entry that a journal left removed, and the objects that left the retained set by a journal alone.
    gone: Vec<(u8, Label, Tenure)>,
    absent: BTreeSet<u8>,
}

impl Cell {
    /// Ends `serving`'s tenure as a crash or the loss of its host does, with no device round of the tenure behind it: the
    /// cell's close, then the settlement by the journal, and where that settles nothing the join of the FILLs that the
    /// record certifies ([`Cell::join_certified`]). `phase` names the objects whose INVALIDATEs the serving phase holds
    /// under the tenure.
    pub(super) fn lose(&mut self, serving: &Serving<'_>, counted: bool, phase: &[u8]) {
        let fills = self.world.journaled_fills(serving);
        let held = self.close_holding(serving, counted, phase);
        if self.settle_by_journal(held).is_none() {
            self.join_certified(serving.tenure, &fills);
        }
    }

    /// Joins to the named checkpoint's cut each of `fills`, the FILLs of lost `tenure` ([`World::journaled_fills`]), that
    /// the next load owes: its record's last block lies below the certified end, and every block that the load reads
    /// below that end verifies on the media ([`left_by`]). Nobody owes a FILL whose block never landed or that lies at or
    /// above the end.
    fn join_certified(&mut self, tenure: Tenure, fills: &[(u8, u64, u32)]) {
        let record = self.record_read();
        let mut chain = record.ancestry.as_slice().to_vec();
        let own = chain.last_mut();
        let Some(last) = own.filter(|last| tenure_of(last.session) == tenure) else {
            return;
        };
        last.end = last.certified;
        let certified = last.certified;
        let unit = |lsn| self.world.unit(block_unit(lsn));
        if left_by(self.world.shard, &[], (record.cut, &chain), unit).is_some() {
            self.world.join_durable(fills, certified);
        }
    }

    /// [`Cell::close`], with what the tenure's journal can settle behind its last device round: the INVALIDATEs that the
    /// close settled by no coverage page, and those of `phase`, whatever their page holds. `None` where there is none in
    /// a cell that no removal record settled yet, where the named checkpoint does not stand whole ([`World::whole_cut`]),
    /// and where the tenure's suffix log does not answer.
    pub(super) fn close_holding(
        &mut self,
        serving: &Serving<'_>,
        counted: bool,
        phase: &[u8],
    ) -> Option<Held> {
        let own = (self.unsettled.iter()).filter(|(.., of)| *of == serving.tenure);
        let objects = own.map(|(n, ..)| *n).chain(phase.iter().copied());
        let mut objects: BTreeSet<u8> = objects.collect();
        self.close(serving, counted);
        objects.retain(|n| !self.invalidated.contains(n));
        let settled = (self.settled.iter()).any(|settled| !settled.read.is_empty());
        let reads = settled || !objects.is_empty();
        let (named, cut) = self.world.whole_cut().filter(|_| reads)?;
        let checkpoint = (self.world.shard, named);
        let log = (serving.storage).with_suffix(|log| (log.pending_records() > 0, log.durable()));
        let (pending, end) = log.ok()?;
        let fills = self.world.journaled_fills(serving);
        let late = |unit: &u32| fills.iter().any(|(_, lsn, of)| *lsn >= end && of == unit);
        let resident = serving.resident().into_iter().map(|(_, unit)| unit as u32);
        Some(Held {
            tenure: serving.tenure,
            objects,
            cut,
            rows: checkpoint_entries(serving.storage, &self.world.a.media, checkpoint),
            resident: resident.filter(|unit| !late(unit)).collect(),
            pending,
        })
    }

    /// Settles `held` by the tenure's journal as it stands on the media ([`left_by`]). Each removed entry of a held
    /// object takes its INVALIDATE as unanswered with its removal record. Each inserted entry that stands joins the
    /// checkpoint's cut under its own label, and of a held object the history also holds that the INVALIDATE left it in
    /// place.
    ///
    /// Returns `None` and changes nothing, so that each held object stays retained, where the read is not whole, where it
    /// lacks an entry that the tenure held by a durable record, coverage apart, so that the journal lost one, where it
    /// leaves an entry that the tenure no longer held with no record pending, where the record's last suffix is not the
    /// tenure's own, where a later tenure activated already, and where the history does not tell an entry's label.
    pub(super) fn settle_by_journal(&mut self, held: Option<Held>) -> Option<()> {
        let (held, record) = (held?, self.record_read());
        let (tenure, cut) = (held.tenure, held.cut);
        let chain = record.ancestry.as_slice();
        let own = (chain.last()).is_some_and(|last| tenure_of(last.session) == tenure);
        let later =
            |event: &Event| matches!(event, Event::Activate { tenure: of, .. } if *of > tenure);
        if !own || self.world.events.iter().any(later) {
            return None;
        }
        let unit = |lsn| self.world.unit(block_unit(lsn));
        let left = left_by(self.world.shard, &held.rows, (record.cut, chain), unit)?;
        let labelled = |entries: Vec<CaptureEntry>| -> Option<Vec<_>> {
            let label = |entry: CaptureEntry| {
                let captured = held.rows.contains(&entry).then_some(cut);
                let (n, label) = self.world.label_of(&entry, captured)?;
                Some((n, label, entry))
            };
            entries.into_iter().map(label).collect()
        };
        let (standing, mut gone) = (labelled(left.standing)?, labelled(left.gone)?);
        let uncovered = standing
            .iter()
            .filter(|(n, ..)| !self.invalidated.contains(n));
        let units: BTreeSet<u32> = uncovered.map(|(.., entry)| payload_unit(entry)).collect();
        let more = units.len() > held.resident.len() && !held.pending;
        if more || !held.resident.is_subset(&units) {
            return None;
        }
        gone.retain(|(n, label, _)| {
            !(standing.iter()).any(|(of, under, _)| (of, under) == (n, label))
        });
        let unanswered = |n, label, left| Event::Unanswered {
            n,
            label,
            tenure,
            left: Some(left),
        };
        let settled = self.settled.get_or_insert_default();
        let mut events = Vec::new();
        for (n, label, entry) in &gone {
            let frozen = entry.allocation;
            let removed = unanswered(*n, *label, Left::Removed { frozen });
            events.extend(held.objects.contains(n).then_some(removed));
            if !standing.iter().any(|(of, ..)| of == n) && self.invalidated.insert(*n) {
                settled.absent.insert(*n);
            }
        }
        if !events.is_empty() || !settled.read.is_empty() {
            settled.read.insert(tenure);
        }
        for (n, label, entry) in &standing {
            let row = |event: &Event| matches!(event, Event::Captured { n: of, label: under, cut: from, .. } if (of, under, *from) == (n, label, cut));
            let (unit, version) = (payload_unit(entry), entry.version);
            if !self.world.events.iter().any(row) {
                events.push(Event::Captured {
                    n: *n,
                    label: *label,
                    units: (unit, unit),
                    cut,
                    version,
                });
            }
            let refilled = held.objects.contains(n) && !held.rows.contains(entry);
            events.extend(refilled.then(|| unanswered(*n, *label, Left::Neither)));
        }
        self.world.events.extend(events);
        let gone = gone.into_iter().map(|(n, label, _)| (n, label, tenure));
        settled.gone.extend(gone);
        Some(())
    }

    /// Whether `tenure` may not hold object `n` under `label`: the journal of a tenure ahead of it left the entry
    /// removed. The oracle fails a history that publishes a label twice, so no later tenure brings the label back.
    fn gone(&self, (n, label): (u8, Label), tenure: Tenure) -> bool {
        let mut gone = self.settled.iter().flat_map(|settled| &settled.gone);
        gone.any(|&(of, under, lost)| (of, under) == (n, label) && lost < tenure)
    }

    /// Whether a row of the history from `from` on shows a tenure with an entry that is gone, of `object` where it names
    /// one: a restore of it, a capture of it in a checkpoint that the tenure published, or a GET that found it, whatever
    /// of its bytes the GET handed out.
    pub(super) fn revived(&self, from: usize, object: Option<u8>) -> bool {
        let publisher = |cut: CutId| {
            let named = self.world.cuts.iter().find(|(_, of)| *of == cut);
            named.map(|(named, _)| tenure_of(named.session))
        };
        self.world.events[from..].iter().any(|event| {
            let (n, label, tenure) = match event {
                Event::Captured { n, label, cut, .. } => (n, label, publisher(*cut)),
                Event::Restore {
                    n, label, tenure, ..
                } => (n, label, Some(*tenure)),
                Event::Read {
                    n,
                    tenure,
                    answer:
                        Answer::Hit(label, _)
                        | Answer::Cut(label, _)
                        | Answer::Failed(label, _)
                        | Answer::Unreadable(label),
                    ..
                } => (n, label, Some(*tenure)),
                _ => return false,
            };
            let gone = tenure.is_some_and(|tenure| self.gone((*n, *label), tenure));
            gone && object.is_none_or(|of| of == *n)
        })
    }

    /// Whether another tenure followed one whose journal was not read to its end, behind the first tenure whose journal
    /// settled an INVALIDATE by its removal record. The set that the follower owes can then lack a FILL of it, so no pass
    /// stands.
    pub(super) fn unread(&self) -> bool {
        let read = self.settled.iter().flat_map(|settled| &settled.read);
        let Some(first) = read.clone().next() else {
            return false;
        };
        let later = self.world.events.iter().filter_map(|event| match event {
            Event::Activate { tenure, .. } => Some(tenure).filter(|of| *of > first),
            _ => None,
        });
        let mut later: BTreeSet<&Tenure> = later.collect();
        later.pop_last();
        !later.is_subset(&read.collect())
    }

    /// The rows of object `n` under the cut that `tenure`'s activation names, counted: those whose entry is gone, then
    /// those that a coverage of the object excludes by their version, then those that the load owes. `None` where no
    /// journal settled the cell, and where the cut holds no row of the object.
    pub(super) fn rows_of(&self, tenure: Tenure, n: u8) -> Option<[usize; 3]> {
        let settled = self.settled.as_ref()?;
        let (cut, events) = (self.activated_cut(tenure)?, &self.world.events);
        let covered = self.invalidated.contains(&n) && !settled.absent.contains(&n);
        let mut rows = [0; 3];
        for event in events {
            let &Event::Captured {
                n: of,
                label,
                cut: under,
                version,
                ..
            } = event
            else {
                continue;
            };
            if (of, under) == (n, cut) {
                let version = crate::storage::CacheVersion(version);
                let reached = version.0 == 0 || super::super::interval().contains(version);
                let excluded = self.saturated.contains(&n) || covered && reached;
                let gone = self.gone((n, label), tenure);
                rows[if gone { 0 } else { 2 - usize::from(excluded) }] += 1;
            }
        }
        (rows != [0; 3]).then_some(rows)
    }
}
