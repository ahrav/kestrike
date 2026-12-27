//! A breadth-first search over the worlds of a [`Model`]: from one root, every enabled action of every reached state
//! in the model's fixed action order, with each reached world judged by the model's monitor hook and stored once by
//! its canonical form.
//!
//! - SHORTEST: states are expanded in the order they were reached, a depth at a time, so every state at depth `d` is
//!   expanded before any state at depth `d + 1`, and the first violation the search meets ends a shortest action path
//!   that breaks a monitor. The model's action order breaks ties between shortest paths.
//! - DETERMINISTIC: that order and the model's action order fix the traversal, so a deterministic model yields
//!   the same totals, observations and paths for the same cap; canonical forms and observed names are kept in
//!   ordered sets.
//! - ORDERED-MERGE: a depth's states are expanded in rounds of at most [`ROUND`], and a round's states may be
//!   expanded on several threads at once, each state by one thread. A thread applies a state's enabled actions to
//!   the state alone, reads the stored forms as the round's start left them, and keeps the names its own steps
//!   recorded; of the search's state it writes nothing. The calling thread then takes the round's applied actions
//!   in the states' order and, for one state, in the model's action order, and it alone counts transitions against
//!   the cap, records the observed names, reports a failure, stores forms and extends the next depth. With a step
//!   that added a name to its thread's names comes a copy of them. A thread claims a round's states in rising
//!   order and a round is merged before the next begins, so each name of a copy was recorded by that step or by
//!   one the calling thread takes ahead of it. So a search's report is the one a single thread that expands one
//!   state at a time gives, at every thread count: the same verdict, path, totals and names. Where that thread
//!   would stop, at the cap or a failure, the round's later actions are discarded uncounted and their names
//!   unrecorded, and a panic one of them raised is dropped with them; a panic the single thread would reach is
//!   raised again on the calling thread in its place.
//! - The search returns [`Verdict::Incomplete`] when the transition cap stops exploration, and
//!   [`Verdict::Unexpected`] when a step returns `Err`, before the monitor judges that step. A refusal the model
//!   carries in a successful step's event reaches the monitor.
//! - [`replay`] applies one supplied path and judges only the worlds on it. It applies an action only when the action
//!   is in the model's alphabet and enabled in the current world, the search's own action domain, and reports the
//!   first other action as [`End::Disabled`].

use std::any::Any;
use std::collections::BTreeSet;
use std::fmt::Debug;
use std::num::NonZero;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// The most states one round expands on several threads before the calling thread merges them: it bounds the
/// successors a round holds at once and the work a stop discards. A search on one thread takes a state a round.
const ROUND: usize = 8192;

/// The states a thread claims from a round at a time.
const CLAIM: usize = 16;

/// The most threads [`search`] expands a round on. The merge runs on the calling thread alone, so each further thread
/// shortens a search by less, and it takes a CPU from the cases a test target runs beside the search.
const THREADS: usize = 8;

/// A model is shared by the threads that expand a round, a world and a canonical form are read by them and handed
/// to the calling thread, and an event stays on the thread whose step returned it.
pub(crate) trait Model: Sync {
    type World: Clone + Send + Sync;
    type Action: Copy + Debug + PartialEq + Send + Sync;
    /// What one step reports to the monitor hook beside the next world, such as the write the step committed.
    type Event;
    /// A world's canonical form: two worlds with one form have the same enabled actions and verdicts, and each action
    /// takes them to worlds with one form; the names a step records in [`Seen`] may differ between them.
    type Canon: Ord + Send + Sync;

    fn root(&self) -> Self::World;

    /// Every action, in the fixed order the search tries them at each state.
    fn alphabet(&self) -> &[Self::Action];

    fn enabled(&self, world: &Self::World, action: Self::Action) -> bool;

    /// The kind of `action`; [`Seen::kinds`] records it when the search applies the action.
    fn kind(&self, action: Self::Action) -> &'static str;

    /// The successor of `world` under `action` and the step's event. The step records the decisions it calls and
    /// the witnesses it observes in `seen`.
    ///
    /// # Errors
    ///
    /// The model's description of a refusal that ends the search as a failure.
    fn step(
        &self,
        world: &Self::World,
        action: Self::Action,
        seen: &mut Seen,
    ) -> Result<(Self::World, Self::Event), String>;

    /// The first property `world` breaks, judged after the step that reported `event`, or at the root when `event`
    /// is `None`.
    fn monitor(&self, world: &Self::World, event: Option<&Self::Event>) -> Option<&'static str>;

    fn canonical(&self, world: &Self::World) -> Self::Canon;
}

/// The names a search observed: the production decisions its steps called, the witnesses they reported and the
/// action kinds it applied.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) decisions: BTreeSet<&'static str>,
    pub(crate) witnesses: BTreeSet<&'static str>,
    pub(crate) kinds: BTreeSet<&'static str>,
}

impl Seen {
    pub(crate) fn decision(&mut self, name: &'static str) {
        self.decisions.insert(name);
    }

    pub(crate) fn witness(&mut self, name: &'static str) {
        self.witnesses.insert(name);
    }

    /// Adds every name `other` holds.
    fn absorb(&mut self, other: Seen) {
        self.decisions.extend(other.decisions);
        self.witnesses.extend(other.witnesses);
        self.kinds.extend(other.kinds);
    }

    /// The names held. A step only adds names, so a count that a step leaves as it was shows the step added none.
    fn count(&self) -> usize {
        self.decisions.len() + self.witnesses.len() + self.kinds.len()
    }
}

/// How a search ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict<A> {
    /// Every state within the bound was reached and expanded, and every monitor held.
    Exhaustive,
    /// The transition cap stopped the search before it exhausted the bound.
    Incomplete,
    /// The world `path` reaches from the root breaks `property`; `path` is a shortest path that breaks a monitor.
    Violation {
        property: &'static str,
        path: Vec<A>,
    },
    /// The last action of `path` returned a refusal the model treats as a failure of the search.
    Unexpected { refusal: String, path: Vec<A> },
}

/// Totals of one search: distinct states stored, transitions applied and the depth of the deepest stored state.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) states: usize,
    pub(crate) transitions: u64,
    pub(crate) depth: u32,
}

#[derive(Debug)]
pub(crate) struct Report<A> {
    pub(crate) verdict: Verdict<A>,
    pub(crate) totals: Totals,
    pub(crate) seen: Seen,
}

/// What one applied action reached.
enum Reached<M: Model> {
    /// The step returned a refusal.
    Refused(String),
    /// The monitor rejected the successor.
    Broken(&'static str),
    /// The successor's form was stored before the round began.
    Stored,
    /// A successor, with its form, that no round before this one stored. The box keeps the moves from the step to
    /// the next depth short of a world's size.
    Fresh(M::Canon, Box<M::World>),
}

/// One enabled action applied to a state: what it reached, and the names its thread held once its step returned
/// where the step added one to them.
struct Applied<M: Model> {
    action: M::Action,
    named: Option<Seen>,
    reached: Reached<M>,
}

/// A state's enabled actions, applied in the model's action order up to the first that ends a search.
struct Expansion<M: Model> {
    applied: Vec<Applied<M>>,
    /// The payload of a panic that ended the expansion behind `applied`, and whether the action it unwound from was
    /// enabled: a panic of the enabling check comes ahead of that action's count against the cap, and a panic of
    /// its step, monitor or canonical form behind it.
    unwound: Option<(bool, Box<dyn Any + Send>)>,
}

/// Applies each enabled action of `world`, in the model's action order, and stops behind the first whose step
/// refuses or whose successor breaks a monitor, since no search applies an action of that state behind it. Each
/// step records into `names`, the names of the thread that makes the expansion.
fn expand<M: Model>(
    model: &M,
    world: &M::World,
    stored: &BTreeSet<M::Canon>,
    names: &mut Seen,
) -> Expansion<M> {
    let mut applied = Vec::new();
    let mut enabled = false;
    // The closure borrows the model, the world and the stored forms shared and writes its two locals and the
    // thread's names. A panic leaves the locals whole, and the names it leaves hold at most what the unwound step
    // recorded, which reaches a report only behind that step, where the calling thread raises the panic again.
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        for &action in model.alphabet() {
            enabled = false;
            if !model.enabled(world, action) {
                continue;
            }
            enabled = true;
            let held = names.count();
            let stepped = model.step(world, action, names);
            let named = (names.count() > held).then(|| names.clone());
            let reached = match stepped {
                Err(refusal) => Reached::Refused(refusal),
                Ok((next, event)) => match model.monitor(&next, Some(&event)) {
                    Some(property) => Reached::Broken(property),
                    None => {
                        let canon = model.canonical(&next);
                        if stored.contains(&canon) {
                            Reached::Stored
                        } else {
                            Reached::Fresh(canon, Box::new(next))
                        }
                    }
                },
            };
            let ends = matches!(reached, Reached::Refused(_) | Reached::Broken(_));
            applied.push(Applied {
                action,
                named,
                reached,
            });
            if ends {
                break;
            }
        }
    }))
    .err()
    .map(|payload| (enabled, payload));
    Expansion { applied, unwound }
}

/// The expansion of each state of `round`, in the round's order, made on at most as many threads as `names` holds
/// entries, the calling thread among them, each thread recording into its own entry. A thread claims [`CLAIM`]
/// states at a time, in rising order, so a round of at most that many runs on the calling thread alone.
fn expand_round<M: Model>(
    model: &M,
    round: &[(Box<M::World>, usize)],
    stored: &BTreeSet<M::Canon>,
    names: &mut [Seen],
) -> Vec<Expansion<M>> {
    let (own, others) = names.split_first_mut().expect("the calling thread's names");
    let spawned = others
        .len()
        .min(round.len().div_ceil(CLAIM).saturating_sub(1));
    if spawned == 0 {
        let one = |(world, _): &(Box<M::World>, usize)| expand(model, world, stored, own);
        return round.iter().map(one).collect();
    }
    let claimed = AtomicUsize::new(0);
    let work = |names: &mut Seen| {
        let mut claims = Vec::new();
        loop {
            // The counter orders nothing but the claims themselves: each claim is read once, by the thread that
            // drew its start.
            let from = claimed.fetch_add(CLAIM, Ordering::Relaxed);
            let end = round.len().min(from.saturating_add(CLAIM));
            let Some(states) = round.get(from..end).filter(|states| !states.is_empty()) else {
                return claims;
            };
            let one = |(world, _): &(Box<M::World>, usize)| expand(model, world, stored, names);
            claims.push((from, states.iter().map(one).collect::<Vec<_>>()));
        }
    };
    let mut claims = thread::scope(|scope| {
        // A thread the system refuses is left out: the counter hands its claims to the threads that run.
        let others: Vec<_> = others[..spawned]
            .iter_mut()
            .filter_map(|names| {
                thread::Builder::new()
                    .spawn_scoped(scope, move || work(names))
                    .ok()
            })
            .collect();
        let mut claims = work(own);
        for other in others {
            claims.extend(
                other
                    .join()
                    .expect("an expansion catches its model's panic"),
            );
        }
        claims
    });
    claims.sort_unstable_by_key(|&(from, _)| from);
    claims.into_iter().flat_map(|(_, states)| states).collect()
}

/// Searches `model` from its root, applying at most `cap` transitions, with each round expanded on up to
/// [`THREADS`] of the threads the process may run at once.
pub(crate) fn search<M: Model>(model: &M, cap: u64) -> Report<M::Action> {
    let threads = thread::available_parallelism().map_or(1, NonZero::get);
    search_on(model, cap, threads.min(THREADS))
}

/// Searches `model` from its root, applying at most `cap` transitions, with each round expanded on at most
/// `threads` threads. The report is the same for every `threads`, as ORDERED-MERGE states.
pub(crate) fn search_on<M: Model>(model: &M, cap: u64, threads: usize) -> Report<M::Action> {
    let root = model.root();
    let mut seen = Seen::default();
    let mut totals = Totals {
        states: 1,
        ..Totals::default()
    };
    let report = |verdict, totals, seen| Report {
        verdict,
        totals,
        seen,
    };
    if let Some(property) = model.monitor(&root, None) {
        let verdict = Verdict::Violation {
            property,
            path: Vec::new(),
        };
        return report(verdict, totals, seen);
    }
    let mut stored = BTreeSet::from([model.canonical(&root)]);
    // Each stored state's parent and the action that reached it, for the path of a failure.
    let mut nodes: Vec<Option<(usize, M::Action)>> = vec![None];
    // The states of one depth with their nodes, in the order they were stored.
    let mut level = vec![(Box::new(root), 0_usize)];
    let mut depth = 0_u32;
    // The names each expanding thread holds, the calling thread's first.
    let mut names = vec![Seen::default(); threads.max(1)];
    // One thread merges each state's actions behind its expansion, so no successor waits for a round's end.
    let round = if threads > 1 { ROUND } else { 1 };
    while !level.is_empty() {
        let mut below = Vec::new();
        for round in level.chunks(round) {
            let expansions = expand_round(model, round, &stored, &mut names);
            for (&(_, node), expansion) in round.iter().zip(expansions) {
                for applied in expansion.applied {
                    let action = applied.action;
                    if totals.transitions == cap {
                        return report(Verdict::Incomplete, totals, seen);
                    }
                    totals.transitions += 1;
                    seen.kinds.insert(model.kind(action));
                    if let Some(named) = applied.named {
                        seen.absorb(named);
                    }
                    match applied.reached {
                        Reached::Refused(refusal) => {
                            let path = path_to(&nodes, node, action);
                            return report(Verdict::Unexpected { refusal, path }, totals, seen);
                        }
                        Reached::Broken(property) => {
                            let path = path_to(&nodes, node, action);
                            return report(Verdict::Violation { property, path }, totals, seen);
                        }
                        Reached::Stored => {}
                        Reached::Fresh(canon, next) => {
                            // A state earlier in this round may have stored the form.
                            if stored.insert(canon) {
                                nodes.push(Some((node, action)));
                                totals.states += 1;
                                totals.depth = depth + 1;
                                below.push((next, nodes.len() - 1));
                            }
                        }
                    }
                }
                if let Some((enabled, payload)) = expansion.unwound {
                    if enabled && totals.transitions == cap {
                        return report(Verdict::Incomplete, totals, seen);
                    }
                    resume_unwind(payload);
                }
            }
        }
        level = below;
        depth += 1;
    }
    report(Verdict::Exhaustive, totals, seen)
}

/// The actions from the root to stored state `node`, then `last`.
fn path_to<A: Copy>(nodes: &[Option<(usize, A)>], mut node: usize, last: A) -> Vec<A> {
    let mut path = vec![last];
    while let Some((parent, action)) = nodes[node] {
        path.push(action);
        node = parent;
    }
    path.reverse();
    path
}

/// How a replay of a fixed path ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum End<A> {
    /// Every action of the path ran and every monitor held. A replay judges only the worlds on its path.
    Applied,
    /// The action at index `at` of the path lies outside the model's alphabet or is disabled in the world the actions
    /// before it reach; the replay applied only those earlier actions.
    Disabled { at: usize, action: A },
    /// The world the prefix `path` of the replayed path reaches breaks `property`: the empty prefix when the root
    /// breaks it, otherwise the prefix through the step that broke it.
    Violation {
        property: &'static str,
        path: Vec<A>,
    },
    /// The last action of `path` returned a refusal the model treats as a failure.
    Unexpected { refusal: String, path: Vec<A> },
}

/// One replay of a fixed path from the root: the event of each step it applied, how it ended, and the last world it
/// reached.
pub(crate) struct Replay<M: Model> {
    pub(crate) events: Vec<M::Event>,
    pub(crate) end: End<M::Action>,
    pub(crate) world: M::World,
}

/// Applies `path` from `model`'s root, judging every reached world, and stops at the first broken monitor, at the
/// first step that returns `Err`, or at the first action outside the model's alphabet or disabled in the current
/// world, as the search's own action domain does.
pub(crate) fn replay<M: Model>(model: &M, path: &[M::Action]) -> Replay<M> {
    let mut world = model.root();
    let mut seen = Seen::default();
    let mut events = Vec::new();
    let broken = |property: Option<&'static str>, at: usize| {
        property.map(|property| End::Violation {
            property,
            path: path[..at].to_vec(),
        })
    };
    if let Some(end) = broken(model.monitor(&world, None), 0) {
        return Replay { events, end, world };
    }
    for (at, &action) in path.iter().enumerate() {
        if !model.alphabet().contains(&action) || !model.enabled(&world, action) {
            let end = End::Disabled { at, action };
            return Replay { events, end, world };
        }
        let (next, event) = match model.step(&world, action, &mut seen) {
            Ok(stepped) => stepped,
            Err(refusal) => {
                let path = path[..=at].to_vec();
                let end = End::Unexpected { refusal, path };
                return Replay { events, end, world };
            }
        };
        let property = model.monitor(&next, Some(&event));
        events.push(event);
        world = next;
        if let Some(end) = broken(property, at + 1) {
            return Replay { events, end, world };
        }
    }
    Replay {
        events,
        end: End::Applied,
        world,
    }
}

impl<M: Model> Replay<M> {
    pub(crate) fn last(&self) -> &M::Event {
        self.events.last().expect("the replay applied a step")
    }
}

/// Searching `planted` under `cap` must report a violation of `property` along `path`. Replaying `path` on
/// `baseline` must apply every step with every monitor holding. `control` returns the baseline replay.
pub(crate) fn control<M: Model>(
    planted: &M,
    baseline: &M,
    cap: u64,
    property: &'static str,
    path: &[M::Action],
) -> Replay<M> {
    let path = path.to_vec();
    assert_eq!(
        search(planted, cap).verdict,
        Verdict::Violation {
            property,
            path: path.clone()
        }
    );
    let replayed = replay(baseline, &path);
    assert_eq!(replayed.end, End::Applied);
    replayed
}
