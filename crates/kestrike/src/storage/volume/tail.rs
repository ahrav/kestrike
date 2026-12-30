use std::sync::atomic::Ordering;

use super::super::Storage;
use super::super::allocation::AllocationId;
use super::super::budget::WorkBudget;
use super::super::capture::PoisonOnUnwind;
use super::super::device::{Buffer, DeviceRange, Disk, IO_UNIT, Refusal};
use super::super::fill;
use super::super::lease::{ReadRight, release_right};
use super::super::os::Platform;
use super::super::owner::Pool;
use super::super::remove::RemoveError;
use super::super::reserve::ReserveError;
use super::super::tail_page::{
    OpenPage, TAIL_ROWS, TailPlace, TailPromise, page_identity, settle_tail_unit,
};
use super::super::word;
use super::attach::Volume;
use super::write::{Ending, Member, Run, RunState, WriteSet};
use crate::failover::serving::Token;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Tally {
    pub(crate) rows: [u64; TAIL_ROWS as usize + 1],
    pub(crate) full: u64,
    pub(crate) timed: u64,
    pub(crate) stopped: u64,
    pub(crate) sent_early: u64,
    pub(crate) failed: u64,
    pub(crate) answered_ahead: u64,
    pub(crate) waited: u64,
    pub(crate) no_place: u64,
    pub(crate) list_full: u64,
    pub(crate) listed_most: u64,
}

impl Tally {
    const NONE: Self = Self {
        rows: [0; TAIL_ROWS as usize + 1],
        full: 0,
        timed: 0,
        stopped: 0,
        sent_early: 0,
        failed: 0,
        answered_ahead: 0,
        waited: 0,
        no_place: 0,
        list_full: 0,
        listed_most: 0,
    };
}

thread_local! {
    static TALLY: std::cell::RefCell<Tally> = const { std::cell::RefCell::new(Tally::NONE) };
}

fn tallied(count: impl FnOnce(&mut Tally)) {
    TALLY.with_borrow_mut(count);
}

#[cfg(any(test, feature = "measure"))]
pub(crate) fn take_tally() -> Tally {
    TALLY.replace(Tally::NONE)
}

#[cfg(test)]
thread_local! {
    pub(super) static FAIL_PAGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const ANSWERED_ROOM: usize = 4 * TAIL_ROWS as usize;
pub(super) const RECORD_WAIT_US: u64 = 50_000;
const LEAVE_WORK: usize = 1 << 12;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Open,
    Landed { until_us: u64 },
    Lost,
}

struct Answered<'s, P: Platform> {
    place: TailPlace,
    id: AllocationId,
    held: Option<Held<'s, P>>,
    fate: Fate,
}

struct Held<'s, P: Platform> {
    right: ReadRight<'s, P>,
    fingerprint: u64,
}

pub(super) struct Tails<'s, P: Platform> {
    answered: Vec<Answered<'s, P>>,
    ended: usize,
    newest: Option<u32>,
    live: usize,
    settles: Vec<Settle>,
    refused: bool,
    now_us: u64,
    leaves: bool,
}

impl<P: Platform> Tails<'_, P> {
    pub(super) fn new(runs: usize) -> Self {
        Self {
            answered: Vec::with_capacity(match runs {
                0 => 0,
                _ => ANSWERED_ROOM,
            }),
            ended: 0,
            newest: None,
            live: 0,
            settles: Vec::with_capacity(runs),
            refused: false,
            now_us: 0,
            leaves: false,
        }
    }

    pub(super) fn bytes(runs: usize) -> usize {
        let answered = match runs {
            0 => 0,
            _ => ANSWERED_ROOM * size_of::<Answered<'_, P>>(),
        };
        runs.saturating_mul(size_of::<Settle>())
            .saturating_add(answered)
    }
}

fn leave_index<P: Platform>(storage: &Storage<P>, entry: &Answered<'_, P>) -> bool {
    let Some(Held { right, fingerprint }) = &entry.held else {
        return true;
    };
    let mut budget = WorkBudget::new(LEAVE_WORK);
    match storage.remove_exact(*fingerprint, right.id(), (false, None), 1, &mut budget) {
        Ok(retirement) => {
            retirement.record();
            true
        }
        Err(refused) => !matches!(
            refused,
            RemoveError::Contended | RemoveError::BudgetExhausted | RemoveError::History
        ),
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
        self.answer_row(set);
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
        let pushed = page.rows.push(bytes, word, tail);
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
        let units = match self.page_wait_us {
            0 => self.write_join.max(UNIT) / UNIT,
            _ => 1,
        };
        let Ok(buffer) = self.acquire_fill_buffer(units) else {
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
        if self.page_wait_us > 0 {
            return None;
        }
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
        let timed = self.tails.now_us >= page.since_us.saturating_add(self.page_wait_us);
        tallied(|tally| {
            let reason = match (page.rows.is_full(), self.tails.leaves, timed) {
                (true, ..) => &mut tally.full,
                (_, true, _) => &mut tally.stopped,
                (.., true) => &mut tally.timed,
                _ => &mut tally.sent_early,
            };
            *reason += 1;
        });
        let identity = page_identity(page.place, self.session);
        let bytes = &mut buffer.bytes_mut()[at..at + IO_UNIT];
        page.rows.seal(self.crc, &identity, bytes);
    }

    pub(super) fn held_page(&self) -> Option<u32> {
        let index = self.tails.newest.filter(|_| !self.tails.leaves)?;
        let run = &self.runs[index as usize];
        let page = run.page.as_ref().filter(|_| run.state == RunState::Open)?;
        let due = page.since_us.saturating_add(self.page_wait_us);
        let waits = self.tails.now_us < due && !page.rows.is_full();
        waits.then_some(index)
    }

    pub(super) fn page_stands_last(&mut self) -> Option<u32> {
        let index = self.held_page()?;
        if self.open_runs.back() != Some(&index) {
            self.open_runs.retain(|&at| at != index);
            self.open_runs.push_back(index);
        }
        Some(index)
    }

    pub(super) fn tails_at(&mut self, now_us: u64) {
        self.tails.now_us = now_us;
    }

    pub(crate) fn page_waits(&mut self, waits: bool) {
        self.tails.leaves = !waits;
    }

    pub(super) fn turn_of_tails(&mut self) {
        self.tails.refused = false;
        self.settle_answered();
        self.settle_tails(false);
    }

    pub(super) fn cut_page(&mut self, index: u32) {
        let run = &mut self.runs[index as usize];
        let held = run.start..run.start + u64::from(run.len);
        if let Some(page) = run.page.take_if(|page| !held.contains(&page.start)) {
            self.end_page(page, Ending::Refused);
        }
    }

    pub(super) fn answer_row(&mut self, set: WriteSet) {
        let Some(record) = self.writes.get(set.slot, set.generation) else {
            return;
        };
        let (id, progress) = (record.id, record.progress);
        let row_alone = progress.completed_units + 1 == progress.len_units
            && progress.outstanding_commands == 1
            && !progress.failed;
        let departed = fill::ended(record.attempt.load(Ordering::Relaxed), record.serial);
        if self.page_wait_us == 0 || !row_alone || departed {
            return;
        }
        if self.tails.answered.len() >= ANSWERED_ROOM {
            tallied(|tally| tally.list_full += 1);
            return;
        }
        if !self.storage.pool().kept().has_place(id.slot_index()) {
            tallied(|tally| tally.no_place += 1);
            return;
        }
        let row = |run: &mut Run<'a>| {
            let page = run.page.as_ref()?;
            let at = (run.members.iter())
                .position(|member| member.set == set && member.start == page.start)?;
            let place = page.place;
            run.members.swap_remove(at);
            Some(place)
        };
        let newest = (self.tails.newest).and_then(|index| row(&mut self.runs[index as usize]));
        let Some(place) = newest.or_else(|| self.runs.iter_mut().find_map(row)) else {
            return;
        };
        let Some(record) = self.writes.get_mut(set.slot, set.generation) else {
            unreachable!("the set was read above")
        };
        record.progress.outstanding_commands = 0;
        record.progress.outstanding_units = 0;
        record.progress.submitted_units -= 1;
        record.progress.len_units -= 1;
        self.write_ends += 1;
        release_right(self.storage, id);
        self.storage.pool().tail_places().answer(id.slot_index());
        self.tails.answered.push(Answered {
            place,
            id,
            held: None,
            fate: Fate::Open,
        });
        let listed = self.tails.answered.len() as u64;
        tallied(|tally| tally.listed_most = tally.listed_most.max(listed));
    }

    pub(in crate::storage) fn hold_answered(&mut self, right: ReadRight<'s, P>, fingerprint: u64) {
        let mut waiting = self.tails.answered.iter_mut().rev();
        let entry = (waiting.find(|entry| entry.id == right.id()))
            .expect("a slot marked as answered has an entry until its page ends");
        entry.held = Some(Held { right, fingerprint });
    }

    pub(in crate::storage) fn answered(&self) -> usize {
        let published = |entry: &&Answered<'_, P>| entry.held.is_some();
        self.tails.answered.iter().filter(published).count()
    }

    pub(crate) fn pages_stand(&self) -> bool {
        self.tails.live > 0 || !self.tails.answered.is_empty()
    }

    pub(super) fn carries_answered(&self, index: u32) -> bool {
        let page = self.runs[index as usize].page.as_ref();
        page.is_some_and(|page| (self.tails.answered.iter()).any(|entry| entry.place == page.place))
    }

    fn settle_answered(&mut self) {
        if self.tails.ended == 0 {
            return;
        }
        let Some(pool) = self.storage.live_pool() else {
            return;
        };
        let records = !self.closed && !self.lost;
        if records {
            self.record_landed(pool);
        }
        let storage = self.storage;
        let Tails {
            answered,
            ended,
            now_us,
            ..
        } = &mut self.tails;
        answered.retain(|entry| {
            let leaves = match entry.fate {
                Fate::Open => false,
                Fate::Landed { until_us } => !records || *now_us >= until_us,
                Fate::Lost => true,
            };
            let left = leaves && leave_index(storage, entry);
            *ended -= usize::from(left);
            !left
        });
    }

    fn record_landed(&mut self, pool: &Pool) {
        let Some(now) = self.storage.platform.now_ticks() else {
            return;
        };
        let Ok(mut capture) = pool.capture_membership_guard() else {
            return;
        };
        let Ok(access) = pool.try_lock_quiet() else {
            return;
        };
        let mut access = access.poison_on_unwind();
        let walk = PoisonOnUnwind(&mut capture);
        let Tails {
            answered, ended, ..
        } = &mut self.tails;
        answered.retain(|entry| {
            let landed = matches!(entry.fate, Fate::Landed { .. });
            let settled =
                landed && (pool.record_pending(walk.0, &mut access, (entry.id, now))).is_ok();
            *ended -= usize::from(settled);
            !settled
        });
        walk.returned();
        access.release();
    }

    pub(super) fn end_page(&mut self, page: Page, ending: Ending) {
        let landed = ending == Ending::Written;
        let rows = page.rows.rows();
        let of_page =
            |entry: &&Answered<'s, P>| entry.place == page.place && entry.fate == Fate::Open;
        let ahead = self.tails.answered.iter().filter(of_page).count() as u64;
        tallied(|tally| {
            tally.rows[usize::from(rows)] += 1;
            tally.failed += u64::from(!landed);
            tally.answered_ahead += ahead;
            tally.waited += u64::from(rows) - ahead;
        });
        let places = self.storage.pool().tail_places();
        let Tails {
            answered,
            ended,
            now_us,
            ..
        } = &mut self.tails;
        let fate = match landed {
            true => Fate::Landed {
                until_us: now_us.saturating_add(RECORD_WAIT_US),
            },
            false => Fate::Lost,
        };
        answered.retain_mut(|entry| {
            if entry.place != page.place || entry.fate != Fate::Open {
                return true;
            }
            if entry.held.is_none() {
                places.end_row(entry.id.slot_index(), page.place, landed);
                return false;
            }
            entry.fate = fate;
            *ended += 1;
            true
        });
        self.tails.settles.push(Settle {
            place: page.place,
            unjoined: TAIL_ROWS - page.rows.rows(),
            failed: ending == Ending::Device,
        });
    }

    pub(super) fn settle_released(&mut self) {
        self.settle_answered();
        self.settle_tails(true);
    }

    fn settle_tails(&mut self, waits: bool) {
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
