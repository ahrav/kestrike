//! A model of a service that keeps the answer "the store has no such row" in the cache, with one owner beside it.
//!
//! Two processes read, save and delete one row. A get that misses reads the store and puts what it found: the row at
//! its version, or the marker [`NONE`] at the version that [`Rules::mark`] gives it. Puts, commits and purges can stand
//! on the way across every other event, a save can fail behind its purge, and an object can end at any time.
//! [`explore`] reaches every state under one set of [`Rules`] and counts the states of rest whose next get answers
//! another thing than the store holds.

use std::collections::{HashMap, VecDeque};

/// The marker: the store has no such row.
pub(super) const NONE: u8 = 200;
/// The other answer that a service is tempted to keep: the store failed just now.
pub(super) const FAILED: u8 = 201;

/// The order of a save: `docs/agents/hosted-client.md`, "The order of a save".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Order {
    Commit,
    Purge,
}

/// Where the marker stands and at which version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Mark {
    /// The service keeps no marker.
    Never,
    /// Under the row's key, at version 0.
    Zero,
    /// Under the row's key, at version 1.
    One,
    /// Under the row's key, one above the last version that the row had.
    Next,
    /// Under the row's key, at the version that the store gives the absence.
    Absence,
    /// Under the row's key, at the count of the table's commits that the read saw.
    Count,
    /// Under a key of its own, at the version of the absence there.
    Own,
    /// Under a name formed over the row's name and the count of rows made in its part of the table. The count is kept
    /// in the cache as one key reused.
    Named,
}

/// What a commit asks of the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Asks {
    /// That the row is there, or is not there, as the save read it.
    Presence,
    /// That it stands at the version that the save read, an absent row's kept number included.
    Version,
    /// The same, and that the count is the one that the save read.
    Count,
}

/// What a process keeps where its read of the store failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Keeps {
    Nothing,
    /// "The store failed just now", at version 0: a read that failed names no version.
    Failure,
    /// The last row that the process read, at the version that it had.
    Stale,
    /// The same one version higher.
    StaleAbove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Rules {
    pub(super) order: Order,
    pub(super) mark: Mark,
    /// The version of a row's first bytes: 0 stands for a service that counts from 0, or whose rows got their versions later than their bytes.
    pub(super) start: u8,
    /// A delete takes a version of its own.
    pub(super) counted: bool,
    /// Each save purges from version 0, the row's first one included.
    pub(super) zero: bool,
    /// Process 1 still purges from version 1, and nothing at a row's first save.
    pub(super) behindhand: bool,
    pub(super) asks: Asks,
    /// Under [`Order::Purge`] a second purge, through the version below the commit's own, behind the commit.
    pub(super) behind: bool,
    /// The store can give up the number of a row that is gone.
    pub(super) forgets: bool,
    /// A save that made or changed the row puts it in the cache as its last step.
    pub(super) through: bool,
    /// A reader reads the store again behind its marker's put, and purges version 0 where the row stands.
    pub(super) again: bool,
    /// A process that saved the row puts no marker of it from then on.
    pub(super) own: bool,
    /// A fill of the row names version 0, whatever version the row has.
    pub(super) blind: bool,
    pub(super) keeps: Keeps,
    /// The commits to other rows, which raise the count.
    pub(super) others: u8,
    /// The commits to the row.
    pub(super) saves: u8,
}

/// The row's key, the key beside it, and the names over a count.
const SLOTS: usize = 11;
const BESIDE: usize = 1;
const NAMED: usize = 2;

/// The store: the row's value or 0, the number that it keeps for the row, and the count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Row {
    pub(super) value: u8,
    pub(super) version: i8,
    count: u8,
    made: u8,
    others: u8,
}

/// The owner's object under one name, and the name's interval, from 0 or 1 through `high`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) struct Slot {
    pub(super) value: u8,
    pub(super) version: u8,
    fenced: bool,
    high: u8,
}

impl Slot {
    pub(super) fn refuses(self, version: u8) -> bool {
        self.fenced && version <= self.high
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Way {
    /// Not yet sent.
    Held,
    /// Granted by the owner, its bytes on the way.
    Sent,
    /// Published, with the second read of the store to come.
    Again,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Fill {
    pub(super) slot: u8,
    pub(super) version: u8,
    pub(super) value: u8,
    pub(super) way: Way,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Step {
    Fencing,
    Committing,
    Owing,
    Putting,
}

/// A save, from its read of the store on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Save {
    pub(super) step: Step,
    delete: bool,
    /// The row that it read.
    value: u8,
    version: i8,
    count: u8,
    /// What it committed.
    pub(super) made: u8,
    pub(super) at: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub(super) struct Process {
    pub(super) save: Option<Save>,
    pub(super) fill: Option<Fill>,
    /// It committed a save of the row, where [`Rules::own`] asks for it.
    saved: bool,
    /// The last row that it read, where [`Rules::keeps`] asks for it.
    seen: (u8, u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct State {
    pub(super) row: Row,
    pub(super) slots: [Slot; SLOTS],
    pub(super) processes: [Process; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Event {
    /// A save that makes the row or changes it.
    Save(u8),
    Delete(u8),
    Commit(u8),
    /// The store refuses the save, or the service gives it up, ahead of its commit.
    Fail(u8),
    /// The purges that the save owes are answered.
    Answer(u8),
    /// The save's own put.
    Own(u8),
    Get(u8),
    /// A get whose read of the store fails.
    GetFails(u8),
    Put(u8),
    Publish(u8),
    /// The second read of the store.
    Again(u8),
    /// The object under a name ends.
    End(u8),
    /// A commit to another row.
    Other,
    /// The store gives up the number of the row that is gone.
    Forget,
}

impl Rules {
    /// The rules that the process `at` follows.
    pub(super) fn of(self, at: usize) -> Self {
        Self {
            zero: self.zero && !(self.behindhand && at == 1),
            ..self
        }
    }

    fn beside(&self, version: i8) -> u8 {
        if self.counted {
            version_of(version + 1)
        } else {
            1
        }
    }

    /// Where the marker of an absent `row` goes, and its version.
    fn marker(&self, row: Row) -> Option<(usize, u8)> {
        Some(match self.mark {
            Mark::Never => return None,
            Mark::Zero => (0, 0),
            Mark::One => (0, 1),
            Mark::Next => (0, version_of(row.version + 1)),
            Mark::Absence => (0, version_of(row.version)),
            Mark::Count => (0, row.count),
            Mark::Own => (BESIDE, self.beside(row.version)),
            Mark::Named => (NAMED + usize::from(row.count), 1),
        })
    }

    /// The version of the row's next commit.
    fn next_version(&self, row: Row, delete: bool) -> i8 {
        match self.mark {
            Mark::Count => row.count as i8 + 1,
            _ if delete && !self.counted => row.version,
            _ => row.version + 1,
        }
    }

    /// The version that a fill of `row` names.
    fn filled(&self, row: Row) -> u8 {
        if self.blind {
            0
        } else {
            version_of(row.version)
        }
    }
}

/// The cache's version for one that stands: a number of the store below 0 stands for a row that was never made.
fn version_of(version: i8) -> u8 {
    u8::try_from(version).expect("a version that stands")
}

impl Save {
    /// The purges that the save owes, each a slot with its low and high end. `committed` is the version that its
    /// commit took, or `None` ahead of it.
    fn owed(&self, rules: Rules, committed: Option<(i8, u8)>) -> Vec<(u8, u64, u64)> {
        let makes = self.value == 0;
        let count = committed.map_or(self.count, |(_, count)| count - 1);
        let below = match (committed, rules.mark) {
            (None, Mark::Count) => self.count as i8,
            (None, _) => self.version,
            // A delete that takes no version of its own leaves the row's last one as the number of the row.
            (Some((version, _)), mark) if self.delete && !rules.counted && mark != Mark::Count => {
                version
            }
            (Some((version, _)), _) => version - 1,
        };
        let mut owed = Vec::new();
        let low = i8::from(!rules.zero);
        if low <= below {
            owed.push((0, version_of(low).into(), version_of(below).into()));
        }
        if makes && rules.mark == Mark::Own {
            let through = rules.beside(below);
            owed.push((BESIDE as u8, 1, through.into()));
        }
        if makes && rules.mark == Mark::Named {
            owed.push((BESIDE as u8, 1, count.into()));
        }
        owed
    }

    /// The purges of the step under way.
    pub(super) fn owes(&self, rules: Rules) -> Vec<(u8, u64, u64)> {
        match self.step {
            Step::Fencing => self.owed(rules, None),
            Step::Owing => self.owed(rules, Some((self.at, self.count))),
            _ => Vec::new(),
        }
    }
}

impl State {
    pub(super) fn first(rules: Rules) -> Self {
        Self {
            row: Row {
                value: 0,
                version: rules.start as i8 - 1,
                count: 1,
                made: 0,
                others: 0,
            },
            slots: [Slot::default(); SLOTS],
            processes: [Process::default(); 2],
        }
    }

    pub(super) fn open(&self, slot: usize) -> bool {
        (self.processes.iter().filter_map(|process| process.fill)).any(|fill| {
            fill.way == Way::Sent
                && usize::from(fill.slot) == slot
                && !self.slots[slot].refuses(fill.version)
        })
    }

    /// The slots that a get asks, one behind the other, each with what it holds. The last one decides: 0 is a miss.
    pub(super) fn asked(&self, rules: Rules) -> Vec<(u8, u8)> {
        let mut asked = vec![(0, self.slots[0].value)];
        let beside = self.slots[BESIDE].value;
        if asked[0].1 == 0 && matches!(rules.mark, Mark::Own | Mark::Named) {
            asked.push((BESIDE as u8, beside));
            if beside != 0 && rules.mark == Mark::Named {
                let named = NAMED + usize::from(beside);
                asked.push((named as u8, self.slots[named].value));
            }
        }
        asked
    }

    /// What a get answers from the cache, or 0 where it reads the store.
    pub(super) fn answer(&self, rules: Rules) -> u8 {
        self.asked(rules).last().expect("a slot").1
    }

    fn purge(&mut self, (slot, _, high): (u8, u64, u64)) {
        let slot = &mut self.slots[usize::from(slot)];
        let high = high as u8;
        slot.high = slot.high.max(high);
        slot.fenced = true;
        if slot.version <= high {
            (slot.value, slot.version) = (0, 0);
        }
    }

    fn save(&mut self, rules: Rules, at: usize, delete: bool) -> Option<()> {
        let rules = rules.of(at);
        let row = self.row;
        if self.processes[at].save.is_some() || row.made >= rules.saves || delete && row.value == 0
        {
            return None;
        }
        let mut save = Save {
            step: Step::Committing,
            delete,
            value: row.value,
            version: row.version,
            count: row.count,
            made: 0,
            at: 0,
        };
        if rules.order == Order::Purge && !save.owed(rules, None).is_empty() {
            save.step = Step::Fencing;
        }
        self.processes[at].save = Some(save);
        Some(())
    }

    fn commit(&mut self, rules: Rules, at: usize) -> Option<()> {
        let rules = rules.of(at);
        let save = self.processes[at].save?;
        if save.step != Step::Committing {
            return None;
        }
        let row = self.row;
        let presence = (row.value == 0) == (save.value == 0);
        let version = row.value == save.value && row.version == save.version;
        let taken = match rules.asks {
            Asks::Presence => presence && (save.value == 0 || version),
            Asks::Version => version,
            Asks::Count => version && row.count == save.count,
        };
        if !taken {
            self.processes[at].save = None;
            return Some(());
        }
        let makes = save.value == 0;
        self.row.version = rules.next_version(row, save.delete);
        self.row.made += 1;
        self.row.value = if save.delete { 0 } else { self.row.made };
        self.row.count += u8::from(rules.mark == Mark::Count || makes && rules.mark == Mark::Named);
        let mut save = Save {
            made: self.row.value,
            at: self.row.version,
            count: self.row.count,
            ..save
        };
        if rules.own {
            let process = &mut self.processes[at];
            process.saved = true;
            process.fill =
                (process.fill).filter(|fill| fill.value != NONE || fill.way != Way::Held);
        }
        let owes = !save.owed(rules, Some((save.at, save.count))).is_empty();
        let purges = rules.order == Order::Commit || rules.behind;
        save.step = if owes && purges {
            Step::Owing
        } else {
            Step::Putting
        };
        self.processes[at].save = self.puts(rules, save);
        Some(())
    }

    /// The save, or `None` where nothing is left of it.
    fn puts(&self, rules: Rules, save: Save) -> Option<Save> {
        (save.step != Step::Putting || rules.through && save.made != 0).then_some(save)
    }

    fn get(&mut self, rules: Rules, at: usize, fails: bool) -> Option<()> {
        let asked = self.asked(rules);
        if asked
            .iter()
            .any(|(slot, value)| *value == 0 && self.open((*slot).into()))
        {
            return None;
        }
        if self.answer(rules) != 0 {
            return (!fails).then_some(());
        }
        let row = self.row;
        let process = self.processes[at];
        if process.fill.is_some() {
            return None;
        }
        let fill = |slot: usize, version: u8, value: u8| Fill {
            slot: slot as u8,
            version,
            value,
            way: Way::Held,
        };
        let fill = if fails {
            match rules.keeps {
                Keeps::Nothing => return None,
                Keeps::Failure => fill(0, 0, FAILED),
                Keeps::Stale | Keeps::StaleAbove if process.seen.0 == 0 => return None,
                Keeps::Stale => fill(0, process.seen.1, process.seen.0),
                Keeps::StaleAbove => fill(0, process.seen.1 + 1, process.seen.0),
            }
        } else if row.value != 0 {
            fill(0, rules.filled(row), row.value)
        } else {
            let counted = rules.mark == Mark::Named && self.slots[BESIDE].value == 0;
            let marked = rules.marker(row).filter(|_| !process.saved);
            match marked {
                _ if counted => fill(BESIDE, row.count, row.count),
                Some((slot, version)) => fill(slot, version, NONE),
                None => return None,
            }
        };
        let process = &mut self.processes[at];
        process.fill = Some(fill);
        if !fails && matches!(rules.keeps, Keeps::Stale | Keeps::StaleAbove) {
            process.seen = (row.value, version_of(row.version));
        }
        Some(())
    }

    /// The state behind `event`, or `None` where the event cannot come.
    pub(super) fn next(self, rules: Rules, event: Event) -> Option<Self> {
        let mut state = self;
        match event {
            Event::Save(p) => state.save(rules, p.into(), false)?,
            Event::Delete(p) => state.save(rules, p.into(), true)?,
            Event::Commit(p) => state.commit(rules, p.into())?,
            Event::Fail(p) => {
                let process = &mut state.processes[usize::from(p)];
                process.save.filter(|save| save.step == Step::Committing)?;
                process.save = None;
            }
            Event::Answer(p) => {
                let save = self.processes[usize::from(p)].save?;
                let owes = save.owes(rules.of(p.into()));
                if owes.is_empty() {
                    return None;
                }
                for purge in owes {
                    state.purge(purge);
                }
                let step = match save.step {
                    Step::Fencing => Step::Committing,
                    _ => Step::Putting,
                };
                state.processes[usize::from(p)].save = state.puts(rules, Save { step, ..save });
            }
            Event::Own(p) => {
                let save = self.processes[usize::from(p)].save?;
                if save.step != Step::Putting || self.open(0) {
                    return None;
                }
                let slot = &mut state.slots[0];
                if !slot.refuses(version_of(save.at)) {
                    (slot.value, slot.version) = (save.made, version_of(save.at));
                }
                state.processes[usize::from(p)].save = None;
            }
            Event::Get(p) => state.get(rules, p.into(), false)?,
            Event::GetFails(p) => state.get(rules, p.into(), true)?,
            Event::Put(p) => {
                let fill = self.processes[usize::from(p)].fill?;
                if fill.way != Way::Held {
                    return None;
                }
                let slot = usize::from(fill.slot);
                let taken = !self.slots[slot].refuses(fill.version) && !self.open(slot);
                state.processes[usize::from(p)].fill = taken.then_some(Fill {
                    way: Way::Sent,
                    ..fill
                });
            }
            Event::Publish(p) => {
                let fill = self.processes[usize::from(p)].fill?;
                if fill.way != Way::Sent {
                    return None;
                }
                let slot = &mut state.slots[usize::from(fill.slot)];
                let taken = !slot.refuses(fill.version);
                if taken {
                    (slot.value, slot.version) = (fill.value, fill.version);
                }
                let again = taken && rules.again && fill.value == NONE;
                state.processes[usize::from(p)].fill = again.then_some(Fill {
                    way: Way::Again,
                    ..fill
                });
            }
            Event::Again(p) => {
                let fill = self.processes[usize::from(p)].fill?;
                if fill.way != Way::Again {
                    return None;
                }
                if self.row.value != 0 {
                    state.purge((fill.slot, 0, 0));
                }
                state.processes[usize::from(p)].fill = None;
            }
            Event::End(slot) => {
                let slot = &mut state.slots[usize::from(slot)];
                if slot.value == 0 {
                    return None;
                }
                (slot.value, slot.version) = (0, 0);
            }
            Event::Other => {
                if self.row.others >= rules.others {
                    return None;
                }
                state.row.others += 1;
                state.row.count += 1;
            }
            Event::Forget => {
                if !rules.forgets || self.row.value != 0 || self.row.version < rules.start as i8 {
                    return None;
                }
                state.row.version = rules.start as i8 - 1;
            }
        }
        Some(state)
    }

    /// The state that stands for this one: two processes of one kind in one order.
    fn same(mut self, rules: Rules) -> Self {
        if !rules.behindhand {
            self.processes.sort();
        }
        self
    }

    fn rests(&self) -> bool {
        let idle = |process: &Process| process.save.is_none() && process.fill.is_none();
        self.processes.iter().all(idle)
    }

    /// What the next get answers that the store does not hold.
    pub(super) fn wrong(&self, rules: Rules) -> Option<Wrong> {
        match self.answer(rules) {
            0 => None,
            NONE => (self.row.value != 0).then_some(Wrong::Absent),
            FAILED => Some(Wrong::Failed),
            value if value == self.row.value => None,
            _ if self.row.value == 0 => Some(Wrong::Deleted),
            _ => Some(Wrong::Old),
        }
    }

    /// Whether the fence refuses what a fill would put: the row, or its marker.
    fn refused(&self, rules: Rules) -> bool {
        if self.row.value != 0 {
            return self.slots[0].refuses(rules.filled(self.row));
        }
        (rules.marker(self.row)).is_some_and(|(slot, version)| self.slots[slot].refuses(version))
    }

    /// One more change of the row by the process `at`, run to its end.
    fn changed(mut self, rules: Rules, at: u8) -> Option<Self> {
        self = self.next(rules, Event::Save(at))?;
        while let Some(save) = self.processes[usize::from(at)].save {
            let event = match save.step {
                Step::Fencing | Step::Owing => Event::Answer(at),
                Step::Committing => Event::Commit(at),
                Step::Putting => Event::Own(at),
            };
            self = self.next(rules, event)?;
        }
        Some(self)
    }
}

/// What a get answers that the store does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wrong {
    /// "No such row", and the row stands.
    Absent,
    /// The bytes of a row that is gone.
    Deleted,
    /// Earlier bytes of the row.
    Old,
    /// "The store failed", and it answers.
    Failed,
}

/// What [`explore`] found.
#[derive(Debug, Clone, Default)]
pub(super) struct Found {
    pub(super) states: usize,
    /// The states of rest, those in which the row stands, and those in which it does not.
    pub(super) rest: usize,
    pub(super) stands: usize,
    pub(super) gone: usize,
    /// The states of rest whose next get answers each kind of [`Wrong`].
    pub(super) wrong: [usize; 4],
    /// The states of rest in which no put of the row is taken, and those in which none of its marker is.
    pub(super) shut: usize,
    pub(super) unmarked: usize,
    /// The states with no save under way, a put perhaps on the way, that answer "no such row" for a row that stands.
    pub(super) between: usize,
    /// The same with a save under way.
    pub(super) saving: usize,
    /// The most further changes of the row that such a state of rest needs until it answers right.
    pub(super) changes: usize,
    /// The shortest walk to each kind of [`Wrong`], and to a shut state.
    pub(super) walks: [Option<Vec<Event>>; 5],
}

pub(super) fn events() -> Vec<Event> {
    let mut events: Vec<_> = [
        Event::Save as fn(u8) -> Event,
        Event::Delete,
        Event::Commit,
        Event::Fail,
        Event::Answer,
        Event::Own,
        Event::Get,
        Event::GetFails,
        Event::Put,
        Event::Publish,
        Event::Again,
    ]
    .iter()
    .flat_map(|event| [event(0), event(1)])
    .collect();
    events.extend((0..SLOTS as u8).map(Event::End));
    events.extend([Event::Other, Event::Forget]);
    events
}

/// The states that one walk of the model may hold: about 200 bytes each, 6 GB at the bound.
const MOST: usize = 30_000_000;

pub(super) fn explore(rules: Rules) -> Found {
    let mut found = Found::default();
    let mut from: Vec<(u32, Event)> = vec![(0, Event::Other)];
    let first = State::first(rules);
    let mut seen: HashMap<State, u32> = HashMap::from([(first.same(rules), 0)]);
    let mut queue = VecDeque::from([first]);
    let events = events();
    let mut at = 0;
    while let Some(state) = queue.pop_front() {
        found.states += 1;
        assert!(seen.len() < MOST, "the walk ends inside its memory");
        let walk = |kind: usize, found: &mut Found| {
            if found.walks[kind].is_none() {
                let (mut walk, mut at) = (Vec::new(), at);
                while at != 0 {
                    let (before, event) = from[at as usize];
                    walk.push(event);
                    at = before;
                }
                walk.reverse();
                found.walks[kind] = Some(walk);
            }
        };
        let wrong = state.wrong(rules);
        if state.rests() {
            found.rest += 1;
            let stands = state.row.value != 0;
            found.stands += usize::from(stands);
            found.gone += usize::from(!stands);
            if let Some(kind) = wrong {
                found.wrong[kind as usize] += 1;
                walk(kind as usize, &mut found);
            }
            if state.refused(rules) {
                found.shut += usize::from(stands);
                found.unmarked += usize::from(!stands);
                if stands {
                    walk(4, &mut found);
                }
            }
            if wrong == Some(Wrong::Absent) {
                let more = Rules {
                    saves: 100,
                    ..rules
                };
                let (mut on, mut changes) = (state, 0);
                while on.wrong(rules) == Some(Wrong::Absent) && changes < 9 {
                    changes += 1;
                    on = on.changed(more, 0).expect("a save runs to its end");
                }
                found.changes = found.changes.max(changes);
            }
        }
        if wrong == Some(Wrong::Absent) {
            let saving = state.processes.iter().any(|process| process.save.is_some());
            found.saving += usize::from(saving);
            found.between += usize::from(!saving);
        }
        for event in &events {
            if let Some(next) = state.next(rules, *event) {
                let fresh = seen.len() as u32;
                if let std::collections::hash_map::Entry::Vacant(place) =
                    seen.entry(next.same(rules))
                {
                    place.insert(fresh);
                    from.push((at, *event));
                    queue.push_back(next);
                }
            }
        }
        at += 1;
    }
    found
}
