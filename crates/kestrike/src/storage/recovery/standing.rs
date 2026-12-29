//! The standing of a tenure's members in its checkpoints: which row each member holds from pass to pass, which data
//! units changed at which capture, and what each checkpoint slot's units hold on the medium.
//!
//! A pass over a standing writes the data units whose rows changed behind the capture that its slot holds whole, and
//! leaves every other unit of the slot as the earlier pass of this tenure wrote it and read it back. The checkpoint
//! stays dense: each data unit but the last holds [`ROWS`] rows.
//!
//! Invariants owned by this module:
//!
//! - ROW-WHILE-RESIDENT: a member keeps its row while it stands in every cut. A member that leaves gives its row to a
//!   member that joined behind the last pass, in the order of the cut, or to the member of the highest row where none
//!   is left. So the members that joined between two passes stand side by side, and an eviction in the order of
//!   arrival takes its victims from few units.
//! - DUE-WHERE-CHANGED: a data unit is due at capture `c` in slot `k` unless `k` holds a capture `w` whole and no
//!   row of the unit changed behind `w`. A row's bytes follow from its member's allocation, since a slot's incarnation
//!   names one binding, but for the read mark, which a unit that is not due keeps as its writer read it.
//! - WHOLE-BEHIND-READ-BACK: a slot holds a capture whole from the read-back of its last due unit
//!   ([`Standing::landed`]) until the next pass that takes the slot. A pass that ends ahead of it leaves the slot
//!   holding none, so the next pass writes each of its units.
//! - AGE-BOUND: the capture that names a unit and the capture that wrote it lie at most [`AGE_MAX`] apart. A unit at
//!   that distance is due.
//! - RUNS-BOUND: a pass's due data units lie in no more runs of [`RUN`] units than the slot's data units do. Due
//!   units at most [`GAP`] units apart take the units between them, and a pass whose due units still lie in more
//!   runs writes each unit. So on a device whose command carries [`RUN`] units a pass asks no more commands for its
//!   data units than a pass that writes each, and at most twice as many where a command carries twice the units.
//!   Unit 0 and an index unit take a command of their own where no due unit stands beside them.

use crate::failover::records::UNIT_ENTRIES;
use crate::storage::allocation::AllocationId;

use super::checkpoint::Singles;

const ROWS: usize = UNIT_ENTRIES as usize;

/// A row with no member, and a pool slot whose last member stood in no pass.
const NONE: u32 = u32::MAX;

/// The most captures between the one that names a unit and the one that wrote it.
pub(crate) const AGE_MAX: u32 = u8::MAX as u32;

/// The units one write command of a pass carries on the device kind whose commands carry the fewest.
const RUN: usize = 32;

/// The most units between two due units that a pass writes with them: a run cut there costs a write and a read-back
/// command more, and the units between cost their bytes of the pass's share.
const GAP: usize = 8;

/// Joins the due units of `due` that lie at most [`GAP`] units apart, and names each unit due where the due units
/// then lie in more runs of [`RUN`] units than all of them do (RUNS-BOUND). Returns whether they lie in more than
/// three quarters as many.
fn joined(due: &mut [bool]) -> bool {
    let mut last = None;
    for unit in 0..due.len() {
        if !due[unit] {
            continue;
        }
        if let Some(last) = last.filter(|last| unit - last <= GAP + 1) {
            due[last..unit].fill(true);
        }
        last = Some(unit);
    }
    let stretches = due.chunk_by(|a, b| a == b).filter(|stretch| stretch[0]);
    let runs: usize = stretches.map(|stretch| stretch.len().div_ceil(RUN)).sum();
    let most = due.len().div_ceil(RUN);
    if runs > most {
        due.fill(true);
    }
    runs * 4 > most * 3
}

/// What one checkpoint slot's data units hold: the capture that wrote each, and the capture they hold whole.
#[derive(Debug, Default)]
struct Image {
    writers: Vec<u32>,
    whole: Option<u32>,
}

#[derive(Debug, Default)]
pub(crate) struct Standing {
    /// The session whose passes the standing holds; a pass of another session starts it anew.
    session: u64,
    /// By pool slot, the incarnation the slot held at the last pass and the row it stands in.
    held: Vec<(u32, u32)>,
    rows: usize,
    /// By data unit, the last capture at which one of its rows changed.
    changed: Vec<u32>,
    images: Vec<Image>,
    /// The checkpoint slot and the capture of the pass whose due units [`due`](Self::due) named last.
    staged: Option<(u32, u32)>,
    /// The units that pass writes, unit 0 and its index units among them.
    written: usize,
    /// Whether that pass's due data units lay in more than three quarters of the runs that RUNS-BOUND gives them.
    near: bool,
}

impl Standing {
    /// Takes checkpoint slot `slot` for a pass of `session`: the slot holds no capture whole until
    /// [`landed`](Self::landed). Returns the capture it held whole.
    pub(super) fn take(&mut self, session: u64, slot: u32) -> Option<u32> {
        if self.session != session {
            *self = Self {
                session,
                ..Self::default()
            };
        }
        let slot = slot as usize;
        if slot >= self.images.len() {
            self.images.resize_with(slot + 1, Image::default);
        }
        self.staged = None;
        self.images[slot].whole.take()
    }

    /// Gives each member of `cut` its row at capture `capture`, and returns the member of each row by its place in the
    /// cut's order (ROW-WHILE-RESIDENT).
    pub(super) fn place(&mut self, cut: &Singles<'_>, capture: u32) -> Vec<u32> {
        let mut rows = vec![NONE; self.rows];
        let mut joined = Vec::new();
        for (at, allocation) in (0..).zip(cut.allocations()) {
            let id = AllocationId::of_record_tag(allocation);
            if id.slot_index() >= self.held.len() {
                self.held.resize(id.slot_index() + 1, (0, NONE));
            }
            let (incarnation, row) = self.held[id.slot_index()];
            match rows.get_mut(row as usize) {
                Some(stands) if incarnation == id.incarnation() && *stands == NONE => *stands = at,
                _ => joined.push(at),
            }
        }
        let mut joined = joined.into_iter();
        let mut row = 0;
        while row < rows.len() {
            if rows[row] == NONE
                && let Some(at) = joined
                    .next()
                    .or_else(|| self.highest(&mut rows, row, capture))
            {
                rows[row] = at;
                self.stand(cut.allocation(at), row, capture);
            }
            row += 1;
        }
        for at in joined {
            self.stand(cut.allocation(at), rows.len(), capture);
            rows.push(at);
        }
        self.rows = rows.len();
        self.changed.truncate(self.rows.div_ceil(ROWS));
        rows
    }

    /// Ends the rows behind `row` at the highest one that holds a member, and returns that member.
    fn highest(&mut self, rows: &mut Vec<u32>, row: usize, capture: u32) -> Option<u32> {
        while rows.len() > row {
            let member = rows.pop()?;
            self.change(rows.len(), capture);
            if member != NONE {
                return Some(member);
            }
        }
        None
    }

    fn stand(&mut self, allocation: u64, row: usize, capture: u32) {
        let id = AllocationId::of_record_tag(allocation);
        self.held[id.slot_index()] = (id.incarnation(), row as u32);
        self.change(row, capture);
    }

    /// Records that a row of data unit `row / ROWS` changed at `capture`.
    fn change(&mut self, row: usize, capture: u32) {
        let unit = row / ROWS;
        if unit >= self.changed.len() {
            self.changed.resize(unit + 1, 0);
        }
        self.changed[unit] = capture;
    }

    /// Whether the pass of capture `capture` into checkpoint slot `slot`, which held capture `whole` whole, writes each
    /// data unit (DUE-WHERE-CHANGED, AGE-BOUND, RUNS-BOUND). The pass writes `beside` units more: unit 0 and its index
    /// units.
    pub(super) fn due(
        &mut self,
        (slot, capture): (u32, u32),
        whole: Option<u32>,
        beside: usize,
    ) -> Vec<bool> {
        self.staged = Some((slot, capture));
        let image = &mut self.images[slot as usize];
        let held = image.writers.len();
        image.writers.resize(self.changed.len(), capture);
        let units = image.writers.iter().zip(&self.changed).enumerate();
        let stands = |(unit, (writer, &changed)): (usize, (&u32, &u32))| {
            unit < held
                && whole.is_some_and(|whole| changed <= whole)
                && capture - writer <= AGE_MAX
        };
        let mut due: Vec<bool> = units.map(|unit| !stands(unit)).collect();
        self.near = joined(&mut due);
        for (writer, _) in image.writers.iter_mut().zip(&due).filter(|(_, due)| **due) {
            *writer = capture;
        }
        self.written = beside + due.iter().filter(|due| **due).count();
        due
    }

    /// How many captures behind `capture` each data unit of checkpoint slot `slot` was written.
    pub(super) fn ages(&self, slot: u32, capture: u32) -> impl Iterator<Item = u8> {
        let writers = self.images[slot as usize].writers.iter();
        writers.map(move |writer| (capture - writer) as u8)
    }

    /// Each unit that the pass of capture `capture` wrote into checkpoint slot `slot` read back equal: the slot holds
    /// the capture whole where [`due`](Self::due) named that pass's units. Returns whether it does.
    pub(crate) fn landed(&mut self, slot: u32, capture: u32) -> bool {
        let staged = self.staged.take() == Some((slot, capture));
        if staged {
            self.images[slot as usize].whole = Some(capture);
        }
        staged
    }

    /// The most units that the next pass is expected to write: twice as many as the last one wrote, which wrote what
    /// changed over two passes, so the count holds where twice as much changes ahead of the next. `None` where the
    /// next pass may write every unit: fewer than two slots hold a capture whole, or the last pass's due units lay in
    /// more than three quarters of the runs that RUNS-BOUND gives them.
    pub(crate) fn expected(&self) -> Option<u64> {
        let whole = self.images.iter().filter(|image| image.whole.is_some());
        (whole.count() >= 2 && !self.near).then_some(2 * self.written as u64)
    }
}
