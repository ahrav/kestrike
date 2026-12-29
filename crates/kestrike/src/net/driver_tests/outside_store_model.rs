//! A model of a service whose own store goes back in time, with one owner beside it.
//!
//! Two processes read and save one object. The store takes a backup at one point of its history and goes back to it
//! at a later one, once or twice. A value is told by the history that committed it and by its version there, so two
//! values of two histories can carry one version. Commits and puts can stand on the way across the moment, and under
//! [`Rules::split`] the store that was left behind goes on answering each process that has not learned of the day.
//! [`explore`] reaches every state under one set of [`Rules`] and counts the states of rest behind the service's
//! repair whose next get answers another value than the store holds.

use std::collections::{HashMap, VecDeque};

/// How the service names an object in the cache, and the order of a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Recipe {
    /// One key reused: commit, then purge 1 through the version before.
    Commit,
    /// One key reused: purge, then commit on the condition that the store holds the version read.
    Purge,
    /// A key for each value, formed over the object's name and the value's version.
    Named,
    /// A key for each value, formed over the value's bytes.
    Digest,
}

/// Where the number of the store's history stands, which rises each time the store goes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Number {
    Nowhere,
    /// In the key's name.
    Name,
    /// In the high part of the version that the cache is given.
    Version,
}

/// Where the store starts its versions once it went back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Above {
    /// Each row goes on from the version that the backup holds.
    No,
    /// One too low: each row goes on from the highest version handed out itself.
    Low,
    /// Each row goes on from one above the highest version handed out by then.
    Next,
    /// The same, with a gap wider than the commits that the store left behind can still make.
    Far,
}

/// What the object's metadata tells a reader of the store's history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Check {
    No,
    /// The place of the value's commit in the store's order, and a reader takes a value of the store's own past alone.
    Place,
    /// The number under which the bytes were read at the store, and a reader takes an object of its own number alone.
    Read,
}

/// What becomes of the rows that the store went back to, where it starts its versions above.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Rows {
    /// Each is given the first version of the start, or a fill gives the cache that version for it.
    Raised,
    /// Each keeps its version, its next save alone starts above, and that save purges through the version below its own.
    Kept,
    /// The same, and the save purges through the version that it read.
    Letter,
}

/// The purge that the service sends once behind the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Sweep {
    None,
    /// Through the highest version that any history has handed out by then, or, where the store starts its versions
    /// above, through the last one ahead of its first.
    Highest,
    /// One too far: through the first version that the store gives out behind the day.
    Past,
    /// Through the last version ahead of the present number's first.
    Floor,
}

/// How a process learns that the store went back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Learn {
    /// Both stop, wait for their saves and drop each put not yet sent, and go on together.
    Stop,
    /// Each at a time of its own, between two of its saves.
    Each,
    /// With each contact with the store, whose snapshot holds the number, and a commit names the number it read.
    Store,
}

/// What the service does where the fence refuses the store's version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Raise {
    Never,
    /// It gives the row the version above the highest purged one.
    Purged,
    /// It gives the row the version above the highest one ever handed out.
    Handed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Rules {
    pub(super) recipe: Recipe,
    pub(super) number: Number,
    /// Where the store starts its versions behind the day.
    pub(super) above: Above,
    pub(super) rows: Rows,
    pub(super) sweep: Sweep,
    /// The sweep comes behind the last process's learning.
    pub(super) last: bool,
    /// What a reader compares in the object's metadata.
    pub(super) check: Check,
    /// Behind the day the processes read and fill at the store alone until every older object's life has ended.
    pub(super) wait: bool,
    pub(super) raise: Raise,
    /// The save of a key's first version purges below the number's first version.
    pub(super) first: bool,
    pub(super) learn: Learn,
    pub(super) split: bool,
    /// The number, or the start, stood in the store alone and went back with it: the second day gives those of the
    /// first again.
    pub(super) repeats: bool,
    /// The commits of one history, and the times that the store goes back.
    pub(super) saves: u8,
    pub(super) days: u8,
    /// An object's life can end, or the owner can give it up, at any time.
    pub(super) ends: bool,
}

/// The names of one number under [`Recipe::Named`].
const STRIDE: usize = 16;
const NAMES: usize = 3 * STRIDE;

/// The store's row: the value it holds, or 0, its version, and the commits of its history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) struct Row {
    pub(super) value: u8,
    pub(super) version: u8,
    made: u8,
}

/// The owner's object under one name, and the name's fence: versions as the cache was given them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) struct Slot {
    pub(super) version: u8,
    pub(super) value: u8,
    pub(super) fence: u8,
    /// The number under which the bytes were read at the store, in the object's metadata.
    pub(super) mark: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Fill {
    pub(super) name: u8,
    pub(super) version: u8,
    pub(super) value: u8,
    mark: u8,
    pub(super) sent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Step {
    Committing,
    Owing,
    Fencing,
    Fenced,
}

/// A save that follows version `from` and its value, under the number `number`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Save {
    pub(super) step: Step,
    from: u8,
    /// The high end of its purge, as a version of the store.
    below: u8,
    number: u8,
    value: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub(super) struct Process {
    /// The history that it learned of last.
    known: u8,
    pub(super) save: Option<Save>,
    pub(super) fill: Option<Fill>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct State {
    /// The store, and the one left behind.
    pub(super) row: Row,
    before: Row,
    backup: Option<Row>,
    pub(super) history: u8,
    /// The highest version that any history handed out.
    top: u8,
    /// The last version ahead of the first one that the store gives out behind the day.
    base: u8,
    pub(super) names: [Slot; NAMES],
    pub(super) processes: [Process; 2],
    swept: bool,
    waited: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Event {
    Save(u8),
    Commit(u8),
    /// The purge that a save owes is answered.
    Answer(u8),
    Get(u8),
    Put(u8),
    Publish(u8),
    Raise(u8),
    /// The object under a name ends.
    End(u8),
    Backup,
    /// The store goes back to its backup.
    Back,
    Learn(u8),
    Sweep,
    WaitOver,
}

fn value(history: u8, version: u8) -> u8 {
    assert!(version < 16, "a version fits its half of the byte");
    history << 4 | version
}

impl Rules {
    fn number(&self, history: u8) -> u8 {
        if self.repeats {
            history.min(1)
        } else {
            history
        }
    }

    /// The version that the cache is given for the store's `version` under `number`.
    fn given(&self, number: u8, version: u8) -> u8 {
        match self.number {
            Number::Version => number << 4 | version,
            _ => version,
        }
    }

    fn name(&self, number: u8, row: Row) -> usize {
        let number = usize::from(number) * usize::from(self.number == Number::Name);
        match self.recipe {
            Recipe::Commit | Recipe::Purge => number,
            Recipe::Named => number * STRIDE + usize::from(row.version),
            Recipe::Digest => usize::from(row.value >> 4) * STRIDE + usize::from(row.value & 15),
        }
    }

    fn reused(&self) -> bool {
        matches!(self.recipe, Recipe::Commit | Recipe::Purge)
    }
}

impl Save {
    /// The high end of the save's purge, or `None` for a key's first version with nothing to purge.
    pub(super) fn high(&self, rules: Rules) -> Option<u8> {
        if !rules.reused() {
            return None;
        }
        let high = rules.given(self.number, self.below);
        (self.below > 0 || rules.first && high > 0).then_some(high)
    }

    pub(super) fn name(&self, rules: Rules) -> u8 {
        rules.name(self.number, Row::default()) as u8
    }
}

impl State {
    pub(super) fn first() -> Self {
        Self {
            row: Row::default(),
            before: Row::default(),
            backup: None,
            history: 0,
            top: 0,
            base: 0,
            names: [Slot::default(); NAMES],
            processes: [Process::default(); 2],
            swept: false,
            waited: false,
        }
    }

    /// The row that the process reads and commits to, and its history.
    fn store(&self, rules: Rules, at: usize) -> (Row, u8) {
        let known = self.processes[at].known;
        if rules.split && known < self.history {
            (self.before, known)
        } else {
            (self.row, self.history)
        }
    }

    /// The number that a contact with the store gives the process `at`.
    fn contact(&mut self, rules: Rules, at: usize) -> u8 {
        let (_, history) = self.store(rules, at);
        if rules.learn == Learn::Store {
            self.processes[at].known = history;
        }
        rules.number(self.processes[at].known)
    }

    fn purge(&mut self, name: usize, high: u8) {
        let slot = &mut self.names[name];
        if slot.value != 0 && slot.version <= high {
            (slot.version, slot.value, slot.mark) = (0, 0, 0);
        }
        slot.fence = slot.fence.max(high);
    }

    /// Whether `value` is the store's own past or present in the history `known`.
    fn own(&self, value: u8, known: u8) -> bool {
        let fork = self.backup.map_or(0, |backup| backup.value & 15);
        value >> 4 == known || value >> 4 == 0 && value & 15 <= fork
    }

    /// Whether a reader that knows the history `known` takes `value`: it compares numbers.
    fn taken(&self, rules: Rules, slot: Slot, known: u8) -> bool {
        let value = slot.value;
        let fork = self.backup.map_or(0, |backup| backup.value & 15);
        if rules.check == Check::Read {
            return slot.mark == rules.number(known);
        }
        rules.check == Check::No
            || known == 0
            || rules.number(value >> 4) == rules.number(known) && value >> 4 != 0
            || value >> 4 == 0 && value & 15 <= fork
    }

    /// A put on the way under `name` that the owner holds and no purge revoked. The owner takes one at a time.
    pub(super) fn open(&self, name: u8) -> bool {
        (self.processes.iter().filter_map(|process| process.fill)).any(|fill| {
            fill.sent && fill.name == name && fill.version > self.names[usize::from(name)].fence
        })
    }

    /// Whether the process reads and fills at the store alone.
    fn waits(&self, rules: Rules, at: usize) -> bool {
        rules.wait && self.history > 0 && self.processes[at].known == self.history && !self.waited
    }

    /// The name that the process's next get asks for.
    pub(super) fn asked(&self, rules: Rules, at: usize) -> Option<u8> {
        let (row, history) = self.store(rules, at);
        let known = match (rules.reused(), rules.learn) {
            // The reader of a key for each value learns the version from the store ahead of each get.
            (false, Learn::Store) => history,
            _ => self.processes[at].known,
        };
        if self.waits(rules, at) || !rules.reused() && row.value == 0 {
            return None;
        }
        Some(rules.name(rules.number(known), row) as u8)
    }

    fn save(&mut self, rules: Rules, at: usize) -> Option<()> {
        let (row, history) = self.store(rules, at);
        if self.processes[at].save.is_some() || row.made >= rules.saves {
            return None;
        }
        let mut save = Save {
            step: Step::Committing,
            from: row.version,
            below: if rules.rows == Rows::Kept && history > 0 && history == self.history {
                row.version.max(self.base)
            } else {
                row.version
            },
            number: self.contact(rules, at),
            value: row.value,
        };
        if rules.recipe == Recipe::Purge {
            save.step = if save.high(rules).is_some() {
                Step::Fencing
            } else {
                Step::Fenced
            };
        }
        self.processes[at].save = Some(save);
        Some(())
    }

    /// The commit reaches the store, which takes it where it holds the version that the save read. Returns whether
    /// it took a save over a value that the save had not read.
    fn commit(&mut self, rules: Rules, at: usize) -> Option<bool> {
        let save = self.processes[at].save?;
        if !matches!(save.step, Step::Committing | Step::Fenced) {
            return None;
        }
        let (mut row, history) = self.store(rules, at);
        let named = rules.learn != Learn::Store || save.number == rules.number(history);
        let taken = row.version == save.from && named;
        let held = row.value;
        if taken {
            let start = if rules.above != Above::No && history > 0 && history == self.history {
                self.base
            } else {
                0
            };
            row.version = row.version.max(start) + 1;
            row.made += 1;
            row.value = value(history, row.version);
            self.top = self.top.max(row.version);
            if history == self.history {
                self.row = row;
            } else {
                self.before = row;
            }
        }
        let owes = taken && rules.recipe == Recipe::Commit && save.high(rules).is_some();
        self.processes[at].save = owes.then_some(Save {
            step: Step::Owing,
            ..save
        });
        Some(taken && save.value != held)
    }

    fn get(&mut self, rules: Rules, at: usize) -> Option<u8> {
        let name = self.asked(rules, at)?;
        let slot = self.names[usize::from(name)];
        let known = self.processes[at].known;
        let refused = slot.value != 0 && !self.taken(rules, slot, known);
        if slot.value == 0 && self.open(name) {
            return None;
        }
        if slot.value == 0 || refused {
            let (row, _) = self.store(rules, at);
            if self.processes[at].fill.is_some() || row.value == 0 && slot.value == 0 {
                return None;
            }
            if row.value != 0 {
                let number = self.contact(rules, at);
                self.processes[at].fill = Some(Fill {
                    name: rules.name(number, row) as u8,
                    version: rules.given(number, row.version),
                    value: row.value,
                    mark: if rules.check == Check::Read {
                        number
                    } else {
                        0
                    },
                    sent: false,
                });
            }
        }
        Some(slot.value)
    }

    fn learn(&mut self, rules: Rules, at: usize) -> Option<()> {
        let stale = |process: &Process| process.known < self.history;
        let busy = |process: &Process| process.save.is_some() && rules.learn != Learn::Store;
        if !stale(&self.processes[at]) || busy(&self.processes[at]) {
            return None;
        }
        let all = rules.learn == Learn::Stop;
        if all && (at > 0 || self.processes.iter().any(busy)) {
            return None;
        }
        let history = self.history;
        for (_, process) in (self.processes.iter_mut().enumerate()).filter(|(p, _)| all || *p == at)
        {
            process.known = history;
            process.fill = process.fill.filter(|fill| fill.sent);
        }
        Some(())
    }

    fn sweep(&mut self, rules: Rules) -> Option<()> {
        let told = |process: &Process| process.known == self.history;
        let ready = if rules.last || rules.learn == Learn::Stop {
            self.processes.iter().all(told)
        } else {
            self.processes.iter().any(told)
        };
        if self.history == 0 || self.swept || !ready || rules.sweep == Sweep::None {
            return None;
        }
        self.swept = true;
        for (name, high) in self.swept_names(rules) {
            self.purge(usize::from(name), high);
        }
        Some(())
    }

    /// The names that a sweep purges, and the high end of each purge.
    pub(super) fn swept_names(&self, rules: Rules) -> Vec<(u8, u8)> {
        let number = rules.number(self.history);
        let high = match rules.sweep {
            Sweep::None => 0,
            Sweep::Highest if rules.above != Above::No => self.base,
            Sweep::Past => self.base + 1,
            Sweep::Highest => self.top,
            Sweep::Floor => (number << 4) - 1,
        };
        if rules.reused() {
            let high = (high > 0).then_some(high);
            return (high.into_iter())
                .map(|high| (rules.name(number, Row::default()) as u8, high))
                .collect();
        }
        let from = self.backup.map_or(0, |backup| backup.version) + 1;
        (from..=self.top)
            .map(|version| {
                let row = Row {
                    version,
                    ..Row::default()
                };
                (rules.name(number, row) as u8, rules.given(number, version))
            })
            .collect()
    }

    fn raise(&mut self, rules: Rules, at: usize) -> Option<()> {
        let (row, history) = self.store(rules, at);
        let fill = self.processes[at].fill?;
        let fence = self.names[usize::from(fill.name)].fence;
        let refused = !fill.sent && fill.version <= fence && fill.value == row.value;
        // The raise is a commit of the row under a new version, so it waits for no save of its own process.
        let free = self.processes[at].save.is_none();
        if self.history == 0
            || history != self.history
            || !refused
            || !free
            || row.made > rules.saves
        {
            return None;
        }
        let version = match rules.raise {
            Raise::Never => return None,
            Raise::Purged => fence + 1,
            Raise::Handed => self.top + 1,
        };
        (self.row.version, self.row.made) = (version, self.row.made + 1);
        self.top = self.top.max(version);
        self.processes[at].fill = Some(Fill { version, ..fill });
        Some(())
    }

    fn back(&mut self, rules: Rules) -> Option<()> {
        let backup = self.backup?;
        if self.history == rules.days {
            return None;
        }
        self.before = self.row;
        self.row = Row { made: 0, ..backup };
        if rules.above != Above::No {
            // A row that stands is relabelled above the highest version handed out; one that is gone starts above it.
            let leap = match rules.above {
                Above::Far => rules.saves + 1,
                _ => 0,
            };
            // A start that stood in the store alone went back with it, and the second day starts where the first did.
            let again = (rules.repeats && self.history > 0).then_some(self.base);
            let base = self.top + leap - u8::from(rules.above == Above::Low && self.top > 0);
            self.base = again.unwrap_or(base);
            if rules.rows == Rows::Raised {
                self.row.version = self.base + u8::from(backup.value != 0);
            }
            self.top = self.top.max(self.row.version);
        }
        self.history += 1;
        (self.swept, self.waited) = (false, false);
        Some(())
    }

    /// The state behind `event`, what a get answered (0 for a miss), and whether the store took a save over a
    /// value that it had not read. `None` where the event cannot come.
    pub(super) fn next(self, rules: Rules, event: Event) -> Option<(Self, Option<u8>, bool)> {
        let mut state = self;
        let mut answer = None;
        let mut crossed = false;
        match event {
            Event::Save(p) => state.save(rules, p.into())?,
            Event::Commit(p) => crossed = state.commit(rules, p.into())?,
            Event::Answer(p) => {
                let save = state.processes[usize::from(p)].save?;
                let high = save.high(rules)?;
                state.processes[usize::from(p)].save = match save.step {
                    Step::Owing => None,
                    Step::Fencing => Some(Save {
                        step: Step::Fenced,
                        ..save
                    }),
                    _ => return None,
                };
                state.purge(save.name(rules).into(), high);
            }
            Event::Get(p) => answer = Some(state.get(rules, p.into())?),
            Event::Put(p) => {
                let fill = state.processes[usize::from(p)]
                    .fill
                    .filter(|fill| !fill.sent)?;
                let fence = state.names[usize::from(fill.name)].fence;
                let taken = fill.version > fence && !state.open(fill.name);
                state.processes[usize::from(p)].fill = taken.then_some(Fill { sent: true, ..fill });
            }
            Event::Publish(p) => {
                let fill =
                    (state.processes[usize::from(p)].fill.take()).filter(|fill| fill.sent)?;
                let slot = &mut state.names[usize::from(fill.name)];
                if fill.version > slot.fence {
                    (slot.version, slot.value, slot.mark) = (fill.version, fill.value, fill.mark);
                }
            }
            Event::Raise(p) => state.raise(rules, p.into())?,
            Event::End(name) => {
                let slot = &mut state.names[usize::from(name)];
                if !rules.ends || slot.value == 0 {
                    return None;
                }
                (slot.version, slot.value, slot.mark) = (0, 0, 0);
            }
            Event::Backup => {
                if state.backup.is_some() || state.history > 0 {
                    return None;
                }
                state.backup = Some(state.row);
            }
            Event::Back => state.back(rules)?,
            Event::Learn(p) => state.learn(rules, p.into())?,
            Event::Sweep => state.sweep(rules)?,
            Event::WaitOver => {
                let told = |process: &Process| process.known == self.history;
                let quiet = state
                    .processes
                    .iter()
                    .all(|process| told(process) && process.fill.is_none());
                let gone = state.names.iter().all(|slot| slot.value == 0);
                if !rules.wait || state.history == 0 || state.waited || !quiet || !gone {
                    return None;
                }
                state.waited = true;
            }
        }
        Some((state, answer, crossed))
    }

    /// The state that stands for this one: the two processes in one order, and nothing that these rules never read.
    fn same(mut self, rules: Rules) -> Self {
        self.processes.sort();
        if !rules.split {
            self.before = Row::default();
        }
        if rules.above == Above::No && rules.raise != Raise::Handed && rules.sweep != Sweep::Highest
        {
            self.top = 0;
        }
        if rules.above == Above::No {
            self.base = 0;
        }
        self
    }

    /// Whether the service's repair is behind this state and nothing is under way.
    fn rests(&self, rules: Rules) -> bool {
        let idle = |process: &Process| {
            process.known == self.history && process.save.is_none() && process.fill.is_none()
        };
        self.history > 0
            && self.processes.iter().all(idle)
            && (self.swept || rules.sweep == Sweep::None)
            && (self.waited || !rules.wait)
    }

    /// What the next get of the process `at` meets: the slot that it asks, where it takes the slot's object.
    fn met(&self, rules: Rules, at: usize) -> Option<Slot> {
        let slot = self.names[usize::from(self.asked(rules, at)?)];
        let known = self.processes[at].known;
        (slot.value != 0 && self.taken(rules, slot, known)).then_some(slot)
    }

    /// The version that a fill of the process `at` gives the store's row.
    fn filled(&self, rules: Rules, at: usize) -> u8 {
        let (row, history) = self.store(rules, at);
        let known = if rules.learn == Learn::Store {
            history
        } else {
            self.processes[at].known
        };
        rules.given(rules.number(known), row.version)
    }

    /// What the next get of the process `at` reads that the store does not hold.
    pub(super) fn read(&self, rules: Rules, at: usize) -> Option<Kind> {
        let slot = self.met(rules, at)?;
        let (row, history) = self.store(rules, at);
        if slot.value == row.value {
            return None;
        }
        Some(
            if slot.version == self.filled(rules, at) && row.value != 0 {
                Kind::Twin
            } else if self.own(slot.value, history) {
                Kind::Old
            } else {
                Kind::Lost
            },
        )
    }

    /// Whether the fence refuses the store's row under the name that its fill has.
    fn shut(&self, rules: Rules, at: usize) -> bool {
        let Some(name) = self.asked(rules, at) else {
            return false;
        };
        let (row, _) = self.store(rules, at);
        row.value != 0
            && rules.raise == Raise::Never
            && self.filled(rules, at) <= self.names[usize::from(name)].fence
    }
}

/// A value that a get answers and the store does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// An earlier value of the store's own past.
    Old,
    /// A value of a history that the store left.
    Lost,
    /// A value of another history under the version that the store's own value has now.
    Twin,
}

/// What [`explore`] found. The counts of `rest` and behind it are of states of rest behind the repair.
#[derive(Debug, Clone, Default)]
pub(super) struct Found {
    pub(super) states: usize,
    pub(super) rest: usize,
    /// Those whose next get reads an old value, a lost one, and a lost one under the version of the store's own.
    pub(super) reads: [usize; 3],
    /// Those in which no put of the store's value is taken.
    pub(super) shut: usize,
    /// The states behind the day, of rest or not, whose next get reads a twin.
    pub(super) twins: usize,
    /// The commits of all states that the store took over a value that their save had not read.
    pub(super) crossed: usize,
    /// The shortest walk to each of `reads`, and to a shut state.
    pub(super) walks: [Option<Vec<Event>>; 4],
}

pub(super) fn events() -> Vec<Event> {
    let mut events: Vec<_> = [
        Event::Save as fn(u8) -> Event,
        Event::Commit,
        Event::Answer,
        Event::Get,
        Event::Put,
        Event::Publish,
        Event::Raise,
        Event::Learn,
    ]
    .iter()
    .flat_map(|event| [event(0), event(1)])
    .collect();
    events.extend((0..NAMES as u8).map(Event::End));
    events.extend([Event::Backup, Event::Back, Event::Sweep, Event::WaitOver]);
    events
}

/// The states that one walk of the model may hold: about 200 bytes each, 8 GB at the bound.
const MOST: usize = 40_000_000;

pub(super) fn explore(rules: Rules) -> Found {
    let mut found = Found::default();
    let mut from: Vec<(u32, Event)> = vec![(0, Event::Backup)];
    let mut seen: HashMap<State, u32> = HashMap::from([(State::first().same(rules), 0)]);
    let mut queue = VecDeque::from([State::first()]);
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
        let read = state.read(rules, 0).or(state.read(rules, 1));
        found.twins += usize::from(state.history > 0 && read == Some(Kind::Twin));
        if state.rests(rules) {
            found.rest += 1;
            if let Some(kind) = read {
                found.reads[kind as usize] += 1;
                walk(kind as usize, &mut found);
            }
            if state.shut(rules, 0) {
                found.shut += 1;
                walk(3, &mut found);
            }
        }
        for event in &events {
            if let Some((next, _, crossed)) = state.next(rules, *event) {
                found.crossed += usize::from(crossed);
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
