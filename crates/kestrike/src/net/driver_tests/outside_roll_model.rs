//! A model of a service whose client processes end and start again while it saves one key, with one owner beside it.
//!
//! A save commits version `v + 1` at the origin and purges versions 1 through `v`, in one of the two orders of
//! `docs/agents/hosted-client.md`, "The order of a save". A process can end at any point of a save or of a fill. What
//! it had on the way to the owner is taken only ahead of the next session of its principal, and what it had on the
//! way to the origin can land later. [`explore`] reaches every state of the model under one set of [`Rules`] and
//! counts those in which nothing is under way and the cache holds an older version than the origin.

use std::collections::{HashMap, VecDeque};

/// Where a service keeps the debt of a purge: the save that it began and whose purge no answer confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Debt {
    Nowhere,
    /// Beside the value, written by the commit itself.
    Origin,
    /// Nothing is written for it: a process reads the origin's versions at its start and purges below each.
    Versions,
    /// In a file of the host, written ahead of the commit.
    File,
    /// In the other process, told ahead of the commit.
    Other,
}

/// How the service saves, ends and starts, and what can happen to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Rules {
    /// The purge and its answer stand ahead of the commit.
    pub(super) purge_first: bool,
    pub(super) debt: Debt,
    /// A process that is up pays a debt that it finds at any time, and not at its start alone.
    pub(super) always: bool,
    /// Every process ends behind its saves and fills alone.
    pub(super) waits: bool,
    /// A commit can land at the origin behind the end of the process that sent it.
    pub(super) late: bool,
    /// A process ends only while the other one is up and has looked for its debts.
    pub(super) paced: bool,
    /// Both processes can be down at one time.
    pub(super) both: bool,
    /// A process that starts looks for its debts ahead of its first save.
    pub(super) ahead: bool,
    /// The saves and the ends that a walk makes at most.
    pub(super) saves: u8,
    pub(super) ends: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) enum Save {
    #[default]
    None,
    /// The commit that follows version `v` is on the way to the origin.
    Committing(u8),
    /// The purge of 1 through `v` is owed, and then on the way to the owner.
    Owing(u8),
    Purging(u8),
    /// The purge that stands ahead of the commit is on the way, and then answered.
    Fencing(u8),
    Fenced(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) struct Process {
    pub(super) up: bool,
    /// Behind its start it has yet to look for debts.
    fresh: bool,
    pub(super) save: Save,
    /// A put on the way: the version that a missed get read at the origin, and whether its frames left.
    pub(super) fill: Option<(u8, bool)>,
    /// The file of its host, and what it keeps for the other process.
    file: Option<u8>,
    told: Option<u8>,
    /// What an ended process left on the way: a commit, a purge and a put.
    late_commit: Option<u8>,
    late_purge: Option<u8>,
    late_put: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct State {
    pub(super) version: u8,
    /// The owner's object, or 0, and its fence.
    pub(super) object: u8,
    pub(super) fence: u8,
    /// The debt beside the value: the highest version whose purge is owed.
    owed: u8,
    pub(super) processes: [Process; 2],
    ends: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Event {
    /// The process begins a save; its commit lands; its purge leaves; the owner takes it and the answer is read.
    Save(u8),
    Commit(u8),
    Purge(u8),
    Answer(u8),
    /// Its get: a hit, or a miss that reads the origin. Its put leaves; the owner takes it.
    Get(u8),
    Put(u8),
    Publish(u8),
    End(u8),
    Start(u8),
    /// It pays each debt that it finds.
    Pay(u8),
    /// What the ended process left on the way lands.
    LateCommit(u8),
    /// The commit that was on the way never lands.
    LostCommit(u8),
    LatePurge(u8),
    LatePut(u8),
}

impl State {
    pub(super) fn first() -> Self {
        let up = Process {
            up: true,
            ..Process::default()
        };
        Self {
            version: 1,
            object: 0,
            fence: 0,
            owed: 0,
            processes: [up; 2],
            ends: 0,
        }
    }

    fn apply(&mut self, high: u8) {
        if self.object <= high {
            self.object = 0;
        }
        self.fence = self.fence.max(high);
    }

    fn commit(&mut self, rules: Rules, from: u8) -> bool {
        let lands = self.version == from;
        if lands {
            self.version += 1;
            if rules.debt == Debt::Origin && !rules.purge_first {
                self.owed = self.owed.max(from);
            }
        }
        lands
    }

    /// The purge of 1 through `high` was answered to the process `at`, which strikes each debt that it covers.
    fn struck(&mut self, at: usize, high: u8) {
        self.apply(high);
        if self.owed <= high {
            self.owed = 0;
        }
        self.processes[at].file = self.processes[at].file.filter(|owed| *owed > high);
        let told = &mut self.processes[1 - at].told;
        *told = told.filter(|owed| *owed > high);
    }

    /// The highest version whose purge the process `at` finds owed.
    pub(super) fn found(&self, rules: Rules, at: usize) -> Option<u8> {
        let (own, other) = (&self.processes[at], &self.processes[1 - at]);
        match rules.debt {
            Debt::Nowhere => None,
            Debt::Origin => Some(self.owed).filter(|owed| *owed > 0),
            Debt::Versions => Some(self.version - 1).filter(|below| *below > self.fence),
            Debt::File => own.file.filter(|_| own.save == Save::None),
            Debt::Other => (other.told.filter(|_| own.fresh)).or(own.told.filter(|_| !other.up)),
        }
    }

    /// The state behind `event`, with what a get answered: 0 for a miss. `None` where the event cannot come.
    pub(super) fn next(self, rules: Rules, event: Event) -> Option<(Self, Option<u8>)> {
        let mut state = self;
        let mut answer = None;
        match event {
            Event::Save(p) => {
                let (at, version) = (usize::from(p), state.version);
                let free = state.processes[at].up && state.processes[at].save == Save::None;
                let early = rules.ahead && state.processes[at].fresh;
                if !free || early || version > rules.saves {
                    return None;
                }
                state.processes[at].save = if rules.purge_first {
                    Save::Fencing(version)
                } else {
                    Save::Committing(version)
                };
                if !rules.purge_first && rules.debt == Debt::File {
                    let file = &mut state.processes[at].file;
                    *file = (*file).max(Some(version));
                }
                let keeper = &mut state.processes[1 - at];
                if !rules.purge_first && rules.debt == Debt::Other && keeper.up {
                    keeper.told = keeper.told.max(Some(version));
                }
            }
            Event::Commit(p) => {
                let at = usize::from(p);
                let save = state.processes[at].save;
                state.processes[at].save = match save {
                    Save::Committing(from) if state.commit(rules, from) => Save::Owing(from),
                    Save::Committing(_) => Save::None,
                    Save::Fenced(from) => {
                        state.commit(rules, from);
                        Save::None
                    }
                    _ => return None,
                };
            }
            Event::Purge(p) => {
                let save = &mut state.processes[usize::from(p)].save;
                let Save::Owing(high) = *save else {
                    return None;
                };
                *save = Save::Purging(high);
            }
            Event::Answer(p) => {
                let at = usize::from(p);
                state.processes[at].save = match state.processes[at].save {
                    Save::Purging(high) => {
                        state.struck(at, high);
                        Save::None
                    }
                    Save::Fencing(high) => {
                        state.apply(high);
                        Save::Fenced(high)
                    }
                    _ => return None,
                };
            }
            Event::Get(p) => {
                let (version, object) = (state.version, state.object);
                let open = state.open();
                let process = &mut state.processes[usize::from(p)];
                if !process.up || object == 0 && (process.fill.is_some() || open.is_some()) {
                    return None;
                }
                if object == 0 {
                    process.fill = Some((version, false));
                }
                answer = Some(object);
            }
            Event::Put(p) => {
                let (version, sent) = state.processes[usize::from(p)].fill?;
                if sent {
                    return None;
                }
                // The owner refuses a put that begins beside an open one of its key, or under its fence.
                let taken = state.open().is_none() && version > state.fence;
                state.processes[usize::from(p)].fill = taken.then_some((version, true));
            }
            Event::Publish(p) => {
                let (version, sent) = state.processes[usize::from(p)].fill?;
                if !sent {
                    return None;
                }
                state.processes[usize::from(p)].fill = None;
                state.publish(version);
            }
            Event::End(p) => {
                let at = usize::from(p);
                let own = state.processes[at];
                let idle = own.save == Save::None && own.fill.is_none();
                let alone = !state.processes[1 - at].up;
                let waiting = state.processes[1 - at].fresh;
                if !own.up
                    || state.ends == rules.ends
                    || rules.waits && !idle
                    || alone && !rules.both
                    || rules.paced && (alone || waiting)
                {
                    return None;
                }
                state.ends += 1;
                let sent = match own.save {
                    Save::Committing(from) | Save::Fenced(from) => Some(from),
                    _ => None,
                };
                state.processes[at] = Process {
                    file: own.file,
                    late_commit: own.late_commit.or(sent.filter(|_| rules.late)),
                    late_purge: match own.save {
                        Save::Purging(high) | Save::Fencing(high) => Some(high),
                        _ => None,
                    },
                    late_put: own
                        .fill
                        .filter(|(_, sent)| *sent)
                        .map(|(version, _)| version),
                    ..Process::default()
                };
            }
            Event::Start(p) => {
                let own = &mut state.processes[usize::from(p)];
                if own.up {
                    return None;
                }
                *own = Process {
                    up: true,
                    fresh: true,
                    file: own.file,
                    late_commit: own.late_commit,
                    ..Process::default()
                };
            }
            Event::Pay(p) => {
                let at = usize::from(p);
                let own = state.processes[at];
                let found = state.found(rules, at);
                let between = own.save == Save::None;
                if !own.up || !own.fresh && (!rules.always || !between || found.is_none()) {
                    return None;
                }
                state.processes[at].fresh = false;
                if let Some(high) = found {
                    state.apply(high);
                    match rules.debt {
                        Debt::Origin => state.owed = 0,
                        Debt::File => state.processes[at].file = None,
                        Debt::Other if own.fresh && state.processes[1 - at].told.is_some() => {
                            state.processes[1 - at].told = None;
                        }
                        Debt::Other => state.processes[at].told = None,
                        Debt::Nowhere | Debt::Versions => {}
                    }
                }
            }
            Event::LateCommit(p) => {
                let from = state.processes[usize::from(p)].late_commit.take()?;
                state.commit(rules, from);
            }
            Event::LostCommit(p) => {
                state.processes[usize::from(p)].late_commit.take()?;
            }
            Event::LatePurge(p) => {
                let high = state.processes[usize::from(p)].late_purge.take()?;
                state.apply(high);
            }
            Event::LatePut(p) => {
                let version = state.processes[usize::from(p)].late_put.take()?;
                state.publish(version);
            }
        }
        Some((state, answer))
    }

    /// The put on the way whose attempt the owner holds: no purge revoked it. The owner takes one at a time.
    pub(super) fn open(&self) -> Option<u8> {
        let sent = |process: &Process| {
            process
                .fill
                .filter(|(_, sent)| *sent)
                .map(|(version, _)| version)
        };
        (self.processes.iter())
            .filter_map(|process| sent(process).or(process.late_put))
            .find(|version| *version > self.fence)
    }

    fn publish(&mut self, version: u8) {
        if version > self.fence {
            self.object = version;
        }
    }
}

/// What a state with nothing under way reads: every process looked for its debts, no save, fill or commit is under
/// way, and no process that is up finds a debt that it pays.
impl State {
    fn rests(&self, rules: Rules) -> bool {
        [0, 1].iter().all(|at| {
            let own = &self.processes[*at];
            let paid = !rules.always || self.found(rules, *at).is_none();
            let idle = own.save == Save::None && own.fill.is_none() && !own.fresh && paid;
            own.late_commit.is_none() && (!own.up || idle)
        })
    }

    pub(super) fn stale(&self) -> bool {
        self.object != 0 && self.object < self.version
    }

    fn up(&self) -> usize {
        self.processes.iter().filter(|process| process.up).count()
    }
}

/// What [`explore`] found: the states, those of rest with both processes up and with one of them gone, the stale
/// ones of each, and the resting ones whose key no process can fill.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Found {
    pub(super) states: usize,
    pub(super) rest: [usize; 2],
    pub(super) stale: [usize; 2],
    pub(super) shut: [usize; 2],
    /// The shortest walk to a stale state of rest, with both up and with one gone.
    pub(super) walks: [Option<Vec<Event>>; 2],
}

/// Every event of the model.
pub(super) fn events() -> Vec<Event> {
    [
        Event::Save as fn(u8) -> Event,
        Event::Commit,
        Event::Purge,
        Event::Answer,
        Event::Get,
        Event::Put,
        Event::Publish,
        Event::End,
        Event::Start,
        Event::Pay,
        Event::LateCommit,
        Event::LostCommit,
        Event::LatePurge,
        Event::LatePut,
    ]
    .iter()
    .flat_map(|event| [event(0), event(1)])
    .collect()
}

pub(super) fn explore(rules: Rules) -> Found {
    let mut found = Found::default();
    let mut from: HashMap<State, Option<(State, Event)>> = HashMap::from([(State::first(), None)]);
    let mut queue = VecDeque::from([State::first()]);
    let events = events();
    while let Some(state) = queue.pop_front() {
        found.states += 1;
        assert!(from.len() < 60_000_000, "the walk ends inside its memory");
        assert!(
            state.object == 0 || state.object > state.fence,
            "the fence holds"
        );
        let up = state.up();
        if up > 0 && state.rests(rules) {
            let side = 2 - up;
            found.rest[side] += 1;
            found.shut[side] += usize::from(state.fence >= state.version);
            if state.stale() {
                found.stale[side] += 1;
                if found.walks[side].is_none() {
                    let (mut walk, mut at) = (Vec::new(), state);
                    while let Some((before, event)) = from[&at] {
                        walk.push(event);
                        at = before;
                    }
                    walk.reverse();
                    found.walks[side] = Some(walk);
                }
            }
        }
        for event in &events {
            if let Some((next, _)) = state.next(rules, *event)
                && !from.contains_key(&next)
            {
                from.insert(next, Some((state, *event)));
                queue.push_back(next);
            }
        }
    }
    found
}

/// The sets of rules that a row of the result names.
pub(super) fn sets(most: u8) -> Vec<Rules> {
    let mut sets = Vec::new();
    for (late, both) in [(false, false), (true, false), (true, true)] {
        let plain = Rules {
            purge_first: false,
            debt: Debt::Nowhere,
            always: false,
            waits: false,
            late,
            paced: false,
            ahead: true,
            saves: most,
            ends: most,
            both,
        };
        sets.push(plain);
        sets.push(Rules {
            waits: true,
            ..plain
        });
        if !both {
            sets.push(Rules {
                debt: Debt::File,
                always: true,
                ahead: false,
                ..plain
            });
            sets.push(Rules {
                debt: Debt::Other,
                always: true,
                paced: true,
                ..plain
            });
        }
        for debt in [Debt::Origin, Debt::Versions, Debt::File, Debt::Other] {
            for always in [false, true] {
                sets.push(Rules {
                    debt,
                    always,
                    ..plain
                });
            }
        }
        sets.push(Rules {
            purge_first: true,
            ..plain
        });
    }
    sets
}
