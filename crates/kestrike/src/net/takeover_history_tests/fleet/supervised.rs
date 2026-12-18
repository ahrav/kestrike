//! The supervision of the fleet's owner processes. Each host holds one supervisor core a volume
//! ([`Core`]) with its keeper ([`Unpublished`]) and the volume's status cell, and every incarnation of a host's
//! process for a cell takes its start from that core: the fleet asks the core with a tick where its queue runs
//! the incarnation ([`Fleet::start_run`]), and stamps the run the start carried, with the exit label of the run
//! ahead of it, on each status it builds for the process ([`Fleet::run_or_start`], [`Fleet::behind`]). No status
//! of the fleet carries a run that a core did not start.
//!
//! The round queue is the core's clock. A supervisor reads the round's time, and one microsecond past its last
//! reading where the queue runs two of its events in one round, as it does for a rerun in the round its
//! predecessor ended: a fleet round is [`ROUND_US`] long, so the fleet's policy backs off one microsecond, the
//! shortest backoff a policy holds, and the core starts each queued incarnation at the tick the queue gives it.
//! The core's wake is not a second timer of the fleet.
//!
//! What the fleet models of a process and what it leaves out. A process ends where the fleet starts its next
//! incarnation, where a kill or a crash of the process drops it ([`Fleet::kill`], [`Fleet::end_crashed`]), where
//! the fleet tears its tenure down and queues no next
//! incarnation of it ([`Fleet::end_process`]), where the turn of its ended tenure's rerun drops that rerun
//! ([`Fleet::end_dropped`]), or with its host; the supervisor reads the end there,
//! under the label of the exit the fleet read from the incarnation ([`Fleet::note_exit`]) and under none for a
//! kill. A hold, a park and a standby wait stand between an incarnation's exit and the next start as the fleet's
//! own states, so the time between an exit and its end's reading is the fleet's and not the policy's backoff. A
//! wait whose view period ended with another exit than `Stopped` is a process that ended: the next period of
//! the wait is its next incarnation, and the supervisor reads the end there and starts a child for it
//! ([`Fleet::note_waited`], [`Fleet::run_or_start`]). A process that ended at a rerun exit whose next
//! incarnation the fleet queued is marked the same way, and so is a parked process whose park ended at such an
//! exit ([`Fleet::mark_ended`]). Where that incarnation is queued as the process's next
//! role read ([`Fleet::queue_rerun`]), its wait runs no period ahead of it ([`Fleet::awaits_rerun`]): the start
//! behind the exit is reserved for that incarnation from its queueing, through the turn that takes it from the
//! queue and the rounds that turn waits for its cell's GETs, until it takes the start or its turn drops it for
//! good, so one start
//! follows the exit. Where it is the rerun of a tenure the fleet tore down, which runs as the owner's restart
//! alone, a wait the host runs ahead of its turn is the process's next incarnation and takes that start. A
//! host's stop ends its supervisors with its processes: its boot builds idle cores that assigned no incarnation
//! ([`Fleet::reset_supervisors`]), and gives no end. The fleet gives a core its ticks, its ends and the answers
//! to its publish tries, and no status event of a child: the core therefore reads no incarnation as having
//! served and counts every end in its streak, which moves no start while the policy's backoff and its cap are
//! one microsecond each. A hand-over runs to its close inside the call that reads the end
//! ([`Fleet::end_child`]), so the fleet's queue ticks no core while a hand-over is open; the core's own cases
//! hold what a tick does there, and the planted early start asserts it at its tick.
//!
//! A volume's status cell keeps the later of two publications the host's agent has not taken. A final status a
//! hand-over published stands in the supervisor's cell until the agent's turn takes it ([`Fleet::handed_over`])
//! or until the supervisor's next child that announces starts: that child's first publication replaces it, so
//! the agent then reads the successor's status and never the predecessor's ([`Fleet::start_child`]). A child
//! that announces nothing, a wait's, leaves it there: the agent's turn takes it, but in a turn where the fleet
//! builds a status of the volume under the newer run, which is that later publication. The planted early start
//! publishes the final status behind the successor's, in place of the status the fleet built for the successor
//! in that turn. An agent that received the successor's `Starting` status ahead of it drops it as a
//! predecessor's late one, by the incarnation order of `host::agent`; where the successor published none, the
//! agent reads the predecessor's.
//!
//! That cell is the one the volume's process on the host publishes to through its link ([`Wire`]) where an
//! incarnation runs `begin` or settles a bring-up, and the one its supervisor's hand-overs publish to: `begin`
//! its `Starting` status and the held status of a restart held behind its bump, and a short bring-up its held
//! final status, at its end or at `settle`'s try. A view period of a wait and a nominated takeover's period
//! publish to a status cell of the period, and the fleet builds the wait's status from what that cell held
//! ([`Fleet::statuses`]). The link side takes a `Starting` status inside the wait of
//! the `begin` that published it, and the agent's next turn receives it with whatever the cell holds then,
//! each volume's statuses in the order the volume published them and ahead of each status the fleet makes for
//! the volume that turn under their run or a newer one ([`Fleet::announced`], [`Fleet::statuses`]). A status
//! that the volume's next start that announces finds untaken is not
//! delivered: the successor's `Starting` status replaces it. A start that announces nothing takes nothing from
//! the cell, whoever published the status it holds, so a status an incarnation published itself reaches the
//! agent's next turn behind such a start. Where the cell refuses an announcing start's take, held by its
//! publishing side at that instant, the status stays, with the marker of a hand-over's: the link side takes it
//! at the successor's first reading of its clock, ahead of the successor's own publication, the agent receives
//! both in that order, and the log keeps no `Starting` entry for the predecessor's. The `Withdrawn` status the
//! fleet makes for an older
//! run whose publication stopped comes ahead of the newer run's statuses, as that run stopped ahead of the
//! newer one's start.
//!
//! A cell's log ([`Supervised`]) keeps what its supervisors and incarnations did, in order, and
//! [`starting_order`] judges it.
//!
//! Invariants:
//!
//! - ONE-END-A-START: a supervisor holds the handle of the child its core's last start gave ([`Child`]), and
//!   [`Fleet::end_child`] gives the core that child's end through the keeper's one constructor, in the one call
//!   of it the fleet holds, with the incarnation the handle carries. The call takes the handle, so a start has
//!   one end.
//! - KEEPER-PUBLISHES: the status of a publish try is the one the keeper hands out for the incarnation the
//!   core's output names ([`Supervisor::hand_over`]); the fleet chooses none.
//! - NUMBERED-BY-THE-CORE: the run of a process is the incarnation its supervisor's core started. No status of
//!   the fleet carries another number, but under the two plants that break the order
//!   ([`Plant::EarlyStart`], [`Plant::ReusedIncarnation`]).
//! - ONE-CORE-A-VOLUME: a host's supervisors are kept by member and cell, and an end, a status and a publish try
//!   reach the supervisor of the cell whose process they are of and no other. A cell's supervisors start again
//!   where a replacement takes the cell's volume ([`Fleet::retire_supervisors`]), so no core serves two volumes.
//!   The core and the keeper tell ends apart by incarnation alone, so nothing in their types refuses another
//!   volume's; [`Fleet::end_child`] refuses a final status that names another volume than its cell's or another
//!   run than its child's, and the fleet's case
//!   `an_end_and_a_final_status_of_one_volume_leave_the_core_and_keeper_of_another_as_they_stood` holds the
//!   routing.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::failover::records::{Host, VolumeId};
use crate::failover::report::{Ended, Phase};
use crate::host::Exit;
use crate::host::link::{Incarnation, Link, Run, Status};
use crate::host::supervise::{Core, Event, Output, PUBLISH_TRIES, Policy, Terms, Unpublished};

use super::super::ROUND_US;
use super::super::cycles::Verdict;
use super::{Fleet, Live, Plant, Report, Stopped};

/// The oracle's rule for a successor that started, or published its `Starting` status, while its predecessor's
/// hand-over was open, and for an end that opened a second hand-over inside an open one.
pub(crate) const HAND_OVER_FIRST: &str = "hand-over precedes Starting";
/// The oracle's rule for a run of a process that did not take a greater incarnation than every run ahead of it:
/// a start that does not carry a greater incarnation than every start of its supervisor ahead of it, and a
/// `Starting` status that carries another incarnation than its start gave or no greater one than every
/// `Starting` status ahead of it.
pub(crate) const INCARNATIONS_INCREASE: &str = "incarnations increase";
/// The oracle's rule for an incarnation whose role read and sequence did not follow its own `Starting` status, or
/// whose first status was in another phase or followed a store request or a reservation command of the
/// incarnation. The requests
/// are those the volume's backing store counted for the shard's record and the volume's, and the commands those
/// the reservation table logged: a read that a fault layer refused ahead of the store, a read of another key and
/// a command refused ahead of the log are not among them. The phase's own cases hold the first attempted read
/// of any key and the connect.
pub(crate) const STARTING_FIRST: &str = "Starting precedes recovery";
pub(crate) const SUPERVISED_RESTART: &str = "witness supervised-restart-served missing";
pub(crate) const FINAL_HANDED_OVER: &str = "witness final-status-handed-over missing";
/// The index of the cell whose owner process [`Scenario::SupervisedKill`](super::hosts::Scenario) kills: cell 0,
/// the first of the three cells H0 owns, so H0 runs two more volumes' supervisors beside the killed one's. This
/// module and its cases name a shard by the id a report prints, one above its cell's index: s1, s2 and s3 are
/// the shards of H0's cells 0, 1 and 2, which the layout's documentation names s0, s1 and s2.
pub(crate) const KILLED: usize = 0;

/// The tries of an incarnation's `Starting` publication and of each hand-over of a final status, the supervisor's
/// own count.
pub(super) const HAND_OVER_TRIES: std::num::NonZeroU32 =
    std::num::NonZeroU32::new(PUBLISH_TRIES).unwrap();

/// The fleet's restart policy: a backoff of one microsecond with no doubling, since the round queue times each
/// rerun, a run-behind bound and a start bound of one round each, and the supervisor's own count of publish
/// tries.
fn policy() -> Policy {
    let terms = Terms {
        backoff_us: 1,
        cap_us: 1,
        run_behind_us: ROUND_US,
        start_us: ROUND_US,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).expect("terms inside the restart grace")
}

/// One entry of a cell's supervision log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Supervised {
    /// The supervisor of `host` started a child, behind an end labelled `ended`: `incarnation` is the one its
    /// core's start gave, which the child's statuses carry, but under [`Plant::ReusedIncarnation`].
    Start {
        host: Host,
        incarnation: Incarnation,
        ended: Option<Ended>,
    },
    /// An incarnation of `host`'s process published its `Starting` status to its link's cell, and the link side
    /// took it: the run, the phase and the exit label the status carried, and the store requests for the shard's
    /// record and the volume's, reads and writes alike, and the reservation commands the volume counted between
    /// the incarnation's start and that take.
    Starting {
        host: Host,
        run: Run,
        phase: Phase,
        ended: Option<Ended>,
        requests: u64,
        commands: usize,
    },
    /// The role read and the sequence of the incarnation of `host`'s process that publishes as `run` returned,
    /// with the same two counts since the incarnation's start.
    Recovered {
        host: Host,
        run: Run,
        requests: u64,
        commands: usize,
    },
    /// The supervisor of `host` gave its core the end of a child under `label`: `incarnation` is the one the
    /// child's start carried, which the keeper's end names. `unpublished` reads true where the core answered
    /// with the first publish try of a final status the child left: the end opened a hand-over.
    End {
        host: Host,
        incarnation: Incarnation,
        label: Option<Ended>,
        unpublished: bool,
    },
    /// The hand-over of the final status of `incarnation` on `host` closed: published where `published` reads
    /// true, and abandoned otherwise.
    HandedOver {
        host: Host,
        incarnation: Incarnation,
        published: bool,
    },
}

/// The handle of the child a supervisor's core started.
struct Child {
    /// The incarnation the core's start carried, which the child's end names.
    incarnation: Incarnation,
    /// The incarnation the child's statuses carry: the core's, but under [`Plant::ReusedIncarnation`].
    stamp: Incarnation,
    /// The exit label the start carried, its predecessor's.
    behind: Option<Ended>,
    /// The label of the child's own exit once the fleet read one ([`Fleet::note_exit`]): none while the child
    /// runs, and none at its end for a child a kill ended.
    exit: Option<Ended>,
    /// Whether the process ended at the exit noted, at a view period of the child's wait or at a rerun exit
    /// whose next incarnation the fleet queued ([`Fleet::note_waited`]), or at the end of its park
    /// ([`Fleet::mark_ended`]): the host's next run of the process takes a start of its own.
    waited: bool,
    /// Whether the turn of the process's queued next incarnation took it from the queue
    /// ([`Fleet::reserve_start`]): the start behind this child's end stays that incarnation's until it takes
    /// it, where the supervisor reads this child's end, or until its turn drops it for good
    /// ([`Fleet::release_start`]).
    reserved: bool,
}

/// One volume's link on one host, as the fleet holds its two sides. An incarnation of the volume's process
/// that the fleet starts for its role read ([`Fleet::start`]) announces on `link`, whose status cell is the
/// volume's one cell there: the incarnation's `begin` and a short bring-up's settlement publish to it, and so
/// does each publish try of the supervisor's hand-overs. A view period of a wait and a nominated takeover's
/// period run no `begin` and publish to a cell of their own. The link side takes the cell at the agent's
/// turn, and ahead of that turn where an incarnation waits on the take of its `Starting` status
/// ([`Wire::take`]).
#[derive(Default)]
pub(super) struct Wire {
    pub(super) link: Link,
    /// The statuses the link side took from the cell ahead of the agent's turn, oldest first. That turn hands
    /// them to the agent ([`Fleet::announced`]).
    taken: RefCell<Vec<Status>>,
    /// Whether the status the cell holds is one a hand-over of the volume's supervisor published, and not one
    /// of an incarnation. The marker stands until a take returns that status: the agent's turn
    /// ([`Fleet::handed_over`]), the start of a child that announces ([`Fleet::start_child`]), or the link
    /// side's take ahead of the agent's turn ([`Wire::take`]). A take the cell refuses leaves the status in the
    /// cell and the marker with it.
    handed: std::cell::Cell<bool>,
}

impl Wire {
    /// The link side's take of the cell ahead of the agent's turn, as the take an incarnation's `begin` waits
    /// on: the status the cell held, which the agent's next turn receives, and none from an empty cell. A
    /// status a hand-over published leaves the cell here as any other does, so the cell holds no hand-over's
    /// status behind the take.
    pub(super) fn take(&self) -> Option<Status> {
        let status = self.link.status.take()?;
        self.handed.set(false);
        self.taken.borrow_mut().push(status);
        Some(status)
    }
}

/// One volume's supervisor on one host.
pub(super) struct Supervisor {
    core: Core,
    keeper: Unpublished,
    child: Option<Child>,
    /// The volume's link on the host, whose status cell the supervisor shares with its children and the link
    /// side: the cell takes each publication of an incarnation and each hand-over's publish tries, and keeps
    /// the later one until the host's agent takes it ([`Fleet::handed_over`], [`Fleet::announced`]) or the
    /// supervisor's next child that announces publishes over it ([`Fleet::start_child`]). The link keeps the
    /// marker of a status a hand-over published ([`Wire`]).
    wire: Rc<Wire>,
    /// The last reading of the supervisor's clock.
    read_us: u64,
    /// The incarnation the supervisor's last child published as.
    stamped: Option<Incarnation>,
    /// Under [`Plant::EarlyStart`], the incarnation whose hand-over's first publish try the supervisor has yet
    /// to make.
    deferred: Option<Incarnation>,
    /// Whether a plant changed what the supervisor did.
    planted: bool,
}

impl Supervisor {
    fn idle() -> Self {
        Self {
            core: Core::new(policy(), None),
            keeper: Unpublished::new(),
            child: None,
            wire: Rc::default(),
            read_us: 0,
            stamped: None,
            deferred: None,
            planted: false,
        }
    }

    /// The supervisor's clock at fleet round `round`: the round's time, or one microsecond past the last reading
    /// where that is later, so each reading is later than the one before it and none is zero.
    fn read(&mut self, round: u64) -> u64 {
        self.read_us = (round * ROUND_US).max(self.read_us + 1);
        self.read_us
    }

    /// Starts the supervisor again, as its host's boot starts it: an idle core that assigned no incarnation, an
    /// empty keeper, a link of its own with an empty cell and no status taken from it, and no child. Its clock
    /// keeps its last reading, so the next start carries a
    /// greater incarnation than every start ahead of it, and what a plant made of it stays.
    fn restart(&mut self) {
        *self = Self {
            read_us: self.read_us,
            stamped: self.stamped,
            planted: self.planted,
            ..Self::idle()
        };
    }

    /// The hand-over of the final status of `incarnation`: one publish try into the volume's cell for each
    /// publish output of the core, with the status the keeper hands out for the incarnation that output names
    /// (KEEPER-PUBLISHES), each answered with its published event, until the core closes the hand-over. Returns
    /// whether the cell took the status.
    fn hand_over(&mut self, mut incarnation: Incarnation) -> bool {
        loop {
            let status = self.keeper.status(incarnation);
            let accepted = status.is_some_and(|status| self.wire.link.status.publish(*status));
            if accepted {
                self.wire.handed.set(true);
            }
            let answer = Event::Published {
                incarnation,
                accepted,
            };
            match self.core.step(answer) {
                Some(Output::Publish { incarnation: next }) => incarnation = next,
                _ => return accepted,
            }
        }
    }
}

/// The supervisors of a fleet's hosts, by member and cell (ONE-CORE-A-VOLUME).
pub(super) type Supervisors = std::cell::RefCell<BTreeMap<(usize, usize), Supervisor>>;

/// What a deposed tenure's slot keeps of the child that runs the tenure, as the child stood when a takeover
/// deposed it ([`Fleet::depose`]). The tenure steps on under its host until it withdraws, and the cell's
/// supervisor may start other children meanwhile, or start again for a replacement volume: the tenure's
/// withdrawal and its samples read the slot and not the supervisor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Deposed {
    /// The handle of the child: the incarnation its supervisor's core gave it.
    pub(super) child: Incarnation,
    /// The volume the tenure serves, the cell's at the deposition.
    pub(super) volume: VolumeId,
    /// The run the child's statuses carry.
    pub(super) run: Run,
    /// The exit label those statuses carry, the one the child's start carried ([`Fleet::behind`]).
    pub(super) behind: Option<Ended>,
}

impl Fleet<'_> {
    /// The process id of `member`'s owner process for cell `at`, which the process keeps across its reruns.
    fn pid(member: usize, at: usize) -> u32 {
        (member * 100 + at) as u32
    }

    /// The run `member`'s process for cell `at` publishes as: its process id and the incarnation of its
    /// supervisor's child (NUMBERED-BY-THE-CORE). A process whose supervisor holds no child starts here: its
    /// first status finds the core with no child, at the fleet's start, behind its host's boot or behind an end
    /// that queued no next incarnation, and asks it for its start. So does a process that ended at a wait's view
    /// period with another exit than `Stopped`, or at a rerun exit whose queued incarnation has not run
    /// ([`Fleet::note_waited`]): the supervisor reads that child's end
    /// here, under the exit's label, and the core's next start carries a greater incarnation and that label, so
    /// no period runs under the incarnation of a process that ended. A child started here, for a standby's wait,
    /// an unnamed host's wait or a nominated standby's takeover, runs no `begin` and publishes no `Starting`
    /// status: the fleet runs those periods through `host::stand_by`. The Starting-order oracle holds such a
    /// start to a greater incarnation than every start of its supervisor ahead of it and to no open hand-over;
    /// its clauses on a `Starting` status and on the role read behind it read the incarnations that run their
    /// role read through `begin`.
    pub(super) fn run_or_start(&self, member: usize, at: usize) -> Run {
        let supervisors = self.supervisors.borrow();
        let child = supervisors
            .get(&(member, at))
            .and_then(|of| of.child.as_ref());
        let started = child.filter(|child| !child.waited).map(|child| child.stamp);
        drop(supervisors);
        let stamp = started.unwrap_or_else(|| {
            self.end_child(member, at, None);
            self.start_child(member, at, false)
        });
        (Self::pid(member, at), stamp)
    }

    /// The run of the next incarnation of `member`'s process for cell `at`, which the fleet's queue runs now: the
    /// supervisor reads the end of the child it holds, if any ([`Fleet::end_child`]), and asks its core for the
    /// start. The incarnation announces on the volume's link, so its first publication replaces what the
    /// volume's cell holds ([`Fleet::start_child`]).
    pub(super) fn start_run(&self, member: usize, at: usize) -> Run {
        self.end_child(member, at, None);
        (Self::pid(member, at), self.start_child(member, at, true))
    }

    /// What the next incarnation of `member`'s process for cell `at` is started with, which the fleet's queue
    /// runs now: the fleet's round, the run its supervisor's core gives ([`Fleet::start_run`]), the exit label
    /// that run's statuses carry ([`Fleet::behind`]) and the volume's link on the host, which the incarnation
    /// announces on ([`Fleet::wire`]).
    pub(super) fn start(&self, member: usize, at: usize) -> super::owners::Started {
        let run = self.start_run(member, at);
        let behind = self.behind(member, at, run.1);
        (self.round, run, behind, self.wire(member, at))
    }

    /// The link of cell `at`'s volume on `member`'s host, which its supervisor holds ([`Wire`]).
    pub(super) fn wire(&self, member: usize, at: usize) -> Rc<Wire> {
        let mut supervisors = self.supervisors.borrow_mut();
        let of = supervisors
            .entry((member, at))
            .or_insert_with(Supervisor::idle);
        Rc::clone(&of.wire)
    }

    /// Asks the core of `member`'s supervisor for cell `at` for a start with a tick at the supervisor's clock,
    /// keeps the child's handle and logs the start. Returns the incarnation the child publishes as. A status
    /// the agent has not taken, a final status a hand-over published or one its predecessor published, leaves
    /// the volume's cell at the start of a child that `announces`: the child's first publication replaces it
    /// there, as the cell keeps the later publication. A take the cell refuses, held by its publishing side at
    /// that instant, leaves the status in the cell, and a hand-over's marker with it: the link side takes it
    /// ahead of the child's own publication, and the agent receives both. A child that announces nothing, as a
    /// wait's child does ([`Fleet::run_or_start`]), publishes nothing and takes nothing from the cell, whoever
    /// published the status it holds: a final status a hand-over published stands there for the agent's take
    /// ([`Fleet::handed_over`]), and one an incarnation published itself, as a restart held behind its bump
    /// publishes its held status, stands there for the agent's turn ([`Fleet::announced`]).
    ///
    /// Under [`Plant::EarlyStart`] a supervisor whose hand-over still waits for its first publish try starts
    /// the child itself, with the number the core's rule gives: the core answers that start's tick with
    /// nothing while its hand-over is open, which the plant asserts. Under [`Plant::ReusedIncarnation`] a child
    /// behind another publishes as its predecessor did.
    ///
    /// # Panics
    ///
    /// When the core answers the tick with no start: the supervisor holds a child or an open hand-over, which
    /// [`Fleet::start_run`] ended first, or its clock passed the incarnations' range. Under
    /// [`Plant::EarlyStart`], when the core answers the tick inside its open hand-over with an output.
    fn start_child(&self, member: usize, at: usize, announces: bool) -> Incarnation {
        let host = self.topology.members[member].host;
        let reused = self.config.planted_at(Plant::ReusedIncarnation, at);
        let mut supervisors = self.supervisors.borrow_mut();
        let of = supervisors
            .entry((member, at))
            .or_insert_with(Supervisor::idle);
        let now_us = of.read(self.round);
        let (incarnation, behind) = match of.deferred {
            Some(open) => {
                let kept = of.core.step(Event::Tick { now_us });
                assert_eq!(
                    kept, None,
                    "the core answered a tick inside the hand-over of {open:?}"
                );
                let next = Incarnation::next(of.core.last(), now_us);
                (next.expect("a reading above zero"), of.core.ended())
            }
            None => match of.core.step(Event::Tick { now_us }) {
                Some(Output::Start { incarnation, ended }) => {
                    // The marker of a handed-over status clears where the take returns the status.
                    if announces && of.wire.link.status.take().is_some() {
                        of.wire.handed.set(false);
                    }
                    (incarnation, ended)
                }
                output => panic!(
                    "the core of member {member}'s supervisor for cell {at} answered {output:?} to a start's \
                     tick in {:?}",
                    of.core.state()
                ),
            },
        };
        let stamp = match of.stamped.filter(|_| reused) {
            Some(last) => {
                of.planted = true;
                last
            }
            None => incarnation,
        };
        of.stamped = Some(stamp);
        of.child = Some(Child {
            incarnation,
            stamp,
            behind,
            exit: None,
            waited: false,
            reserved: false,
        });
        drop(supervisors);
        // The log keeps what the core gave, and each status of the child the stamp: the oracle holds the two
        // against each other.
        self.cells[at]
            .supervised
            .borrow_mut()
            .push(Supervised::Start {
                host,
                incarnation,
                ended: behind,
            });
        stamp
    }

    /// The exit label the statuses of the run `incarnation` of `member`'s process for cell `at` carry: the label
    /// the start of the supervisor's child carried, its predecessor's, where that child publishes as
    /// `incarnation`, and none for another run's status.
    ///
    /// One label is not carried: `Held`. The fleet keeps a held process as a standing hold, whose `Held` statuses
    /// it builds until its queue runs the process's next incarnation, and the host agent reads a status that
    /// shows the `Held` exit of the run ahead of it as a held process until that run serves (HOST-HEALTH of
    /// `host::agent`). A successor that carried the label would keep its host read held through its bring-up,
    /// which moves which standbys are nominated: the fleet's histories would change beyond the runs and the
    /// statuses' contents. The successor of a hold therefore carries no label.
    pub(super) fn behind(
        &self,
        member: usize,
        at: usize,
        incarnation: Incarnation,
    ) -> Option<Ended> {
        let supervisors = self.supervisors.borrow();
        let child = supervisors.get(&(member, at))?.child.as_ref()?;
        let carried = |label: &Ended| child.stamp == incarnation && *label != Ended::Held;
        child.behind.filter(carried)
    }

    /// Notes that the incarnation of `member`'s process for cell `at` ended with `exit`: the end its supervisor
    /// reads carries that exit's label. A process whose supervisor holds no child notes nothing.
    pub(super) fn note_exit(&self, member: usize, at: usize, exit: &Exit) {
        let mut supervisors = self.supervisors.borrow_mut();
        let child = supervisors.get_mut(&(member, at));
        if let Some(child) = child.and_then(|of| of.child.as_mut()) {
            child.exit = Some(Ended::from(exit));
        }
    }

    /// Notes that a view period of the wait of `member`'s process for cell `at` ended with `exit`, another exit
    /// than `Stopped`, or that the process ended with the rerun exit `exit` and its next incarnation is queued
    /// ([`Fleet::queue_rerun`], and the rerun of a tenure the fleet tore down): the exit is its process's
    /// ([`Fleet::note_exit`]), and the process ended there. The supervisor reads the end, once and under that
    /// exit's label, where the host next runs the process: at the wait's next period, a takeover's period or a
    /// status of the process ([`Fleet::run_or_start`]), at the rerun the fleet queued behind a rerun exit
    /// ([`Fleet::start`]), or where that rerun's turn drops it ([`Fleet::end_dropped`]). A run of the process
    /// takes a start of its own from the core, with a greater incarnation. A period that ended `Stopped` ends no
    /// process and is not noted.
    pub(super) fn note_waited(&self, member: usize, at: usize, exit: &Exit) {
        self.note_exit(member, at, exit);
        let mut supervisors = self.supervisors.borrow_mut();
        let child = supervisors.get_mut(&(member, at));
        if let Some(child) = child.and_then(|of| of.child.as_mut()) {
            child.waited = true;
        }
    }

    /// Whether `member`'s process for cell `at` ended at an exit and the start behind that exit is reserved for
    /// its next incarnation, the process's next role read: the supervisor's child is marked ended
    /// ([`Fleet::note_waited`], [`Fleet::mark_ended`]), and the incarnation waits in the queue for its turn
    /// ([`Fleet::refused`]) or its turn took it from the queue and has yet to start it
    /// ([`Fleet::reserve_start`]), as while that turn waits for the GETs in flight to its cell. The reservation
    /// stands from the queueing until the incarnation takes the start, where the supervisor reads the child's
    /// end, or until its turn drops it for good ([`Fleet::release_start`]); an incarnation its turn queues
    /// again keeps it. Such a process runs no period of a wait meanwhile, an idle one
    /// ([`Fleet::standby_waits`], [`Fleet::unnamed_waits`]) or one that carries a witness
    /// ([`Fleet::take_over`]). The queued
    /// incarnation is its next run: it reads the child's end and takes the one start that follows it, under
    /// that exit's label, and its role read starts the wait again. A period ahead of it would take that start,
    /// and the queued incarnation a second one, behind an end that no exit produced and under no label. The
    /// rerun of a tenure the fleet tore down reserves nothing: a wait the host runs ahead of its turn is the
    /// process's next incarnation.
    pub(super) fn awaits_rerun(&self, member: usize, at: usize) -> bool {
        let supervisors = self.supervisors.borrow();
        let child = supervisors
            .get(&(member, at))
            .and_then(|of| of.child.as_ref());
        let queued = self.refused.contains_key(&(at, member));
        child.is_some_and(|child| child.waited && (child.reserved || queued))
    }

    /// Marks the child of `member`'s supervisor for cell `at` ended with the exit the fleet already noted for
    /// it: the process's park ended at an exit that names a rerun, and its next incarnation is queued
    /// ([`Fleet::leave_park`]). The exit that parked the incarnation stays the label of its end, and nothing
    /// the host runs for the cell ahead of the queued incarnation runs under the parked child
    /// ([`Fleet::awaits_rerun`]). A supervisor that holds no child marks nothing.
    pub(super) fn mark_ended(&self, member: usize, at: usize) {
        let mut supervisors = self.supervisors.borrow_mut();
        let child = supervisors.get_mut(&(member, at));
        if let Some(child) = child.and_then(|of| of.child.as_mut()) {
            child.waited = true;
        }
    }

    /// Keeps the start behind the end of `member`'s child for cell `at` for the process's queued next
    /// incarnation, whose turn took it from the queue ([`Fleet::refused_due`]): the reservation that the
    /// queue's entry stood for goes on until that incarnation starts ([`Fleet::awaits_rerun`]). A child that
    /// is not marked ended reserves nothing: its process runs on until the incarnation's start.
    pub(super) fn reserve_start(&self, member: usize, at: usize) {
        let mut supervisors = self.supervisors.borrow_mut();
        let child = supervisors.get_mut(&(member, at));
        if let Some(child) = child.and_then(|of| of.child.as_mut()) {
            child.reserved = child.waited;
        }
    }

    /// Releases the start [`Fleet::reserve_start`] kept for the queued next incarnation of `member`'s process
    /// for cell `at`: its turn dropped it and queued it no more, so no incarnation of the queue follows the
    /// child's exit, and the host's next run of the process, a period of its wait, takes the start.
    pub(super) fn release_start(&self, member: usize, at: usize) {
        let mut supervisors = self.supervisors.borrow_mut();
        let child = supervisors.get_mut(&(member, at));
        if let Some(child) = child.and_then(|of| of.child.as_mut()) {
            child.reserved = false;
        }
    }

    /// Forgets the exit noted for the child of `member`'s supervisor for cell `at`: the end of a process a kill
    /// or a crash drops carries no label.
    fn unlabel(&self, member: usize, at: usize) {
        let mut supervisors = self.supervisors.borrow_mut();
        let child = supervisors.get_mut(&(member, at));
        if let Some(child) = child.and_then(|of| of.child.as_mut()) {
            child.exit = None;
        }
    }

    /// Notes the exit of the incarnation of `member`'s process for cell `at` that returned `incarnation`
    /// ([`Fleet::note_exit`]): the exit of one that ended, and `Rerun::Records` for one whose role read failed. An
    /// incarnation that acquired a tenure or that waits runs on.
    pub(super) fn note_ended(
        &self,
        member: usize,
        at: usize,
        incarnation: &super::owners::Incarnation<'_>,
    ) {
        use super::owners::Incarnation as Returned;
        match incarnation {
            Returned::Ended(exit, _) => self.note_exit(member, at, exit),
            Returned::Unread(_) => {
                let records = Exit::Rerun(crate::host::Rerun::Records);
                self.note_exit(member, at, &records);
            }
            Returned::Tenure(..) | Returned::Waits(_) => {}
        }
    }

    /// Gives the supervisor of `member`'s process for cell `at` the end of its child at once, under the label of
    /// `exit` ([`Fleet::end_child`]): the end of a process whose tenure the fleet tore down and whose next
    /// incarnation its queue does not run, as the owner that a committed transfer stopped. The process the host
    /// next runs for the cell, a standby's wait or its takeover, then takes a start of its own from the core
    /// ([`Fleet::run_or_start`]) with a greater incarnation, and its statuses carry that label. A supervisor that
    /// holds no child reads no end.
    pub(super) fn end_process(&self, member: usize, at: usize, exit: &Exit) {
        self.note_exit(member, at, exit);
        self.end_child(member, at, None);
    }

    /// The supervisor's reading of the exit that the turn of a tenure of `member` for cell `at` named, as the
    /// fleet tears the tenure down: the process's end at once behind `Deposed`, which no next incarnation follows
    /// ([`Fleet::end_process`]), and the exit's label for the end at the process's next start behind every other
    /// exit ([`Fleet::note_exit`]). A tenure whose turn named no exit notes nothing.
    pub(super) fn note_torn(&self, member: usize, at: usize, exit: Option<&Exit>) {
        match exit {
            Some(exit @ Exit::Deposed) => self.end_process(member, at, exit),
            Some(exit) => self.note_exit(member, at, exit),
            None => {}
        }
    }

    /// Lists the tenure of cell `at` that a takeover deposes on `holder`'s host in the deposed slots, and keeps
    /// with the slot what the child that runs it publishes as ([`Deposed`]): the child's handle, the volume the
    /// tenure serves, the run its statuses carry and the exit label its start carried. The tenure's withdrawal
    /// ends that child and no other ([`Fleet::end_deposed`]), and the samples the host's agent takes of the
    /// tenure carry what the slot kept, whatever the supervisor of the cell starts or ends behind the
    /// deposition ([`Fleet::deposed_status`]). A supervisor that holds no child keeps nothing with the slot.
    pub(super) fn depose(&mut self, at: usize, holder: usize) {
        let slot = self.deposed.len();
        self.deposed.push((at, holder));
        let held = {
            let supervisors = self.supervisors.borrow();
            let child = supervisors
                .get(&(holder, at))
                .and_then(|of| of.child.as_ref());
            child.map(|child| (child.incarnation, child.stamp))
        };
        if let Some((child, stamp)) = held {
            let kept = Deposed {
                child,
                volume: self.cells[at].placement.volume,
                run: (Self::pid(holder, at), stamp),
                behind: self.behind(holder, at, stamp),
            };
            self.deposed_children.insert(slot, kept);
        }
    }

    /// The handle of the child `member`'s supervisor for cell `at` holds: the incarnation its core's start gave
    /// it, and none where the supervisor holds no child. The fleet keeps it with what owns that child's end
    /// behind a later start of the supervisor: the deposed slot of a tenure a takeover deposes
    /// ([`Fleet::depose`]), which steps on under its host until it withdraws, and the queued rerun of a tenure
    /// that ended at a rerun exit. So [`Fleet::end_deposed`] and [`Fleet::end_dropped`] end this child and no
    /// other.
    pub(super) fn held_child(&self, member: usize, at: usize) -> Option<Incarnation> {
        let supervisors = self.supervisors.borrow();
        let child = supervisors.get(&(member, at))?.child.as_ref()?;
        Some(child.incarnation)
    }

    /// The end of the process of `member`'s deposed tenure of cell `at`, which withdrew with `exit`
    /// ([`Fleet::end_process`]). The supervisor reads it where its child is still `deposed`, the one that
    /// tenure ran ([`Fleet::held_child`]). A child that started behind the deposed one is another process,
    /// whether or not a takeover deposed its tenure too: the supervisor read the deposed child's end at that
    /// start, and this exit is not that child's.
    pub(super) fn end_deposed(
        &self,
        member: usize,
        at: usize,
        deposed: Option<Incarnation>,
        exit: &Exit,
    ) {
        let supervisors = self.supervisors.borrow();
        let child = supervisors
            .get(&(member, at))
            .and_then(|of| of.child.as_ref());
        let held = child.map(|child| child.incarnation);
        drop(supervisors);
        if deposed.is_some() && held == deposed {
            self.end_process(member, at, exit);
        }
    }

    /// The end of `member`'s process for cell `at` whose queued rerun its turn dropped ([`Fleet::rerun`]), under a
    /// record or a cell that no longer admits it or with no free slot: no next incarnation follows, so the
    /// supervisor reads the end at once ([`Fleet::end_child`]), under the label `Rerun` the teardown noted, where
    /// its child is still `owned`, the one that exit ended and whose handle the queued rerun kept
    /// ([`Fleet::held_child`]). A child that started behind that one is another process, whatever exit the
    /// fleet noted for it: the supervisor read the owned child's end at that start, and a later child that
    /// itself ended at a rerun exit keeps its handle for its own queued incarnation. A rerun that owns no
    /// child's end, queued behind an end the supervisor already read, reads none here.
    pub(super) fn end_dropped(&self, member: usize, at: usize, owned: Option<Incarnation>) {
        let held = self.held_child(member, at);
        if owned.is_some() && held == owned {
            self.end_child(member, at, None);
        }
    }

    /// Gives the supervisor of `member`'s process for cell `at` the end of a child that a signal or a crash of
    /// the process ended, with the host running on: at once and under no label, whatever exit an earlier period
    /// of the process noted, with `unpublished`, the final status the process left ([`Fleet::end_child`]). A
    /// rerun the fleet queues behind it starts from a supervisor that holds no child, and one its turn drops
    /// reads no second end.
    pub(super) fn end_crashed(&self, member: usize, at: usize, unpublished: Option<Box<Status>>) {
        self.unlabel(member, at);
        self.end_child(member, at, unpublished);
    }

    /// Gives the core of `member`'s supervisor for cell `at` the end of the child it holds, through the keeper's
    /// constructor of an end, at a reading of the supervisor's clock: the incarnation the child's handle carries,
    /// the label of the exit the fleet noted for it and `unpublished`, the final status the child left with the
    /// supervisor (ONE-END-A-START). A supervisor that holds no child reads no end. Where the core answers with a
    /// publish try, the hand-over runs at once ([`Supervisor::hand_over`]) and the cell keeps its status for the
    /// host's agent ([`Fleet::handed_over`]), so the hand-over is closed, published or abandoned, before the
    /// queue runs the process's next incarnation.
    ///
    /// Under [`Plant::EarlyStart`] the first publish try waits for the agent's next turn, which leaves the
    /// hand-over open across the next start.
    ///
    /// # Panics
    ///
    /// When `unpublished` names another volume than the cell's, or another run than the one the supervisor's
    /// child publishes as (ONE-CORE-A-VOLUME): the core and the keeper would take either for the child's own.
    fn end_child(&self, member: usize, at: usize, unpublished: Option<Box<Status>>) {
        let host = self.topology.members[member].host;
        let early = self.config.planted_at(Plant::EarlyStart, at);
        let volume = self.cells[at].placement.volume;
        assert!(
            (unpublished.iter()).all(|status| status.volume == volume),
            "a final status of another volume reached the supervisor of cell {at}"
        );
        let mut supervisors = self.supervisors.borrow_mut();
        let Some(of) = supervisors.get_mut(&(member, at)) else {
            return;
        };
        let Some(child) = of.child.take() else {
            return;
        };
        let run = (Self::pid(member, at), child.stamp);
        assert!(
            (unpublished.iter()).all(|status| status.run() == run),
            "a final status of another run reached the supervisor of cell {at}"
        );
        let now_us = of.read(self.round);
        let (ended, label) = (child.incarnation, child.exit);
        let output = (of.keeper).end(&mut of.core, ended, now_us, label, unpublished);
        let opened = match output {
            Some(Output::Publish { incarnation }) => Some(incarnation),
            _ => None,
        };
        let mut log = self.cells[at].supervised.borrow_mut();
        log.push(Supervised::End {
            host,
            incarnation: ended,
            label,
            unpublished: opened.is_some(),
        });
        let Some(incarnation) = opened else {
            return;
        };
        if early {
            (of.deferred, of.planted) = (Some(incarnation), true);
            return;
        }
        let published = of.hand_over(incarnation);
        log.push(Supervised::HandedOver {
            host,
            incarnation,
            published,
        });
    }

    /// The final statuses the supervisors of `member` handed over to their volumes' cells, which the host's agent
    /// takes this turn as the link side takes a cell: one a volume at most, and none of a volume whose next
    /// child announced since the hand-over closed ([`Fleet::start_child`]). Under [`Plant::EarlyStart`] a
    /// hand-over whose first publish try waited runs here first, behind its successor's start. A status that
    /// an incarnation published stays in its cell for [`Fleet::announced`]. A take the cell refuses, held by its
    /// publishing side at that instant, leaves the status in the cell as the hand-over's: the supervisor's
    /// marker of it stands until a take returns the status, so the next turn takes it here and
    /// [`Fleet::announced`] reads it as no incarnation's.
    pub(super) fn handed_over(&self, member: usize) -> Vec<Status> {
        let host = self.topology.members[member].host;
        let mut supervisors = self.supervisors.borrow_mut();
        let own = supervisors.iter_mut().filter(|((of, _), _)| *of == member);
        let mut taken = Vec::new();
        for (&(_, at), supervisor) in own {
            if let Some(incarnation) = supervisor.deferred.take() {
                let published = supervisor.hand_over(incarnation);
                let closed = Supervised::HandedOver {
                    host,
                    incarnation,
                    published,
                };
                self.cells[at].supervised.borrow_mut().push(closed);
            }
            if supervisor.wire.handed.get()
                && let Some(status) = supervisor.wire.link.status.take()
            {
                supervisor.wire.handed.set(false);
                taken.push(status);
            }
        }
        taken
    }

    /// The statuses the incarnations of `member`'s processes published to their volumes' cells, which the
    /// host's agent receives this turn: for each volume, each status the link side took ahead of the turn
    /// ([`Wire::take`]) and then the one its cell holds, in the order the volume published them. The agent's
    /// turn calls this behind [`Fleet::handed_over`], which took each final status a supervisor handed over,
    /// so a status a cell holds here is an incarnation's.
    pub(super) fn announced(&self, member: usize) -> Vec<Status> {
        let supervisors = self.supervisors.borrow();
        let own = supervisors.iter().filter(|((of, _), _)| *of == member);
        let mut taken = Vec::new();
        for (_, supervisor) in own {
            taken.append(&mut supervisor.wire.taken.borrow_mut());
            if !supervisor.wire.handed.get() {
                taken.extend(supervisor.wire.link.status.take());
            }
        }
        taken
    }

    /// The supervisors of `member`'s host start again with a boot of the host ([`Supervisor::restart`]): each
    /// holds an idle core that assigned no incarnation, an empty keeper and no child. The host's stop ended its
    /// supervisors with its processes, so no core reads an end. Each supervisor's clock keeps its last reading, so
    /// a start behind the boot carries a greater incarnation than every start ahead of it.
    pub(super) fn reset_supervisors(&self, member: usize) {
        let mut supervisors = self.supervisors.borrow_mut();
        let own = supervisors.iter_mut().filter(|((of, _), _)| *of == member);
        for (_, supervisor) in own {
            supervisor.restart();
        }
    }

    /// The supervisors of cell `at` end with the volume a first fresh activation displaces: each member's
    /// supervisor for the cell starts again ([`Supervisor::restart`]) and reads no end, so the replacement's first
    /// start comes from a core that assigned no incarnation, carries no exit label of a process of the displaced
    /// volume, and no process of the replacement publishes under a displaced child's run (ONE-CORE-A-VOLUME).
    /// The hosts' agents run on across the replacement: the statuses the link side already took for an agent's
    /// next turn ([`Wire::take`]) stand on the new link and reach that turn ([`Fleet::announced`]). A host's boot
    /// alone drops them, with the agent that would have received them ([`Fleet::reset_supervisors`]).
    pub(super) fn retire_supervisors(&self, at: usize) {
        let mut supervisors = self.supervisors.borrow_mut();
        let own = supervisors.iter_mut().filter(|((_, of), _)| *of == at);
        for (_, supervisor) in own {
            let taken = std::mem::take(&mut *supervisor.wire.taken.borrow_mut());
            supervisor.restart();
            *supervisor.wire.taken.borrow_mut() = taken;
        }
    }

    /// Whether a plant changed what a supervisor of the fleet did.
    pub(super) fn supervision_planted(&self) -> bool {
        self.supervisors.borrow().values().any(|of| of.planted)
    }

    /// Kills the owner process of cell `at`'s tenure, as a SIGKILL ends it: once the GETs in flight settled, the
    /// tenure drops with no quiesce and no teardown, and the cell closes it as a host's crash closes a tenure.
    /// The supervisor of the process reads the end at once, under no label, with a status the fleet samples from
    /// the tenure at the kill as the final status the process left unpublished ([`Fleet::end_child`]). A process
    /// that a signal ends returns no status: the sample is the fleet's own input, which gives the kill a
    /// hand-over for the next start to follow. The kill opens a loss of the
    /// cell that a serving tenure ends, and queues the cell's restart, which the host loop runs as the process's
    /// next incarnation with the start its supervisor's core gives. A cell that holds no tenure is not killed.
    ///
    /// # Errors
    ///
    /// Whatever the wait for the GETs in flight or the loss's drawn GETs stop with.
    ///
    /// # Panics
    ///
    /// When the cell's bring-up is in progress: the fleet's script kills a serving owner alone.
    pub(super) fn kill(&mut self, live: &mut Live<'_>, at: usize) -> Result<(), Stopped> {
        self.drain(live)?;
        let member = self.cells[at].holder;
        let Some(serving) = live[at].take() else {
            return Ok(());
        };
        assert!(!self.rising_at(at), "a kill inside cell {at}'s bring-up");
        let t = self.detector_now() + self.agent_phase(member);
        let mut last = self.serving_status(&serving, (at, member), t, false);
        // The final status is an ordinary status of its run and carries the exit label that run's start
        // carried; the label pass of the agent's turn does not read it.
        last.ended = self.behind(member, at, last.incarnation);
        self.cells[at].close(&serving, true);
        drop(serving);
        self.cells[at].lost_at = Some(self.round);
        // The kill is a crash episode of the run, as a host's crash is one for the volume and settle judgments.
        self.crashes += 1;
        // A kill's end carries no label, whatever exit an earlier period of the process noted.
        self.end_crashed(member, at, Some(Box::new(last)));
        self.open_loss(live, vec![at], super::hosts::Ends::Hosts)?;
        self.restarts.push_back(at);
        Ok(())
    }
}

impl Supervised {
    /// The host whose supervisor or incarnation the entry is of.
    pub(super) fn host(&self) -> Host {
        match *self {
            Self::Start { host, .. }
            | Self::Starting { host, .. }
            | Self::Recovered { host, .. }
            | Self::End { host, .. }
            | Self::HandedOver { host, .. } => host,
        }
    }
}

/// The entries of `log` that are `host`'s, in order.
fn of_host(log: &[Supervised], host: Host) -> impl Iterator<Item = &Supervised> {
    log.iter().filter(move |entry| entry.host() == host)
}

/// The Starting-order oracle over each shard's supervision log, host by host, in log order. It fails by the
/// first of three rules a log breaks, at the entry that breaks it:
///
/// - [`HAND_OVER_FIRST`]: no start of the host's supervisor and no `Starting` status stand between an end that
///   left a final status unpublished and the close of that status's hand-over, published or abandoned, and no
///   end opens a second hand-over there (P11). A start inside an open hand-over fails whether its `Starting`
///   status follows the close or it publishes none.
/// - [`INCARNATIONS_INCREASE`]: each start of the host's supervisor carries a greater incarnation than every
///   start ahead of it, and each `Starting` status carries the incarnation of the start ahead of it, the one
///   the core gave, and a greater one than every `Starting` status of the host ahead of it (P10). A start with
///   no `Starting` status behind it, as a standby's wait takes one, is held to the first clause and to
///   [`HAND_OVER_FIRST`] alone.
/// - [`STARTING_FIRST`]: the first status of an incarnation is a `Starting` one, published with no request
///   for the shard's record or the volume's and no reservation command of the incarnation ahead of it, and the
///   role read and sequence of an incarnation follow that status of its own run (P4). A status in another
///   phase, or behind a request or a command, fails where the log holds it, whatever follows it. A `Starting`
///   status and a recovery are the active child's, the one the supervisor's last start gave while no end
///   follows that start. Every end, the one that opens a hand-over too, ends the active child and its
///   announcement, and a new start ends the announcement of the child ahead of it: a `Starting` status behind
///   its child's end fails, and so does a recovery behind the end of its child or behind a later start.
///
/// `None` for a report whose logs keep all three.
pub(crate) fn starting_order(report: &Report) -> Option<Verdict> {
    for shard in &report.shards {
        let log = &shard.supervised;
        let mut hosts: Vec<Host> = Vec::new();
        for entry in log {
            if !hosts.contains(&entry.host()) {
                hosts.push(entry.host());
            }
        }
        for host in hosts {
            if let Some((rule, what)) = host_order(of_host(log, host)) {
                let shard = shard.placement.shard.get();
                let at = format!("shard {shard} host {}: {what}", host.get());
                return Some(Verdict::Fail(rule, at));
            }
        }
    }
    None
}

/// The first rule of [`starting_order`] that one host's entries of a shard's log break, in log order, with what
/// broke it.
fn host_order<'l>(entries: impl Iterator<Item = &'l Supervised>) -> Option<(&'static str, String)> {
    // The incarnation whose hand-over is open, the greatest `Starting` incarnation so far, the `Starting`
    // status no recovery has followed yet, and the incarnation of the supervisor's last start, which only rises.
    let (mut open, mut greatest, mut announced, mut started) = (None, None, None, None);
    // The active child: the incarnation of the supervisor's last start while no end follows that start. A
    // `Starting` status and a recovery are the active child's, so an end leaves the host with neither until
    // its next start.
    let mut active = None;
    for entry in entries {
        let inside = open.map_or(0, Incarnation::get);
        match *entry {
            Supervised::End {
                incarnation,
                unpublished: true,
                ..
            } if open.is_some() => {
                let what = format!(
                    "the end of incarnation {} opened a hand-over inside the hand-over of {inside}",
                    incarnation.get()
                );
                return Some((HAND_OVER_FIRST, what));
            }
            // Every end ends the active child and the announcement no recovery followed, the end that opens a
            // hand-over too.
            Supervised::End {
                incarnation,
                unpublished,
                ..
            } => {
                (active, announced) = (None, None);
                if unpublished {
                    open = Some(incarnation);
                }
            }
            Supervised::HandedOver { incarnation, .. } if open == Some(incarnation) => open = None,
            Supervised::Start { incarnation, .. } if open.is_some() => {
                let what = format!(
                    "incarnation {} started inside the hand-over of {inside}",
                    incarnation.get()
                );
                return Some((HAND_OVER_FIRST, what));
            }
            Supervised::Starting { run, .. } if open.is_some() => {
                let what = format!(
                    "incarnation {} published Starting inside the hand-over of {inside}",
                    run.1.get()
                );
                return Some((HAND_OVER_FIRST, what));
            }
            Supervised::Starting { run, .. } if greatest >= Some(run.1) => {
                let what = format!(
                    "incarnation {} follows {}",
                    run.1.get(),
                    greatest.map_or(0, Incarnation::get)
                );
                return Some((INCARNATIONS_INCREASE, what));
            }
            Supervised::Starting { run, .. } if started != Some(run.1) => {
                let what = format!(
                    "incarnation {} published Starting behind the start of {}",
                    run.1.get(),
                    started.map_or(0, Incarnation::get)
                );
                return Some((INCARNATIONS_INCREASE, what));
            }
            Supervised::Starting { run, .. } if active != Some(run.1) => {
                let what = format!(
                    "incarnation {} published Starting behind an end with no start between them",
                    run.1.get()
                );
                return Some((STARTING_FIRST, what));
            }
            Supervised::Starting {
                run,
                phase,
                requests,
                commands,
                ..
            } => {
                // A first status in another phase, or behind a request or a command, breaks the rule where it
                // stands: a log that ends at it, or goes on with another incarnation, fails as one whose
                // recovery follows it.
                if phase != Phase::Starting || requests != 0 || commands != 0 {
                    let what = format!(
                        "incarnation {} published {phase:?} behind {requests} requests and {commands} commands",
                        run.1.get()
                    );
                    return Some((STARTING_FIRST, what));
                }
                greatest = Some(run.1);
                announced = Some(run);
            }
            Supervised::Recovered { run, .. } => {
                // The recovery is the active child's, behind that child's own `Starting` status: a new start
                // and every end dropped the announcement of the child ahead of them.
                if active != Some(run.1) || announced.take() != Some(run) {
                    let what = format!("incarnation {} recovered", run.1.get());
                    return Some((STARTING_FIRST, what));
                }
            }
            Supervised::Start { incarnation, .. } if started >= Some(incarnation) => {
                let what = format!(
                    "the start of incarnation {} follows the start of {}",
                    incarnation.get(),
                    started.map_or(0, Incarnation::get)
                );
                return Some((INCARNATIONS_INCREASE, what));
            }
            Supervised::Start { incarnation, .. } => {
                (started, active, announced) = (Some(incarnation), Some(incarnation), None);
            }
            Supervised::HandedOver { .. } => {}
        }
    }
    None
}

/// The witnesses of [`Scenario::SupervisedKill`](super::hosts::Scenario): in the log of the killed cell
/// ([`KILLED`]), on its owner's host, an end under no label that left a final status unpublished; the close of
/// that status's hand-over as published, ahead of the host's next `Starting` status ([`FINAL_HANDED_OVER`]); and
/// behind it the killed run's successor, the child of the host's first start behind the killed end: a start
/// under no label and under a greater incarnation than the killed run's. The successor is the incarnation that
/// serves: its own `Starting` status, under its start's incarnation and no label, and its own `Recovered` entry
/// are the two entries behind its start, the host's log holds no end and no start behind them, and the shard's
/// last recovery is one of that host after the loss whose sweep ran, with no tenure of the shard activated on
/// another host ([`SUPERVISED_RESTART`]). A successor that announces nothing or whose role read fails, and whose
/// retry serves under a later incarnation, earns no witness, and a standby's takeover of the shard is no
/// supervised restart.
pub(super) fn kill_witnesses(report: &Report) -> Vec<(bool, &'static str)> {
    let missing = vec![(false, FINAL_HANDED_OVER), (false, SUPERVISED_RESTART)];
    let Some(shard) = report.shards.get(KILLED) else {
        return missing;
    };
    let log: Vec<&Supervised> = of_host(&shard.supervised, shard.owner).collect();
    let killed = log
        .iter()
        .enumerate()
        .find_map(|(at, entry)| match **entry {
            Supervised::End {
                incarnation,
                label: None,
                unpublished: true,
                ..
            } => Some((at, incarnation)),
            _ => None,
        });
    let Some((killed, incarnation)) = killed else {
        return missing;
    };
    let behind = &log[killed + 1..];
    let started = behind
        .iter()
        .position(|entry| matches!(entry, Supervised::Starting { .. }));
    let handed = behind[..started.unwrap_or(behind.len())].iter().any(|entry| {
        matches!(entry, Supervised::HandedOver { incarnation: of, published: true, .. } if *of == incarnation)
    });
    // The killed run's successor is the child of the host's first start behind the killed end, whichever
    // child announces behind it: under no label and above the killed incarnation.
    let next = behind
        .iter()
        .position(|entry| matches!(entry, Supervised::Start { .. }));
    let successor = next.and_then(|at| match *behind[at] {
        Supervised::Start {
            incarnation: next,
            ended: None,
            ..
        } if next > incarnation => Some((at, next)),
        _ => None,
    });
    // The successor's own service: its `Starting` status and its `Recovered` entry are the two entries behind
    // its start, with no end and no start of the host behind them, so the incarnation whose sweep ran is the
    // successor and no retry of it.
    let recovered = successor.is_some_and(|(at, next)| {
        let mut later = behind[at + 1..].iter();
        let announced = later.next().and_then(|entry| match **entry {
            Supervised::Starting {
                run, ended: None, ..
            } if run.1 == next => Some(run),
            _ => None,
        });
        let own = matches!(later.next(), Some(Supervised::Recovered { run, .. }) if Some(*run) == announced);
        announced.is_some()
            && own
            && later
                .all(|entry| !matches!(entry, Supervised::End { .. } | Supervised::Start { .. }))
    });
    let own = |host: Host| host == shard.owner;
    let swept = (shard.recoveries.last()).is_some_and(|recovery| {
        recovery.after_crash && recovery.sweep.is_some() && own(recovery.host)
    });
    let served = recovered && swept && shard.activated.iter().all(|(_, host)| own(*host));
    vec![(handed, FINAL_HANDED_OVER), (served, SUPERVISED_RESTART)]
}

#[cfg(test)]
#[path = "supervised_tests.rs"]
mod tests;
