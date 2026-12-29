use super::super::budget::WorkBudget;
use super::super::device::{Buffer, DeviceRange, Disk, IO_UNIT, Refusal};
use super::super::os::Platform;
use super::super::reserve::ReserveError;
use super::super::tail_page::{
    OpenPage, TAIL_ROWS, TailPlace, TailPromise, page_identity, settle_tail_unit,
};
use super::super::word;
use super::attach::Volume;
use super::write::{Ending, Member, Run, RunState, WriteSet};
use crate::failover::serving::Token;

const UNIT: u32 = IO_UNIT as u32;

pub(super) struct Page {
    place: TailPlace,
    start: u64,
    rows: OpenPage,
    since_us: u64,
}

#[derive(Debug, Clone, Copy)]
struct Settle {
    place: TailPlace,
    unjoined: u8,
    failed: bool,
}

pub(super) struct Tails {
    newest: Option<u32>,
    live: usize,
    settles: Vec<Settle>,
    refused: bool,
    now_us: u64,
    leaves: bool,
}

impl Tails {
    pub(super) fn new(runs: usize) -> Self {
        Self {
            newest: None,
            live: 0,
            settles: Vec::with_capacity(runs),
            refused: false,
            now_us: 0,
            leaves: false,
        }
    }

    pub(super) fn bytes(runs: usize) -> usize {
        runs.saturating_mul(size_of::<Settle>())
    }
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    pub(crate) fn join_tail(
        &mut self,
        set: WriteSet,
        tail: &[u8],
        promise: &mut Option<TailPromise<'s>>,
    ) -> Result<(), Refusal> {
        let Some(record) = self.writes.get(set.slot, set.generation) else {
            return Err(Refusal::Closed);
        };
        if let Some(refusal) = record.flush_refusal.refusal() {
            return Err(refusal);
        }
        if self.closed {
            return Err(Refusal::Closed);
        }
        if self.lost || self.table.recorded_loss() {
            return Err(Refusal::DeviceLost);
        }
        let (id, token) = (record.id, record.authority);
        let joined = match self.open_page(token) {
            Some(index) => self.push_row(index, id.record_tag(), tail).then_some(index),
            None => None,
        };
        let index = match joined {
            Some(index) => index,
            None => {
                let index = self.begin_page(token, promise)?;
                let pushed = self.push_row(index, id.record_tag(), tail);
                assert!(pushed, "an empty page holds one row");
                index
            }
        };
        let run = &mut self.runs[index as usize];
        let Some(page) = run.page.as_mut() else {
            unreachable!("the row above went into this run's page")
        };
        let Some(record) = self.writes.get_mut(set.slot, set.generation) else {
            unreachable!("the set was read above")
        };
        if record.progress.outstanding_commands == 0 {
            // SAFETY: `begin_fill` asserted the set's slot is below this storage's `O`.
            let slot_word = unsafe { self.storage.pool().slot_word(id.slot().0) };
            assert!(
                word::install(slot_word, id.incarnation(), 1),
                "a filling slot's count is nonzero or its word names another object"
            );
        }
        record.progress.outstanding_commands += 1;
        record.progress.outstanding_units += 1;
        record.progress.submitted_units += 1;
        run.members.push(Member {
            set,
            incarnation: id.incarnation(),
            units: 1,
            start: page.start,
        });
        self.storage.pool().tail_places().join(id, page.place);
        drop(promise.take());
        Ok(())
    }

    fn open_page(&self, token: Option<Token>) -> Option<u32> {
        self.tails.newest.filter(|&index| {
            let run = &self.runs[index as usize];
            run.state == RunState::Open && run.page.is_some() && run.token == token
        })
    }

    fn push_row(&mut self, index: u32, word: u64, tail: &[u8]) -> bool {
        let run = &mut self.runs[index as usize];
        let (Some(page), Some(buffer)) = (run.page.as_mut(), run.buffer.as_mut()) else {
            unreachable!("an open page lies in its run's buffer")
        };
        let at = (page.start - run.start) as usize;
        let bytes = &mut buffer.bytes_mut()[at..at + IO_UNIT];
        let pushed = page.rows.push(&self.record, bytes, word, tail);
        if !pushed {
            self.tails.newest = None;
        }
        pushed
    }

    fn begin_page(
        &mut self,
        token: Option<Token>,
        promise: &mut Option<TailPromise<'s>>,
    ) -> Result<u32, Refusal> {
        let full = Refusal::TableFull {
            abandoned: self.table.report().abandoned,
        };
        if self.tails.refused
            || self.idle_runs.is_empty()
            || self.write_room() == 0
            || self.tails.live == self.tails.settles.capacity()
        {
            return Err(full);
        }
        let Ok(buffer) = self.acquire_fill_buffer(self.write_join.max(UNIT) / UNIT) else {
            return Err(full);
        };
        let mut budget = WorkBudget::new(2 * self.storage.pool().image.extent_bound + 2);
        let place = match self.storage.open_tail_unit(TAIL_ROWS, promise, &mut budget) {
            Ok(place) => place,
            Err(refusal) => {
                self.tails.refused = true;
                return Err(match refusal {
                    ReserveError::Closed | ReserveError::Withdrawn | ReserveError::TornDown => {
                        Refusal::Closed
                    }
                    ReserveError::WritesFailed => Refusal::OutOfCapacity,
                    _ => full,
                });
            }
        };
        self.tails.live += 1;
        let Some(range) = self.descriptor.device_range(place.unit(), 0, UNIT) else {
            unreachable!("the allocator places a unit inside the volume")
        };
        let index = match self.adjoining_run(range, token) {
            Some(index) => {
                self.runs[index as usize].len += UNIT;
                if self.segment_end == range.start() {
                    self.segment_end = range.end();
                }
                index
            }
            None => self.run_of_a_page(buffer, range, token),
        };
        self.runs[index as usize].page = Some(Page {
            place,
            start: range.start(),
            rows: OpenPage::default(),
            since_us: self.tails.now_us,
        });
        self.tails.newest = Some(index);
        Ok(index)
    }

    fn adjoining_run(&self, range: DeviceRange, token: Option<Token>) -> Option<u32> {
        self.open_runs.iter().copied().find(|&index| {
            let run = &self.runs[index as usize];
            let len = run.len + UNIT;
            run.state == RunState::Open
                && run.page.is_none()
                && run.token == token
                && run.start + u64::from(run.len) == range.start()
                && len <= self.class_join(run.small)
                && (run.buffer.as_ref()).is_some_and(|held| held.capacity() >= len as usize)
        })
    }

    fn run_of_a_page(
        &mut self,
        buffer: Buffer<'a>,
        range: DeviceRange,
        token: Option<Token>,
    ) -> u32 {
        let Some(index) = self.idle_runs.pop() else {
            unreachable!("the page's check found an idle run")
        };
        let run = &mut self.runs[index as usize];
        *run = Run {
            state: RunState::Open,
            buffer: Some(buffer),
            token,
            start: range.start(),
            len: UNIT,
            small: true,
            members: std::mem::take(&mut run.members),
            page: None,
        };
        self.open_runs.push_back(index);
        self.write_held += 1;
        index
    }

    pub(super) fn seal_page(&self, index: u32, buffer: &mut Buffer<'a>) {
        let run = &self.runs[index as usize];
        let Some(page) = &run.page else {
            return;
        };
        let at = (page.start - run.start) as usize;
        let identity = page_identity(page.place, self.session);
        let bytes = &mut buffer.bytes_mut()[at..at + IO_UNIT];
        page.rows.seal(self.crc, &self.record, &identity, bytes);
    }

    pub(super) fn held_page(&self) -> Option<u32> {
        let index = self.tails.newest.filter(|_| !self.tails.leaves)?;
        let run = &self.runs[index as usize];
        let page = run.page.as_ref().filter(|_| run.state == RunState::Open)?;
        let due = page.since_us.saturating_add(self.page_wait_us);
        let waits = self.tails.now_us < due && !page.rows.is_full(&self.record);
        (waits && self.open_runs.back() == Some(&index)).then_some(index)
    }

    pub(super) fn tails_at(&mut self, now_us: u64) {
        self.tails.now_us = now_us;
    }

    pub(crate) fn end_page_waits(&mut self) {
        self.tails.leaves = true;
    }

    pub(super) fn turn_of_tails(&mut self) {
        self.tails.refused = false;
        self.settle_tails(false);
    }

    pub(super) fn cut_page(&mut self, index: u32) {
        let run = &mut self.runs[index as usize];
        let held = run.start..run.start + u64::from(run.len);
        if let Some(page) = run.page.take_if(|page| !held.contains(&page.start)) {
            self.end_page(page, Ending::Refused);
        }
    }

    pub(super) fn end_page(&mut self, page: Page, ending: Ending) {
        self.tails.settles.push(Settle {
            place: page.place,
            unjoined: TAIL_ROWS - page.rows.rows(),
            failed: ending == Ending::Device,
        });
    }

    pub(super) fn settle_tails(&mut self, waits: bool) {
        if self.tails.settles.is_empty() {
            return;
        }
        let Some(pool) = self.storage.live_pool() else {
            return;
        };
        let taken = match waits {
            true => pool.lock(),
            false => pool.try_lock_quiet().ok(),
        };
        let Some(access) = taken else {
            return;
        };
        let mut access = access.poison_on_unwind();
        for settle in self.tails.settles.drain(..) {
            let (place, unjoined, failed) = (settle.place, settle.unjoined, settle.failed);
            settle_tail_unit(&mut access.tables(), pool, place, unjoined, failed);
            self.tails.live -= 1;
        }
        access.release();
    }
}
