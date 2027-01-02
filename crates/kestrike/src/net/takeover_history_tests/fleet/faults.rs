//! The fleet's fault script: actor-scoped store arms and outage windows, the hosts' reachability and delay matrix,
//! and episodes. An episode fires once, at the first step of the script at which its trigger holds, applies its
//! action to the hosts of its scope, and undoes the action at the first step `heal` rounds or more later when it
//! names a heal. The fleet steps the script once a host turn. A takeover's bring-up and a drain of the GETs in
//! flight run their rounds inside one turn, so an episode that falls due during them fires when that turn ends.
//! A store outage, a store latency and an unknown-reply window end on the store's clock, `heal` rounds after the
//! firing, whichever round the script's next step falls in.
//!
//! The legal profile admits the faults a correct deployment meets: a host crash and its return, a pause, a link drop, a
//! delay, a partition, an isolation, a contract store arm, a store outage, store latency, a window of unknown write
//! replies, a zone's control-plane outage, a volume's stall, loss, window of device errors or control-plane
//! impairment, the operator's release of a held replacement, a planned handoff, a report that reaches its zone loop
//! altered, and an attachment of a fleet volume that no actor of the fleet made. Each `Action::Store` arm, store
//! outage, store latency and unknown-reply episode, but no `Action::StoreWrite` arm, keeps a
//! [`Window`] of every actor's request counts at its firing, at its heal and one first recovery window after the heal
//! ([`RECOVERY_ROUNDS`], or [`OWNER_RECOVERY_ROUNDS`] for a window over serving duties alone), so the heal is a phase
//! of its own. The fleet calls [`Faults::round`] at the start of every round, which records a timed store window's heal
//! in the round the store's clock ends it and closes each first recovery window in the round it ends, so a window's
//! counts and its rounds share one boundary whichever round the script's next step falls in. A hostile kind breaks a
//! premise of the fleet's rules, and only the [`Hostile`] profile of that kind admits it. Before the run starts,
//! [`Faults::admit`] checks each episode against the run's profile.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::storage::store::Key;
use crate::storage::store::sim::{ActorFaults, Arm, Counts, Sent};

/// Rounds count from the first host round.
#[derive(Clone, Copy)]
pub(super) enum Trigger {
    AtTime(u64),
    /// The `occurrence`-th time, counted from 1, that the fleet log records `pattern`.
    After(Pattern, u32),
    /// The first round at whose start the predicate over the fleet's state holds.
    When(fn(&super::Fleet<'_>) -> bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pattern {
    /// A takeover returned its session, by itself or through the same-host restart its refusal licensed. A
    /// takeover whose compare-and-swap committed and whose device step then refused is not counted.
    TakeOver,
    /// A detector published a nomination.
    Nominated,
}

/// What an episode's trigger read in the round it held: the round an [`Trigger::AtTime`] trigger names, the count
/// of its pattern in the fleet log that an [`Trigger::After`] trigger read, and the holding of a [`Trigger::When`]
/// predicate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Read {
    At(u64),
    Count(Pattern, u32),
    Held,
}

impl Read {
    /// The read of a trigger that holds with no count from its caller: an `After` trigger reads its own occurrence.
    fn of(trigger: &Trigger) -> Self {
        match *trigger {
            Trigger::AtTime(at) => Self::At(at),
            Trigger::After(pattern, occurrence) => Self::Count(pattern, occurrence),
            Trigger::When(_) => Self::Held,
        }
    }

    /// Whether `trigger` gives this read in a round at or past `round`'s start: an `AtTime` trigger reads its own
    /// round at or before `round`, an `After` trigger its own pattern at a count at or past its occurrence, and a
    /// `When` trigger its holding.
    pub(super) fn of_trigger(self, trigger: &Trigger, round: u64) -> bool {
        match (*trigger, self) {
            (Trigger::AtTime(at), Self::At(read)) => at == read && at <= round,
            (Trigger::After(pattern, occurrence), Self::Count(read, count)) => {
                pattern == read && count >= occurrence
            }
            (Trigger::When(_), Self::Held) => true,
            _ => false,
        }
    }
}

/// One episode's firing as the driver logged it when the episode's trigger held: the episode's index in the
/// script, the round, and what the trigger read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Firing {
    pub(crate) episode: usize,
    pub(crate) round: u64,
    pub(crate) read: Read,
}

/// Member indices of hosts. A store arm at a host's index reaches that host's agent, recovery and standby wait
/// requests, its restarts and takeovers included, and a store outage at a host's index stops those and the serving
/// duties of each tenure the host holds (`fleet::HostOut`). A store arm, outage, latency or unknown-reply window at
/// an index at or past the host count reaches the requests of the store actor of that number: reconciler
/// `index - hosts`; from `DUTY_ACTORS` up to `restarting::OWNER_ACTORS`, the serving duties of a cell
/// (`fleet::duty_actor`), where the duties' own write arms also go; and from `restarting::OWNER_ACTORS` on, the
/// owner process of a host (`restarting::owner_actor`), whose requests are that host's restarts and takeovers. A
/// crash, a pause and a link action name hosts alone. A store outage, latency or unknown-reply window with an empty
/// scope reaches every actor, and a store arm with an empty scope reaches none.
pub(crate) type Scope = Vec<usize>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    /// A crash bypasses quiesce. Each scoped host drops its tenures, detector and pending device commands and keeps
    /// its local records and watermark log. The heal restarts the host under a new boot, and the host then restarts
    /// each shard it held when it stopped. A scoped host that is already down stays as it is.
    Crash,
    Pause,
    /// `Drop` cuts the links between each scoped host and each listed host.
    Drop(Vec<usize>),
    /// `Delay` delays the links between each scoped host and each listed host by `rounds` rounds.
    Delay(Vec<usize>, u64),
    /// `Partition` cuts the links between the scope and every host outside it; a scope of one host is an isolation.
    Partition,
    Mute,
    Store(Arm),
    /// `StoreWrite` queues the arm for each scoped actor's next write; its reads pass it by, so the arm reaches the
    /// first write of a recovery, such as a takeover's compare-and-swap, past the waits' and the agent's reads. Its
    /// heal takes each of its arms that no write took off its actor's queue, as the heal of `Store` does.
    StoreWrite(Arm),
    Outage,
    /// An unknown registrant joins the reservation table of the shard at this cell index.
    Register(usize),
    /// Every command on the volume of the shard at this cell index stalls with no error; the heal clears the stall.
    Stall(usize),
    /// The volume of the shard at this cell index loses its data, and the zone double lists it in state `error`.
    LoseVolume(usize),
    /// The zone double lists the volume of the shard at this cell index with status `impaired`; the heal lists it
    /// `ok` again.
    Impair(usize),
    /// With `on`, the zone double lists the volume of the shard at this cell index in state `error` and every command
    /// on it stalls. Otherwise the double lists it healthy, its commands complete over the bytes it held, and each
    /// process that ended `Exit::Held` runs its next incarnation.
    ErrorState {
        at: usize,
        on: bool,
    },
    /// The operator releases the held replacement receipt of the shard at this cell index.
    Release(usize),
    /// The operator serves the retirement request of the shard at this cell index through RB-retirement exit B: a
    /// spare on the named standby's host, the flip to it and the displaced volume's retirement
    /// (`Fleet::serve_retirement`).
    Retire(usize),
    /// Each request by a scoped actor is charged the specified number of rounds, and a charged reconciler's next
    /// tick waits them. An empty scope includes every actor.
    Latency(u64),
    /// The specified zone's control plane goes down.
    PlaneOutage(u16),
    /// The stalled volume of the shard at this cell index completes commands again, and each process of the shard
    /// that ended `Exit::Held` runs its next incarnation at once, as its supervisor starts it.
    Rerun(usize),
    /// The owner process of the tenure of the shard at this cell index is killed: the tenure drops with no quiesce
    /// while its host runs on, and its supervisor starts the process's next incarnation (`Fleet::kill`).
    Kill(usize),
    /// The device of the volume of the shard at this cell index keeps one command of the next recovery fencer that
    /// builds its table there: that fencer's release submits a Report first, so a sequence that succeeds ends
    /// `Exit::Held` with no refusal (DEVICE-FAILURE-HOLD in `host::recover`), and the table goes to the proven stop.
    KeepCommand(usize),
    /// Each write of a scoped actor times out until the heal, after any arm queued for the actor: it applies when
    /// `commit` holds, and its reply is unknown. Reads pass. An empty scope includes every actor.
    Unknown {
        commit: bool,
    },
    /// The next owner-process incarnation of each scoped host, a restart or a takeover, takes the arm: on its first
    /// write of the shard record for a write arm, which is a restart's bump and a takeover's compare-and-swap, on its
    /// first shard-record read for a stale read arm, and on its second shard-record read, a restart's step-1 read
    /// after its role read, for `Arm::Unavailable`.
    RestartArm(Arm),
    /// At the start of each round from the firing to the heal, each read or write command that the device of the
    /// shard at this cell index holds and has not executed is armed to complete with an I/O error; a command
    /// submitted and executed inside one owner step passes.
    DeviceError(usize),
    /// The reconciler at this index crashes: its zone loop is dropped and it restarts after
    /// [`RESTART_ROUNDS`](super::reconcile::RESTART_ROUNDS) under a new loop incarnation.
    ReconcilerCrash(usize),
    /// The planned handoff of the shard at this cell index: its serving owner withdraws for a planned exit and the
    /// transfer to its named standby commits (`Fleet::hand_off`). With `ended`, the standby's attach ends after the
    /// transfer's reads and before its write, so the committed record names an ended target.
    Handoff {
        at: usize,
        ended: bool,
    },
    /// The next report each scoped host seals reaches its zone loop with the last byte of its tag flipped, as a
    /// report corrupted or forged on its way would; the run's alarm log keeps the report as the host sealed it.
    ForgeReport,
    /// The zone double lists the volume of the shard at this cell index attached to one more instance, which no host
    /// of the fleet runs and no volume record names.
    AttachForeign(usize),
    EndInstance,
    ListDisk(usize),
    SwapDisk(usize),
    BindDisk(usize),
    /// The next read of the shard record of the cell at this index by reconciler 0's loop returns the record under
    /// another namespace when `namespace`, and its version before the last otherwise.
    ReconcilerRead {
        at: usize,
        namespace: bool,
    },
}

impl Action {
    /// Whether the action is a store window on the store's clock: an outage, a latency or an unknown-reply window.
    pub(crate) fn store_window(&self) -> bool {
        matches!(self, Self::Outage | Self::Latency(_) | Self::Unknown { .. })
    }

    /// Whether the action keeps a [`Window`] of every actor's request counts: a store window or an `Action::Store`
    /// arm. An `Action::StoreWrite` arm keeps none.
    pub(crate) fn counted(&self) -> bool {
        self.store_window() || matches!(self, Self::Store(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Crash,
    Pause,
    LinkDrop,
    Delay,
    Partition,
    Isolation,
    ReconcilerCrash,
    StoreArm,
    StoreOutage,
    /// A stall, a loss, a window of device errors or a control-plane impairment of one volume.
    Volume,
    OperatorRelease,
    OperatorListing,
    StoreLatency,
    PlaneOutage,
    /// A planned handoff of one shard to its named standby.
    Handoff,
    /// A report that reaches its zone loop altered.
    Telemetry,
    /// An attachment of a fleet volume that no actor of the fleet made, as an operator's stray attach makes.
    Attachment,
    /// `Hostile(StoreKill)` covers the kill arms of the store double, a lost write, a double win or a stale
    /// current read, and the reconciler's aimed read of a record under another namespace or at an earlier version.
    Hostile(Hostile),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hostile {
    StoreKill,
    Clock,
    NoExclusion,
    ForeignRegistrant,
    Provider,
}

impl Hostile {
    pub(crate) const ALL: [Self; 5] = [
        Self::StoreKill,
        Self::Clock,
        Self::NoExclusion,
        Self::ForeignRegistrant,
        Self::Provider,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::StoreKill => "hostile:store-kill",
            Self::Clock => "hostile:clock",
            Self::NoExclusion => "hostile:no-exclusion",
            Self::ForeignRegistrant => "hostile:foreign-registrant",
            Self::Provider => "hostile:provider",
        }
    }

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::StoreKill => 1,
            Self::Clock => 2,
            Self::NoExclusion => 3,
            Self::ForeignRegistrant => 4,
            Self::Provider => 5,
        }
    }
}

impl Kind {
    pub(super) fn of(episode: &Episode) -> Self {
        match &episode.action {
            Action::Crash | Action::Kill(_) | Action::EndInstance => Self::Crash,
            Action::Pause => Self::Pause,
            Action::Drop(_) | Action::Mute => Self::LinkDrop,
            Action::Delay(..) => Self::Delay,
            Action::Partition if episode.scope.len() == 1 => Self::Isolation,
            Action::Partition => Self::Partition,
            Action::Store(Arm::LostWrite | Arm::DoubleWin | Arm::StaleCurrentRead)
            | Action::StoreWrite(Arm::LostWrite | Arm::DoubleWin | Arm::StaleCurrentRead) => {
                Self::Hostile(Hostile::StoreKill)
            }
            Action::RestartArm(Arm::LostWrite | Arm::DoubleWin | Arm::StaleCurrentRead) => {
                Self::Hostile(Hostile::StoreKill)
            }
            Action::Store(_)
            | Action::StoreWrite(_)
            | Action::Unknown { .. }
            | Action::RestartArm(_) => Self::StoreArm,
            Action::Outage => Self::StoreOutage,
            Action::Latency(_) => Self::StoreLatency,
            Action::PlaneOutage(_) => Self::PlaneOutage,
            Action::Register(_) => Self::Hostile(Hostile::ForeignRegistrant),
            Action::AttachForeign(_) => Self::Attachment,
            // A read that serves another instance's record or a regressed version is a kill fault of the store.
            Action::ReconcilerRead { .. } => Self::Hostile(Hostile::StoreKill),
            Action::Stall(_)
            | Action::LoseVolume(_)
            | Action::Impair(_)
            | Action::ErrorState { .. }
            | Action::Rerun(_)
            | Action::SwapDisk(_)
            | Action::BindDisk(_)
            | Action::DeviceError(_)
            | Action::KeepCommand(_) => Self::Volume,
            Action::Release(_) | Action::Retire(_) => Self::OperatorRelease,
            Action::ReconcilerCrash(_) => Self::ReconcilerCrash,
            Action::Handoff { .. } => Self::Handoff,
            Action::ForgeReport => Self::Telemetry,
            Action::ListDisk(_) => Self::OperatorListing,
        }
    }

    /// Every profile admits a legal kind, and only the hostile profile of a hostile kind admits that kind.
    pub(crate) fn admitted(self, profile: super::Profile) -> bool {
        let hostile = match self {
            Self::Hostile(hostile) => Some(hostile),
            _ => None,
        };
        match (hostile, profile) {
            (None, _) => true,
            (Some(kind), super::Profile::Arm(of)) => kind == of,
            (Some(_), _) => false,
        }
    }
}

#[derive(Clone)]
pub(super) struct Episode {
    pub(super) trigger: Trigger,
    pub(super) scope: Scope,
    pub(super) action: Action,
    pub(super) heal: Option<u64>,
}

/// The profile refuses the script's episode at `episode`, or, at the script's length, the scenario's own duty-store
/// fault, which no episode carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Inadmissible {
    pub(crate) episode: usize,
    pub(crate) kind: Kind,
}

/// The reachability and delay of each ordered pair of hosts. A pair outside both maps delivers in the round it is
/// sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HostLinks {
    cut: BTreeMap<(usize, usize), u32>,
    /// The delays in force on each pair, one for each episode that delays it.
    delay: BTreeMap<(usize, usize), Vec<u64>>,
}

impl HostLinks {
    pub(crate) fn reaches(&self, from: usize, to: usize) -> bool {
        from == to || !self.cut.contains_key(&(from, to))
    }

    /// Whether a delay is in force on any pair.
    pub(crate) fn delaying(&self) -> bool {
        !self.delay.is_empty()
    }

    /// The largest delay in force on the pair.
    pub(crate) fn delay(&self, from: usize, to: usize) -> u64 {
        let held = self.delay.get(&(from, to));
        held.and_then(|held| held.iter().copied().max())
            .unwrap_or(0)
    }

    /// A link resumes carrying traffic when all cuts affecting that pair have healed.
    fn cut(&mut self, pairs: &[(usize, usize)], on: bool) {
        let back: Vec<_> = pairs.iter().map(|&(a, b)| (b, a)).collect();
        self.mute(pairs, on);
        self.mute(&back, on);
    }

    fn mute(&mut self, pairs: &[(usize, usize)], on: bool) {
        for &pair in pairs {
            let count = self.cut.entry(pair).or_default();
            *count = if on {
                *count + 1
            } else {
                count.saturating_sub(1)
            };
            if *count == 0 {
                self.cut.remove(&pair);
            }
        }
    }

    /// Puts a delay of `rounds` in force on each pair when `on`, and otherwise takes one such delay off, so the
    /// delays of other episodes on the pair stay in force.
    fn delay_by(&mut self, pairs: &[(usize, usize)], rounds: u64, on: bool) {
        for &(a, b) in pairs {
            for pair in [(a, b), (b, a)] {
                let held = self.delay.entry(pair).or_default();
                if on {
                    held.push(rounds);
                } else if let Some(at) = held.iter().position(|&of| of == rounds) {
                    held.swap_remove(at);
                }
                if held.is_empty() {
                    self.delay.remove(&pair);
                }
            }
        }
    }
}

/// The state the crashes and pauses in force hold a host in. A crash outranks a pause.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Hold {
    Free,
    Paused,
    Down,
}

impl Hold {
    /// The effects that take `member` from `before` to `after`. A host that leaves a crash for a pause returns
    /// under a new boot and pauses.
    fn moves(before: Self, after: Self, member: usize) -> Vec<Effect> {
        match (before, after) {
            (Self::Free, Self::Paused) => vec![Effect::Pause(member)],
            (Self::Free | Self::Paused, Self::Down) => vec![Effect::Crash(member)],
            (Self::Down, Self::Free) => vec![Effect::Return(member)],
            (Self::Down, Self::Paused) => vec![Effect::Return(member), Effect::Pause(member)],
            (Self::Paused, Self::Free) => vec![Effect::Resume(member)],
            _ => Vec::new(),
        }
    }
}

/// The fleet makes these host changes; [`Faults`] applies the link and store changes itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Crash(usize),
    Return(usize),
    Pause(usize),
    Resume(usize),
    /// A link cut fired; `until` is the round its heal falls due, and `isolated` the scope a partition cuts off.
    Cut {
        until: Option<u64>,
        isolated: Vec<usize>,
    },
    Register(usize),
    Stall(usize),
    Unstall(usize),
    LoseVolume(usize),
    /// The zone double lists the cell's volume impaired when `true` and `ok` when `false`.
    Impair(usize, bool),
    ErrorState(usize, bool),
    Release(usize),
    Retire(usize),
    Rerun(usize),
    Kill(usize),
    KeepCommand(usize),
    /// The zone's control plane goes down when `true` and comes back when `false`.
    Plane(u16, bool),
    ReconcilerCrash(usize),
    /// The cell's volume completes its commands with an I/O error when `true`, and as the device does when `false`.
    DeviceError(usize, Option<u64>),
    /// The planned handoff of the cell at the index; `true` ends the target's attach inside the transfer.
    Handoff(usize, bool),
    /// The next report of the host at the index reaches its zone loop with its tag altered.
    ForgeReport(usize),
    AttachForeign(usize),
    EndInstance(usize, bool),
    ListDisk(usize),
    SwapDisk(usize),
    BindDisk(usize),
    ReconcilerRead(usize, bool),
}

/// The rounds of the first recovery window after a heal: one tick of a reconciler's loop.
pub(crate) const RECOVERY_ROUNDS: u64 = super::reconcile::TICK_ROUNDS;
/// The rounds of the first recovery window after the heal of a window that faults serving duties alone: one record
/// view period of the duties.
pub(crate) const OWNER_RECOVERY_ROUNDS: u64 = super::oracles::VIEW_ROUNDS;

/// The actors a store episode faults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reach {
    Every,
    Listed(Vec<u32>),
}

/// Whether `actor` is the store actor of a cell's serving duties: at or past `DUTY_ACTORS` and below the owner
/// processes' actors (`restarting::OWNER_ACTORS`).
pub(crate) fn duty_scoped(actor: u32) -> bool {
    (super::DUTY_ACTORS..super::restarting::OWNER_ACTORS).contains(&actor)
}

impl Reach {
    /// A store outage, latency or unknown-reply window with an empty scope faults every actor; any other episode faults
    /// the actors its scope lists, so a store arm with an empty scope faults none.
    pub(super) fn of(episode: &Episode) -> Self {
        match episode.action.store_window() && episode.scope.is_empty() {
            true => Self::Every,
            false => Self::Listed(episode.scope.iter().map(|&actor| actor as u32).collect()),
        }
    }

    pub(crate) fn holds(&self, actor: u32) -> bool {
        match self {
            Self::Every => true,
            Self::Listed(actors) => actors.contains(&actor),
        }
    }

    /// The rounds of the first recovery window: [`OWNER_RECOVERY_ROUNDS`] for a scope of serving duties' actors alone,
    /// and [`RECOVERY_ROUNDS`] otherwise.
    fn recovery(&self) -> u64 {
        match self {
            Self::Listed(actors)
                if !actors.is_empty() && actors.iter().copied().all(duty_scoped) =>
            {
                OWNER_RECOVERY_ROUNDS
            }
            _ => RECOVERY_ROUNDS,
        }
    }
}

/// How a store window ended, with every actor's counts at that point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Close {
    /// The fault is in force and the run lasts.
    Open,
    /// The fault healed at `round`; `after` holds the counts the window's recovery rounds later, once that round
    /// started.
    Healed {
        round: u64,
        counts: Counts,
        after: Option<Counts>,
    },
    /// The run ended at `round` with the fault in force.
    Ended { round: u64, counts: Counts },
}

/// Each actor's requests on each key over a span of rounds.
pub(crate) type Span = (std::ops::Range<u64>, Vec<((u32, Key), Sent)>);

/// A fired `Action::Store` arm, store outage, store latency or unknown-reply episode's request counts: every actor's
/// counts at the start of the round it fired in, and those its [`Close`] holds. An `Action::StoreWrite` arm has no
/// window. `recovery` is the rounds of its first recovery window, which [`Window::recovery`] gives by the actors it
/// reaches. Rounds count from the first host round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Window {
    pub(crate) episode: usize,
    pub(crate) action: Action,
    pub(crate) reach: Reach,
    pub(crate) fired: u64,
    pub(crate) at_fire: Counts,
    pub(crate) close: Close,
}

impl Window {
    /// The rounds of the window's first recovery window: [`OWNER_RECOVERY_ROUNDS`] for a scope of serving duties'
    /// actors alone, and [`RECOVERY_ROUNDS`] otherwise.
    pub(crate) fn recovery(&self) -> u64 {
        self.reach.recovery()
    }

    pub(crate) fn healed(&self) -> Option<u64> {
        match self.close {
            Close::Healed { round, .. } => Some(round),
            _ => None,
        }
    }

    /// The rounds from the firing to the heal, or to the end of the run for a window that never healed, with each
    /// actor's requests in them; `None` for an open window.
    pub(crate) fn during(&self) -> Option<Span> {
        let (until, counts) = match &self.close {
            Close::Open => return None,
            Close::Healed { round, counts, .. } | Close::Ended { round, counts } => {
                (*round, counts)
            }
        };
        Some((self.fired..until, between(&self.at_fire, counts)))
    }

    /// The window's recovery rounds from the heal with each actor's requests in them, `None` before they passed.
    pub(crate) fn first(&self) -> Option<Span> {
        let Close::Healed {
            round,
            counts,
            after: Some(after),
        } = &self.close
        else {
            return None;
        };
        let rounds = *round..round.saturating_add(self.recovery());
        Some((rounds, between(counts, after)))
    }
}

/// Each entry counts the requests an actor sent on one key between the two snapshots.
fn between(earlier: &Counts, later: &Counts) -> Vec<((u32, Key), Sent)> {
    let sent = later.iter().map(|(at, sent)| {
        let before = earlier.get(at).copied().unwrap_or_default();
        (*at, sent.since(before))
    });
    sent.filter(|(_, sent)| *sent != Sent::default()).collect()
}

/// [`Faulted`] stores read `store`.
///
/// [`Faulted`]: crate::storage::store::sim::Faulted
pub(super) struct Faults {
    pub(super) episodes: Vec<Episode>,
    /// The round each episode fired at, and whether its heal ran.
    pub(crate) fired: Vec<Option<(u64, bool)>>,
    /// Each episode's firing with what its trigger read, in firing order.
    pub(crate) firings: Vec<Firing>,
    pub(crate) store: Rc<RefCell<ActorFaults>>,
    /// The tickets of each store episode's arms, in scope order, from its firing to its heal.
    armed: Vec<Vec<u64>>,
    /// The request counts of fired store episodes, in firing order: one window for each `Action::Store` arm, store
    /// outage, store latency and unknown-reply window ([`Action::counted`]), and zero for an `Action::StoreWrite`
    /// arm. A write arm alone makes `oracles::degraded` return `None`.
    pub(crate) windows: Vec<Window>,
    pub(crate) links: HostLinks,
    members: usize,
    /// The arm each host's next owner-process incarnation takes, by member index (`Fleet::owner_client`).
    pub(crate) restart_arms: BTreeMap<usize, Arm>,
}

impl Faults {
    pub(super) fn new(episodes: Vec<Episode>, members: usize) -> Self {
        Self {
            fired: vec![None; episodes.len()],
            firings: Vec::new(),
            armed: vec![Vec::new(); episodes.len()],
            windows: Vec::new(),
            episodes,
            store: Rc::default(),
            links: HostLinks::default(),
            members,
            restart_arms: BTreeMap::new(),
        }
    }

    /// # Errors
    ///
    /// The first episode in script order whose kind the profile refuses.
    pub(crate) fn admit(&self, profile: super::Profile) -> Result<(), Inadmissible> {
        for (episode, of) in self.episodes.iter().enumerate() {
            let kind = Kind::of(of);
            if !kind.admitted(profile) {
                return Err(Inadmissible { episode, kind });
            }
        }
        Ok(())
    }

    /// Checks the script's control-plane outages against a fleet with a zone double for each of zones `1..=zones`:
    /// each outage names one of those zones, and a zone has at most one outage, so each heal ends its own outage.
    ///
    /// # Errors
    ///
    /// The first control-plane outage in script order that names a zone with no double or a zone an earlier outage
    /// names.
    pub(crate) fn admit_planes(&self, zones: u16) -> Result<(), Inadmissible> {
        let mut named = BTreeSet::new();
        for (episode, of) in self.episodes.iter().enumerate() {
            let Action::PlaneOutage(zone) = of.action else {
                continue;
            };
            if !(1..=zones).contains(&zone) || !named.insert(zone) {
                let kind = Kind::PlaneOutage;
                return Err(Inadmissible { episode, kind });
            }
        }
        Ok(())
    }

    /// A fired episode with a heal settles once the heal ran.
    pub(crate) fn settled(&self) -> bool {
        (self.episodes.iter().zip(&self.fired)).all(|(episode, fired)| {
            fired.is_some_and(|(_, healed)| healed || episode.heal.is_none())
        })
    }

    /// Whether every episode that fired with a heal has healed.
    pub(crate) fn healed(&self) -> bool {
        (self.episodes.iter().zip(&self.fired)).all(|(episode, fired)| {
            fired.is_none_or(|(_, healed)| healed || episode.heal.is_none())
        })
    }

    pub(crate) fn last_change(&self) -> Option<u64> {
        (self.episodes.iter().zip(&self.fired))
            .filter_map(|(episode, fired)| {
                let (at, healed) = (*fired)?;
                Some(match (healed, episode.heal) {
                    (true, Some(heal)) => at + heal,
                    _ => at,
                })
            })
            .max()
    }

    fn pairs(&self, episode: &Episode) -> Vec<(usize, usize)> {
        let scope: BTreeSet<usize> = episode.scope.iter().copied().collect();
        let others: Vec<usize> = match &episode.action {
            Action::Drop(to) | Action::Delay(to, _) => to.clone(),
            _ => (0..self.members).filter(|at| !scope.contains(at)).collect(),
        };
        (scope.iter())
            .flat_map(|&a| others.iter().map(move |&b| (a, b)))
            .collect()
    }

    /// Starts `round` for the store windows ([`Faults::round`]), which records each window's heal and closes each
    /// first recovery window that fell due, then fires every episode whose trigger holds and heals every episode
    /// whose heal falls due at `round`, in script order, and returns the host effects in that order.
    pub(crate) fn step(&mut self, round: u64, holds: impl Fn(&Trigger) -> bool) -> Vec<Effect> {
        self.fire(round, |trigger| holds(trigger).then(|| Read::of(trigger)))
    }

    /// [`Faults::step`] with each trigger's read: `reads` gives what a trigger that holds read, and `None` for one
    /// that does not hold. Each firing logs its read ([`Faults::firings`]).
    pub(crate) fn fire(
        &mut self,
        round: u64,
        reads: impl Fn(&Trigger) -> Option<Read>,
    ) -> Vec<Effect> {
        self.round(round);
        let mut effects = Vec::new();
        for at in 0..self.episodes.len() {
            let episode = self.episodes[at].clone();
            let read = (self.fired[at].is_none())
                .then(|| reads(&episode.trigger))
                .flatten();
            if let Some(read) = read {
                self.firings.push(Firing {
                    episode: at,
                    round,
                    read,
                });
                self.fired[at] = Some((round, false));
                effects.extend(self.apply(at, true, round));
            }
            if let Some((from, false)) = self.fired[at]
                && episode.heal.is_some_and(|heal| from + heal <= round)
            {
                self.fired[at] = Some((from, true));
                effects.extend(self.apply(at, false, round));
            }
        }
        effects
    }

    /// Starts round `round`: records the heal of each store outage, latency and unknown-reply window whose span on the
    /// store's clock ended, and closes each first recovery window its recovery rounds after its heal, each with the
    /// counts of the requests sent before the round.
    pub(crate) fn round(&mut self, round: u64) {
        for at in 0..self.windows.len() {
            let window = &self.windows[at];
            let timed = window.action.store_window();
            let heal = self.episodes[window.episode].heal;
            let ends = heal.map(|heal| window.fired.saturating_add(heal));
            let now = match (&window.close, ends) {
                (Close::Open, Some(ends)) if timed && round >= ends => Some(round),
                (
                    Close::Healed {
                        round: at,
                        after: None,
                        ..
                    },
                    _,
                ) => (round >= at.saturating_add(window.recovery())).then_some(round),
                _ => None,
            };
            if now.is_none() {
                continue;
            }
            let held = self.store.borrow().counts().clone();
            match &mut self.windows[at].close {
                Close::Healed { after, .. } => *after = Some(held),
                close => {
                    *close = Close::Healed {
                        round,
                        counts: held,
                        after: None,
                    }
                }
            }
        }
    }

    /// Opens episode `at`'s window when `on`, and otherwise records the heal of a window that is open.
    fn count(&mut self, at: usize, on: bool, round: u64) {
        let counts = self.store.borrow().counts().clone();
        if on {
            self.windows.push(Window {
                episode: at,
                action: self.episodes[at].action.clone(),
                reach: Reach::of(&self.episodes[at]),
                fired: round,
                at_fire: counts,
                close: Close::Open,
            });
            return;
        }
        let open = |window: &&mut Window| window.episode == at && window.close == Close::Open;
        if let Some(window) = self.windows.iter_mut().find(open) {
            window.close = Close::Healed {
                round,
                counts,
                after: None,
            };
        }
    }

    /// The actions of the episodes other than `at` that fired, have not healed and name `member`.
    fn others(&self, at: usize, member: usize) -> impl Iterator<Item = &Action> {
        let fired = self.episodes.iter().zip(&self.fired).enumerate();
        fired.filter_map(move |(other, (episode, fired))| {
            let holds =
                other != at && matches!(fired, Some((_, false))) && episode.scope.contains(&member);
            holds.then_some(&episode.action)
        })
    }

    /// The state the episodes other than `at` hold `member` in.
    fn hold(&self, at: usize, member: usize) -> Hold {
        let holds = self.others(at, member).map(|action| match action {
            Action::Crash | Action::EndInstance => Hold::Down,
            Action::Pause => Hold::Paused,
            _ => Hold::Free,
        });
        holds.max().unwrap_or(Hold::Free)
    }

    /// Applies episode `at`'s action when `on` and undoes it otherwise. A crash or a pause moves a host between
    /// the states its episodes in force hold it in: down under a crash, paused under a pause and no crash. The
    /// heal of a partition reconnects a host that no crash, pause or other partition holds.
    fn apply(&mut self, at: usize, on: bool, round: u64) -> Vec<Effect> {
        let episode = &self.episodes[at].clone();
        if episode.action.counted() {
            self.count(at, on, round);
        }
        let scope = episode.scope.iter().copied();
        match &episode.action {
            Action::Crash | Action::Pause => {
                let own = match episode.action {
                    Action::Crash => Hold::Down,
                    _ => Hold::Paused,
                };
                let moves = scope.flat_map(|member| {
                    let rest = self.hold(at, member);
                    let (before, after) = match on {
                        true => (rest, rest.max(own)),
                        false => (rest.max(own), rest),
                    };
                    Hold::moves(before, after, member)
                });
                moves.collect()
            }
            Action::Drop(_) | Action::Partition => {
                let pairs = self.pairs(episode);
                self.links.cut(&pairs, on);
                let until = episode.heal.map(|heal| round + heal);
                let isolated = match episode.action {
                    Action::Partition => episode.scope.clone(),
                    _ => Vec::new(),
                };
                let free = |&member: &usize| {
                    let cut = self
                        .others(at, member)
                        .any(|action| *action == Action::Partition);
                    self.hold(at, member) == Hold::Free && !cut
                };
                match on {
                    true => vec![Effect::Cut { until, isolated }],
                    false => (isolated.into_iter().filter(free))
                        .map(Effect::Resume)
                        .collect(),
                }
            }
            Action::Mute => {
                let pairs = self.pairs(episode);
                self.links.mute(&pairs, on);
                Vec::new()
            }
            Action::Delay(_, rounds) => {
                let pairs = self.pairs(episode);
                self.links.delay_by(&pairs, *rounds, on);
                Vec::new()
            }
            Action::Store(arm) | Action::StoreWrite(arm) => {
                let mut store = self.store.borrow_mut();
                if on {
                    let write = matches!(episode.action, Action::StoreWrite(_));
                    let tickets = scope.map(|actor| match write {
                        true => store.arm_write(actor as u32, *arm),
                        false => store.arm(actor as u32, *arm),
                    });
                    self.armed[at] = tickets.collect();
                } else {
                    for (actor, ticket) in scope.zip(std::mem::take(&mut self.armed[at])) {
                        store.withdraw(actor as u32, ticket);
                    }
                }
                Vec::new()
            }
            action if action.store_window() && on => {
                let until = episode
                    .heal
                    .map_or(u64::MAX, |heal| round.saturating_add(heal));
                let actors: Vec<Option<u32>> = match episode.scope.is_empty() {
                    true => vec![None],
                    false => scope.map(|actor| Some(actor as u32)).collect(),
                };
                let mut store = self.store.borrow_mut();
                for actor in actors {
                    match episode.action {
                        Action::Latency(rounds) => store.latency(actor, round, until, rounds),
                        Action::Unknown { commit } => {
                            store.unknown(actor, round, until, Arm::Timeout { commit })
                        }
                        _ => store.outage(actor, round, until),
                    }
                }
                Vec::new()
            }
            Action::Outage | Action::Latency(_) | Action::Unknown { .. } => Vec::new(),
            Action::RestartArm(arm) => {
                for member in scope.filter(|_| on) {
                    self.restart_arms.insert(member, *arm);
                }
                Vec::new()
            }
            Action::PlaneOutage(zone) => vec![Effect::Plane(*zone, on)],
            Action::Register(at) if on => vec![Effect::Register(*at)],
            Action::Stall(at) if on => vec![Effect::Stall(*at)],
            Action::Stall(at) => vec![Effect::Unstall(*at)],
            Action::LoseVolume(at) if on => vec![Effect::LoseVolume(*at)],
            Action::Impair(at) => vec![Effect::Impair(*at, on)],
            Action::ErrorState { at, on: error } if on => vec![Effect::ErrorState(*at, *error)],
            Action::DeviceError(at) => {
                let until = episode
                    .heal
                    .map_or(u64::MAX, |heal| round.saturating_add(heal));
                vec![Effect::DeviceError(*at, on.then_some(until))]
            }
            Action::Release(at) if on => vec![Effect::Release(*at)],
            Action::Retire(at) if on => vec![Effect::Retire(*at)],
            Action::Rerun(at) if on => vec![Effect::Rerun(*at)],
            Action::Kill(at) if on => vec![Effect::Kill(*at)],
            Action::ReconcilerCrash(r) if on => vec![Effect::ReconcilerCrash(*r)],
            Action::KeepCommand(at) if on => vec![Effect::KeepCommand(*at)],
            Action::Handoff { at, ended } if on => vec![Effect::Handoff(*at, *ended)],
            Action::ForgeReport if on => scope.map(Effect::ForgeReport).collect(),
            Action::ForgeReport => Vec::new(),
            Action::AttachForeign(at) if on => vec![Effect::AttachForeign(*at)],
            Action::AttachForeign(_) => Vec::new(),
            Action::ListDisk(disk) if on => vec![Effect::ListDisk(*disk)],
            Action::ListDisk(_) => Vec::new(),
            Action::SwapDisk(at) if on => vec![Effect::SwapDisk(*at)],
            Action::BindDisk(at) if on => vec![Effect::BindDisk(*at)],
            Action::SwapDisk(_) | Action::BindDisk(_) => Vec::new(),
            Action::EndInstance => scope
                .map(|member| Effect::EndInstance(member, on))
                .collect(),
            Action::ReconcilerRead { at, namespace } if on => {
                vec![Effect::ReconcilerRead(*at, *namespace)]
            }
            Action::ReconcilerRead { .. } => Vec::new(),
            Action::Register(_)
            | Action::LoseVolume(_)
            | Action::ErrorState { .. }
            | Action::Release(_)
            | Action::Retire(_)
            | Action::Rerun(_)
            | Action::Kill(_)
            | Action::ReconcilerCrash(_)
            | Action::KeepCommand(_)
            | Action::Handoff { .. } => Vec::new(),
        }
    }
}

impl Faults {
    /// `push` appends `episode` to the script.
    pub(crate) fn push(&mut self, episode: Episode) {
        self.episodes.push(episode);
        self.fired.push(None);
        self.armed.push(Vec::new());
    }
}
