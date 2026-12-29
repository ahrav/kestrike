//! The model checks whether cached lists agree with the store at rest.

use std::collections::{HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Order {
    Commit,
    Purge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Number {
    Highest,
    Sum,
    Rows,
    RowClock,
    FolderClock,
    FolderClockAbove,
    ReadClock,
    Folder,
    RowCommit,
    FolderCommit,
    Snapshot,
    RowDrawn,
    FolderDrawn,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum End {
    Before,
    Below,
    Read,
    Own,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Asks {
    Row,
    Number,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Shows {
    Every,
    Newest,
    Count,
    Names,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Reads {
    One,
    NumberThenRows,
    RowsThenNumber,
    PagesFirst,
    PagesLast,
    PagesTwice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum First {
    Any,
    Entered,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Named {
    No,
    Snapshot,
    Found,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Skips {
    Never,
    Read,
    Commit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Rules {
    pub(super) order: Order,
    pub(super) number: Number,
    pub(super) end: End,
    pub(super) asks: Asks,
    pub(super) shows: Shows,
    pub(super) reads: Reads,
    pub(super) skips: Skips,
    pub(super) kept: bool,
    pub(super) shown: bool,
    pub(super) light: bool,
    pub(super) enters: bool,
    pub(super) first: First,
    pub(super) named: Named,
    pub(super) behind: bool,
    pub(super) debts: bool,
    pub(super) skew: u8,
    pub(super) allowed: u8,
    pub(super) places: [u8; 2],
    pub(super) moves: bool,
    pub(super) both: bool,
    pub(super) ticks: u8,
    pub(super) others: u8,
    pub(super) silent: u8,
    pub(super) saves: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub(super) struct Row {
    value: u8,
    version: u8,
    list: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Store {
    rows: [Row; 2],
    marks: [[u8; 2]; 2],
    numbers: [u8; 2],
    commits: u8,
    drawn: u8,
    ended: u8,
    tick: u8,
    pub(super) debts: [u8; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) struct Slot {
    pub(super) value: u16,
    pub(super) version: u8,
    fence: u8,
}

impl Slot {
    pub(super) fn refuses(self, version: u8) -> bool {
        version < self.fence
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Way {
    Reading(u8),
    Held,
    Sent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Fill {
    pub(super) slot: u8,
    pub(super) version: u8,
    pub(super) value: u16,
    pub(super) way: Way,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Act {
    Write(u8),
    Delete(u8),
    Move(u8),
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Step {
    Fencing,
    Committing,
    Owing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Save {
    step: Step,
    act: Act,
    rows: [Row; 2],
    numbers: [u8; 2],
    drawn: u8,
    idle: bool,
    first: u8,
    pub(super) owed: [u8; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub(super) struct Process {
    pub(super) save: Option<Save>,
    pub(super) fill: Option<Fill>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct State {
    pub(super) store: Store,
    pub(super) slots: [Slot; SLOTS],
    pub(super) processes: [Process; 2],
    made: u8,
    values: u8,
    others: u8,
    silent: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Event {
    Save(u8, Act),
    Commit(u8),
    Fail(u8),
    Answer(u8, u8),
    Get(u8, u8),
    Read(u8),
    Put(u8),
    Publish(u8),
    End(u8),
    Other,
    Tick,
    Silent(u8),
    Pay(u8, u8),
}

const PRESENT: u16 = 1 << 10;
const SLOTS: usize = 10;
const NAMES: u8 = 2;
const NUMBER: u8 = 1;
const ROWS: [u8; 2] = [2, 4];
const AGAIN: u8 = 8;

impl Rules {
    fn steps(&self) -> &'static [u8] {
        match self.reads {
            Reads::One => &[1 | 2 | 4],
            Reads::NumberThenRows => &[1, 2 | 4],
            Reads::RowsThenNumber => &[2 | 4, 1],
            Reads::PagesFirst => &[1 | 2, 4],
            Reads::PagesLast => &[2, 4 | 1],
            Reads::PagesTwice => &[1, 2, 4, AGAIN],
        }
    }

    fn of_rows(&self) -> bool {
        use Number::{Highest, RowClock, RowCommit, RowDrawn, Rows, Sum};
        matches!(
            self.number,
            Highest | Sum | Rows | RowClock | RowCommit | RowDrawn
        )
    }

    fn stamped(&self) -> bool {
        use Number::{FolderClock, FolderClockAbove, ReadClock, RowClock};
        matches!(
            self.number,
            RowClock | FolderClock | FolderClockAbove | ReadClock
        )
    }

    fn clock(&self, store: &Store, process: usize) -> u8 {
        2 + store.tick + if process == 1 { self.skew } else { 0 }
    }

    pub(super) fn lists(&self) -> u8 {
        if self.moves || self.places.contains(&2) {
            2
        } else {
            1
        }
    }

    fn joined(&self, one: u8, other: u8) -> u8 {
        match self.number {
            Number::Sum | Number::Rows => one + other,
            _ => one.max(other),
        }
    }
}

impl Store {
    fn stands(&self, row: usize, list: u8) -> bool {
        self.rows[row].list == list + 1
    }

    fn part(&self, rules: &Rules, list: u8, row: usize) -> (u16, u8) {
        let at = self.rows[row];
        let stands = self.stands(row, list);
        let hidden = row == 0 && self.stands(1, list);
        let value = match rules.shows {
            Shows::Every if stands => u16::from(at.value) << (5 * row),
            Shows::Newest if stands && !hidden => at.value.into(),
            Shows::Count if stands => 1,
            Shows::Names if stands => 1 << row,
            _ => 0,
        };
        let number = if !stands {
            u8::from(rules.kept) * self.marks[usize::from(list)][row]
        } else if rules.shown && value == 0 {
            0
        } else if rules.number == Number::Rows {
            1
        } else {
            at.version
        };
        (value, number)
    }

    fn content(&self, rules: &Rules, list: u8) -> u16 {
        PRESENT + self.part(rules, list, 0).0 + self.part(rules, list, 1).0
    }

    fn number(&self, rules: &Rules, list: u8, process: usize) -> u8 {
        match rules.number {
            _ if rules.of_rows() => {
                let [one, other] = [0, 1].map(|row| self.part(rules, list, row).1);
                rules.joined(one, other)
            }
            Number::Snapshot => self.commits,
            Number::ReadClock => rules.clock(self, process),
            Number::Ended => self.ended,
            _ => self.numbers[usize::from(list)],
        }
    }
}

type Touch = (usize, u8, u8);

fn touches(rows: &[Row; 2], act: Act) -> Option<Vec<Touch>> {
    let at = |row: u8| (usize::from(row), rows[usize::from(row)].list);
    let there = |row: u8| Some(at(row)).filter(|(_, list)| *list != 0);
    Some(match act {
        Act::Write(row) => {
            let (row, list) = at(row);
            vec![(row, list, list.max(1))]
        }
        Act::Delete(row) => {
            let (row, list) = there(row)?;
            vec![(row, list, 0)]
        }
        Act::Move(row) => {
            let (row, list) = there(row)?;
            vec![(row, list, 3 - list)]
        }
        Act::Both => {
            let ((_, one), (_, other)) = (there(0)?, there(1)?);
            vec![(0, one, one), (1, other, other)]
        }
    })
}

fn raised(rules: &Rules, touched: &[Touch]) -> [bool; 2] {
    let mut lists = [false; 2];
    for (_, from, to) in touched {
        if rules.light && from == to {
            continue;
        }
        let from = if rules.enters && *to != 0 { to } else { from };
        for list in [from, to] {
            if *list != 0 {
                lists[usize::from(*list) - 1] = true;
            }
        }
    }
    lists
}

impl Store {
    fn after(mut self, rules: &Rules, save: &Save, values: u8, raises: [bool; 2]) -> (Self, u8) {
        let touched = touches(&self.rows, save.act).expect("the act can come");
        let mut written = 0;
        self.commits += 1;
        for (row, from, to) in touched {
            let old = self.rows[row];
            let version = match rules.number {
                Number::RowClock | Number::RowDrawn => save.drawn,
                Number::RowCommit => self.commits,
                _ if to == 0 && !rules.kept => old.version,
                _ => old.version + 1,
            };
            let value = match save.act {
                Act::Delete(_) => 0,
                Act::Move(_) => old.value,
                Act::Write(_) | Act::Both => {
                    written += 1;
                    values + written
                }
            };
            if from != to && from != 0 && rules.kept {
                self.marks[usize::from(from) - 1][row] = version;
            }
            if to != 0 {
                self.marks[usize::from(to) - 1][row] = 0;
            }
            self.rows[row] = Row {
                value,
                version,
                list: to,
            };
        }
        for (number, raises) in self.numbers.iter_mut().zip(raises) {
            *number = match rules.number {
                _ if !raises => *number,
                Number::Folder => *number + 1,
                Number::FolderCommit => self.commits,
                Number::FolderClock | Number::FolderDrawn => save.drawn,
                Number::FolderClockAbove => save.drawn.max(*number + 1),
                _ => *number,
            };
        }
        (self, values + written)
    }
}

impl State {
    pub(super) fn first(rules: Rules) -> Self {
        let row = |row: usize| Row {
            value: u8::from(rules.places[row] != 0) * (row as u8 + 1),
            version: rules.places[row].min(1),
            list: rules.places[row],
        };
        Self {
            store: Store {
                rows: [row(0), row(1)],
                marks: [[0; 2]; 2],
                numbers: [1; 2],
                commits: 1,
                drawn: 1,
                ended: 1,
                tick: 0,
                debts: [0; 2],
            },
            slots: [Slot::default(); SLOTS],
            processes: [Process::default(); 2],
            made: 0,
            values: 2,
            others: 0,
            silent: 0,
        }
    }

    pub(super) fn open(&self, list: u8) -> bool {
        let slot = self.slots[usize::from(list)];
        (self.processes.iter().filter_map(|process| process.fill))
            .any(|fill| fill.way == Way::Sent && fill.slot == list && !slot.refuses(fill.version))
    }

    fn purge(&mut self, list: u8, fence: u8) {
        let slot = &mut self.slots[usize::from(list)];
        slot.fence = slot.fence.max(fence);
        if slot.refuses(slot.version) {
            (slot.value, slot.version) = (0, 0);
        }
    }

    fn save(&mut self, rules: &Rules, at: usize, act: Act) -> Option<()> {
        let allowed = match act {
            Act::Move(_) => rules.moves,
            Act::Both => rules.both,
            _ => true,
        };
        if !allowed || self.processes[at].save.is_some() || self.made >= rules.saves {
            return None;
        }
        let touched = touches(&self.store.rows, act)?;
        let raises = raised(rules, &touched);
        let drawn = match rules.number {
            _ if rules.stamped() => rules.clock(&self.store, at),
            Number::RowDrawn | Number::FolderDrawn | Number::Ended => {
                if u16::from(self.store.drawn) >= u16::from(rules.saves) + 2 {
                    return None;
                }
                self.store.drawn += 1;
                self.store.drawn
            }
            _ => 0,
        };
        let mut save = Save {
            step: Step::Committing,
            act,
            rows: [Row::default(); 2],
            numbers: [0; 2],
            drawn,
            idle: false,
            first: 0,
            owed: [0; 2],
        };
        for (row, _, _) in &touched {
            save.rows[*row] = self.store.rows[*row];
        }
        let (after, _) = self.store.after(rules, &save, self.values, raises);
        save.idle = rules.skips == Skips::Read
            && (0..2).all(|list| self.store.content(rules, list) == after.content(rules, list));
        for list in 0..2 {
            let on = usize::from(list);
            if raises[on] {
                save.numbers[on] = self.store.number(rules, list, at);
            }
            if raises[on] && !save.idle && rules.order == Order::Purge {
                save.owed[on] = self.fence_of(rules, &save, (at, list), &after, rules.end);
            }
        }
        if save.owed != [0; 2] {
            save.step = Step::Fencing;
        }
        self.processes[at].save = Some(save);
        Some(())
    }

    fn fence_of(
        &self,
        rules: &Rules,
        save: &Save,
        (at, list): (usize, u8),
        after: &Store,
        end: End,
    ) -> u8 {
        if rules.number == Number::ReadClock {
            return rules.clock(&self.store, at) + rules.allowed + 1;
        }
        if rules.number == Number::Ended {
            return save.drawn;
        }
        match end {
            End::Before => self.store.number(rules, list, at) + 1,
            End::Below => after.number(rules, list, at),
            End::Read => save.numbers[usize::from(list)] + 1,
            End::Own => save.rows.iter().map(|row| row.version).max().unwrap_or(0) + 1,
        }
    }

    fn commit(&mut self, rules: &Rules, at: usize) -> Option<()> {
        let save = (self.processes[at].save).filter(|save| save.step == Step::Committing)?;
        self.processes[at].save = None;
        let Some(touched) = touches(&self.store.rows, save.act) else {
            return Some(());
        };
        let mut raises = raised(rules, &touched);
        let same = (touched.iter()).all(|(row, _, _)| save.rows[*row] == self.store.rows[*row]);
        let numbered = (0..2).all(|list| {
            let on = usize::from(list);
            !raises[on] || save.numbers[on] == self.store.number(rules, list, at)
        });
        if !same || rules.asks == Asks::Number && !numbered {
            return Some(());
        }
        if save.idle {
            raises = [false; 2];
        }
        if rules.skips == Skips::Commit {
            let (after, _) = self.store.after(rules, &save, self.values, raises);
            for list in 0..2 {
                raises[usize::from(list)] &=
                    self.store.content(rules, list) != after.content(rules, list);
            }
        }
        let (after, values) = self.store.after(rules, &save, self.values, raises);
        let mut owed = [0; 2];
        let end = match rules.order {
            Order::Commit => Some(rules.end),
            Order::Purge => rules.behind.then_some(End::Below),
        };
        for list in 0..2 {
            let on = usize::from(list);
            if let (true, Some(end)) = (raises[on], end) {
                owed[on] = self.fence_of(rules, &save, (at, list), &after, end);
            }
        }
        (self.store, self.values) = (after, values);
        self.made += 1;
        if rules.debts {
            for (debt, owed) in self.store.debts.iter_mut().zip(owed) {
                *debt = (*debt).max(owed);
            }
        }
        if owed != [0; 2] {
            let first = match (rules.first, save.act, touched[0]) {
                (First::Entered, Act::Move(_), (_, _, to)) => to,
                (First::Left, Act::Move(_), (_, from, _)) => from,
                _ => 0,
            };
            self.processes[at].save = Some(Save {
                step: Step::Owing,
                act: Act::Both,
                rows: [Row::default(); 2],
                numbers: [0; 2],
                drawn: 0,
                idle: false,
                first,
                owed,
            });
        }
        Some(())
    }

    fn read(&mut self, rules: &Rules, at: usize) -> Option<()> {
        let mut fill = self.processes[at].fill?;
        let Way::Reading(done) = fill.way else {
            return None;
        };
        let steps = rules.steps();
        let step = steps[usize::from(done)];
        for (row, bit) in ROWS.into_iter().enumerate() {
            if step & bit != 0 {
                let (value, number) = self.store.part(rules, fill.slot, row);
                fill.value += value;
                if rules.of_rows() {
                    fill.version = rules.joined(fill.version, number);
                }
            }
        }
        let number = self.store.number(rules, fill.slot, at);
        if step & NUMBER != 0 && !rules.of_rows() {
            fill.version = number;
        }
        fill.way = if usize::from(done) + 1 == steps.len() {
            Way::Held
        } else {
            Way::Reading(done + 1)
        };
        let moved = step == AGAIN && fill.version != number;
        self.processes[at].fill = (!moved).then_some(fill);
        Some(())
    }

    pub(super) fn asked(&self, rules: &Rules, list: u8) -> Vec<(u8, u16)> {
        let number = self.slots[usize::from(list)].value;
        let mut asked = vec![(list, number)];
        if rules.named != Named::No && number != 0 {
            let name = NAMES + (number - PRESENT) as u8;
            asked.push((name, self.slots[usize::from(name)].value));
        }
        asked
    }

    pub(super) fn answer(&self, rules: &Rules, list: u8) -> (u8, u16) {
        *self.asked(rules, list).last().expect("a slot")
    }

    fn get(&mut self, rules: &Rules, at: usize, list: u8) -> Option<()> {
        let (slot, value) = self.answer(rules, list);
        if value != 0 {
            return Some(());
        }
        if self.open(slot) || self.processes[at].fill.is_some() {
            return None;
        }
        if rules.named != Named::No {
            let number = self.store.number(rules, list, at);
            let fill = |slot: u8, version: u8, value: u16| Fill {
                slot,
                version,
                value,
                way: Way::Held,
            };
            self.processes[at].fill = Some(match rules.named {
                _ if slot == list => fill(slot, number, PRESENT + u16::from(number)),
                Named::Found => fill(slot, 1, self.store.content(rules, list)),
                _ => fill(NAMES + number, 1, self.store.content(rules, list)),
            });
            return Some(());
        }
        self.processes[at].fill = Some(Fill {
            slot: list,
            version: 0,
            value: PRESENT,
            way: Way::Reading(0),
        });
        self.read(rules, at)
    }

    pub(super) fn next(self, rules: &Rules, event: Event) -> Option<Self> {
        let mut state = self;
        match event {
            Event::Save(p, act) => state.save(rules, p.into(), act)?,
            Event::Commit(p) => state.commit(rules, p.into())?,
            Event::Fail(p) => {
                let process = &mut state.processes[usize::from(p)];
                process.save.filter(|save| save.step != Step::Owing)?;
                process.save = None;
            }
            Event::Answer(p, list) => {
                let on = usize::from(list);
                let mut save = self.processes[usize::from(p)].save?;
                let waits = usize::from(save.first) == 2 - on && save.owed[1 - on] != 0;
                let fence = std::mem::take(&mut save.owed[on]);
                if fence == 0 || waits {
                    return None;
                }
                state.purge(list, fence);
                if state.store.debts[on] == fence {
                    state.store.debts[on] = 0;
                }
                if save.owed == [0; 2] {
                    save.step = match save.step {
                        Step::Fencing => Step::Committing,
                        step => step,
                    };
                }
                let ends = save.step == Step::Owing && save.owed == [0; 2];
                state.processes[usize::from(p)].save = (!ends).then_some(save);
            }
            Event::Get(p, list) => {
                if list >= rules.lists() {
                    return None;
                }
                state.get(rules, p.into(), list)?;
            }
            Event::Read(p) => state.read(rules, p.into())?,
            Event::Put(p) => {
                let fill =
                    (self.processes[usize::from(p)].fill).filter(|fill| fill.way == Way::Held)?;
                let slot = self.slots[usize::from(fill.slot)];
                let taken = !slot.refuses(fill.version) && !self.open(fill.slot);
                state.processes[usize::from(p)].fill = taken.then_some(Fill {
                    way: Way::Sent,
                    ..fill
                });
            }
            Event::Publish(p) => {
                let fill =
                    (self.processes[usize::from(p)].fill).filter(|fill| fill.way == Way::Sent)?;
                let slot = &mut state.slots[usize::from(fill.slot)];
                if !slot.refuses(fill.version) {
                    (slot.value, slot.version) = (fill.value, fill.version);
                }
                state.processes[usize::from(p)].fill = None;
            }
            Event::End(list) => {
                let slot = &mut state.slots[usize::from(list)];
                if slot.value == 0 {
                    return None;
                }
                (slot.value, slot.version) = (0, 0);
            }
            Event::Other => {
                if self.others >= rules.others {
                    return None;
                }
                state.others += 1;
                state.store.commits += 1;
            }
            Event::Tick => {
                if self.store.tick >= rules.ticks {
                    return None;
                }
                state.store.tick += 1;
            }
            Event::Silent(p) => {
                self.processes[usize::from(p)].save?;
                if self.silent >= rules.silent {
                    return None;
                }
                state.silent += 1;
                state.processes[usize::from(p)].save = None;
            }
            Event::Pay(p, list) => {
                let fence = std::mem::take(&mut state.store.debts[usize::from(list)]);
                if p != 0 || fence == 0 {
                    return None;
                }
                state.purge(list, fence);
            }
        }
        if rules.number == Number::Ended {
            state.store.ended = (state.processes.iter())
                .filter_map(|process| process.save)
                .filter(|save| save.step != Step::Owing)
                .map(|save| save.drawn - 1)
                .min()
                .unwrap_or(state.store.drawn);
        }
        Some(state)
    }

    fn same(mut self, rules: &Rules) -> Self {
        if rules.skew == 0 {
            self.processes.sort();
        }
        self
    }

    fn rests(&self) -> bool {
        let idle = |process: &Process| process.save.is_none() && process.fill.is_none();
        self.store.debts == [0; 2] && self.processes.iter().all(idle)
    }

    pub(super) fn wrong_at(&self, rules: &Rules, list: u8) -> bool {
        let (_, value) = self.answer(rules, list);
        value != 0 && value != self.store.content(rules, list)
    }

    pub(super) fn wrong(&self, rules: &Rules) -> bool {
        (0..rules.lists()).any(|list| self.wrong_at(rules, list))
    }

    fn twin(&self, rules: &Rules) -> bool {
        (0..rules.lists()).any(|list| {
            self.wrong_at(rules, list)
                && self.slots[usize::from(list)].version == self.store.number(rules, list, 0)
        })
    }

    pub(super) fn shut_at(&self, rules: &Rules, list: u8) -> bool {
        self.slots[usize::from(list)].refuses(self.store.number(rules, list, 0))
    }

    fn shut(&self, rules: &Rules) -> bool {
        (0..rules.lists()).any(|list| self.shut_at(rules, list))
    }

    fn answers(&self, rules: &Rules, row: usize) -> usize {
        (0..rules.lists())
            .filter(|list| {
                let cached = self.slots[usize::from(*list)].value;
                let value = match cached {
                    0 => self.store.content(rules, *list),
                    cached => cached,
                };
                value >> (5 * row) & 31 != 0
            })
            .count()
    }

    fn saved(mut self, rules: &Rules, act: Act) -> Self {
        self.store.tick += u8::from(rules.stamped());
        self = (self.next(rules, Event::Save(0, act))).expect("a save begins");
        while let Some(save) = self.processes[0].save {
            let event = match save.step {
                Step::Committing => Event::Commit(0),
                _ if save.owed[0] != 0 && (save.first != 2 || save.owed[1] == 0) => {
                    Event::Answer(0, 0)
                }
                _ => Event::Answer(0, 1),
            };
            self = self.next(rules, event).expect("the save runs to its end");
        }
        self
    }

    fn saves_until(self, rules: &Rules, holds: fn(&Self, &Rules, u8) -> bool) -> [usize; 2] {
        let more = &Rules {
            saves: u8::MAX,
            silent: 0,
            debts: false,
            ..*rules
        };
        let count = |list: u8, act: &dyn Fn(&Self) -> Act| {
            let (mut state, mut saves) = (self, 0);
            while holds(&state, more, list) && saves < MANY {
                let act = act(&state);
                let touched = touches(&state.store.rows, act).expect("the act can come");
                let on = |touch: &Touch| touch.1 == list + 1 || touch.2 == list + 1;
                saves += usize::from(touched.iter().any(on));
                state = state.saved(more, act);
            }
            saves
        };
        if rules.lists() == 1 {
            let [one, other] = [0, 1].map(|row| count(0, &|_| Act::Write(row)));
            return [one.min(other), one.max(other)];
        }
        let most = (0..2).map(|list| count(list, &|state| state.enters(list)));
        [most.max().unwrap_or(0); 2]
    }

    fn enters(&self, list: u8) -> Act {
        let rows = self.store.rows.map(|row| row.list);
        let at = |list: u8| (rows.iter().position(|on| *on == list)).map(|row| row as u8);
        match (at(list + 1), at(0), at(2 - list)) {
            (Some(row), _, _) => Act::Write(row),
            (None, Some(row), _) if list == 0 => Act::Write(row),
            (None, _, Some(row)) => Act::Move(row),
            _ => Act::Write(0),
        }
    }
}

pub(super) const MANY: usize = 9;

#[derive(Debug, Clone, Default)]
pub(super) struct Found {
    pub(super) states: usize,
    pub(super) rest: usize,
    pub(super) wrong: usize,
    pub(super) twins: usize,
    pub(super) one_list: usize,
    pub(super) shut: usize,
    pub(super) saving: usize,
    pub(super) nowhere: usize,
    pub(super) twice: usize,
    pub(super) wrong_until: [usize; 2],
    pub(super) shut_until: [usize; 2],
    pub(super) walks: [Option<Vec<Event>>; 2],
}

pub(super) fn events() -> Vec<Event> {
    let acts = [
        Act::Write(0),
        Act::Write(1),
        Act::Delete(0),
        Act::Delete(1),
        Act::Move(0),
        Act::Move(1),
        Act::Both,
    ];
    let mut events = Vec::new();
    for p in 0..2 {
        events.extend(acts.map(|act| Event::Save(p, act)));
        events.extend([Event::Commit(p), Event::Fail(p), Event::Silent(p)]);
        events.extend([Event::Read(p), Event::Put(p), Event::Publish(p)]);
        for list in 0..2 {
            events.extend([Event::Answer(p, list), Event::Get(p, list)]);
        }
    }
    events.extend([Event::End(0), Event::End(1), Event::Other, Event::Tick]);
    events.extend([Event::Pay(0, 0), Event::Pay(0, 1)]);
    events
}

fn walked_to(from: &[(u32, Event)], mut at: u32) -> Vec<Event> {
    let mut walk = Vec::new();
    while at != 0 {
        let (before, event) = from[at as usize];
        walk.push(event);
        at = before;
    }
    walk.reverse();
    walk
}

fn widened(until: &mut [usize; 2], [least, most]: [usize; 2]) {
    until[0] = until[0].max(least);
    until[1] = until[1].max(most);
}

pub(super) fn explore(rules: Rules, most: usize) -> Option<Found> {
    let rules = &rules;
    let mut found = Found::default();
    let mut from: Vec<(u32, Event)> = vec![(0, Event::Other)];
    let first = State::first(*rules);
    let mut seen: HashSet<State> = HashSet::from([first.same(rules)]);
    let mut queue = VecDeque::from([first]);
    let events = events();
    let mut at = 0;
    while let Some(state) = queue.pop_front() {
        found.states += 1;
        if seen.len() > most {
            return None;
        }
        let wrong = state.wrong(rules);
        if state.rests() {
            found.rest += 1;
            if wrong {
                found.wrong += 1;
                found.twins += usize::from(state.twin(rules));
                let lists = (0..2).filter(|list| state.wrong_at(rules, *list));
                found.one_list += usize::from(lists.count() == 1);
                found.walks[0].get_or_insert_with(|| walked_to(&from, at));
                let until = state.saves_until(rules, State::wrong_at);
                widened(&mut found.wrong_until, until);
            }
            if state.shut(rules) {
                found.shut += 1;
                found.walks[1].get_or_insert_with(|| walked_to(&from, at));
                let until = state.saves_until(rules, State::shut_at);
                widened(&mut found.shut_until, until);
            }
            if rules.lists() == 2 && rules.shows == Shows::Every {
                let stands = |row: &usize| state.store.rows[*row].list != 0;
                let answers: Vec<_> = (0..2)
                    .filter(stands)
                    .map(|row| state.answers(rules, row))
                    .collect();
                found.nowhere += usize::from(answers.contains(&0));
                found.twice += usize::from(answers.contains(&2));
            }
        } else if wrong {
            found.saving += 1;
        }
        for event in &events {
            if let Some(next) = state.next(rules, *event)
                && seen.insert(next.same(rules))
            {
                from.push((at, *event));
                queue.push_back(next);
            }
        }
        at += 1;
    }
    Some(found)
}
