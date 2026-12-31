//! A predecessor's take-back that stopped behind its write, laid on whole seconds through the production agents of
//! the hosts, the production wait of the predecessor and that of a third host.
//!
//! A serves the warm volume, its duties commit a transfer to C, and a designation names A over C's tenure. C's host
//! falls silent before C serves. A's agent nominates A's process, C is fenced, and A's wait takes the shard back and
//! ends behind its acknowledged write. A's next start bumps the record and holds behind that bump, at its own
//! preempt. B then attaches, enrolls and is designated, and each later start of A holds at a connect that refuses,
//! up to one that serves where a case lays it.
//!
//! One agent of A's host lives through all of it. The designation of B is an input: a loop that had counted both
//! moves names no standby (MOVE-BOUND in `failover::zone_loop::slot`), so B's name stands for one that was started
//! again. The fence of A is the loop's act and an input as well. B's nominations, its wait and its writes are its
//! host's own.

use std::ops::Range;

use super::*;
use crate::failover::detect::beat::BeatError;
use crate::failover::detect::host::WatchRefusal;
use crate::failover::zone_loop::directory::{Directory, HostProjection};
use crate::host::agent::tests::{fired, planted, slices};
use crate::host::agent_hosts_tests::watch_bounds as second_bounds;
use crate::host::link::Inbound;
use crate::host::standby_tests::waits_on;
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US};

/// A's agent reads the record with its serving tenure up to this second.
const SERVES: u64 = 5;
/// C's agent makes its last turn at this second.
const LOST: u64 = 7;
/// A's take-back ends behind its write on this second. C's last heartbeat arrives one second behind its turn and
/// fills the window that closes at 9. Three empty windows close by 12, a probe and its answer take a second each,
/// and the answers of 14 make the quorum that A's agent nominates on.
const BACK: u64 = 14;
/// A's next start bumps the record on this second: one second of backoff behind the take-back, and one to start.
const BUMP: u64 = BACK + 2;
/// B's wait makes its last role read on this second, unless it ends before: one restart grace behind the bump, the
/// first start of A past that grace four seconds on, and ten windows of the detector.
const END: u64 = BUMP + 74;
/// The run that A's first start behind its take-back is announced with. Its wait ran as the one before.
const RERUN: u32 = 8;

/// Where A's agent first reads the record that names A owner again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    /// Between the take-back's write and the bump of A's next start, one attempt above the nomination it sent.
    AheadOfTheBump,
    /// Behind that bump, two attempts above it.
    BehindTheBump,
}

/// The inputs of one run.
struct Laid {
    /// The attach error of the take-back's connect. Without one the take-back stops at A's own holder.
    refused: Option<SpdkAttachError>,
    reads: Reads,
    /// The seconds from the first nomination that B's agent sends to the fence of A, and none for no fence.
    fence: Option<u64>,
    /// The seconds in which A's connect is answered. A start of A that falls on one serves to the last of them.
    answers: Range<u64>,
    /// B's wait makes its last role read on this second, unless it ends before.
    until: u64,
}

/// A start of A that is due.
struct Due {
    at: u64,
    /// The supervisor's backoff behind it.
    backoff: u64,
    run: u32,
    /// The exit label of the run before.
    ended: Label,
}

/// One host of the timeline: its agent, the link to its process, and what other agents sent it in the last second.
struct Peer {
    host: Host,
    agent: Agent,
    link: Rc<Link>,
    beats: Vec<Vec<u8>>,
    probes: Vec<Vec<u8>>,
}

/// What one second read, behind the take-back.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Second {
    at: u64,
    /// The health bit of A's host.
    healthy: bool,
    /// Whether B's agent sent its process a nomination.
    nominates: bool,
    /// The status of B's wait that B's agent took: its phase, and the check its last takeover attempt was refused at.
    waits: Option<(Phase, Option<RecoveryCheck>)>,
    /// The shard record as the agents read it.
    record: Road,
}

/// The timeline's state: the world of A's incarnations, the hosts, and what is laid on the seconds ahead.
struct Seconds {
    laid: Laid,
    at: u64,
    now: Rc<Cell<u64>>,
    world: World,
    peers: Vec<Peer>,
    directory: Directory<HostProjection>,
    /// The record the agents read in the place of the stored one, while A serves.
    listed: Option<ShardRecord>,
    /// Whether A's agent makes its turns with no record.
    unread: bool,
    /// The statuses of A's incarnations. Those of its wait come through its link.
    feed: Feed,
    next: Option<Due>,
    /// The start of A behind its take-back that served: its second and its end.
    served: Option<(u64, Ends)>,
    /// The reports that A's agent sealed, each with its second.
    reports: Vec<(u64, Vec<u8>)>,
    /// Each nomination an agent sent its process, with its second.
    nominated: Vec<(u64, Host)>,
    /// The second on which the last fence was laid.
    fenced: Option<u64>,
    read: Vec<Second>,
}

impl Seconds {
    /// The hosts at second zero over the world behind A's transfer. The feed holds A's serving tenure ahead of that
    /// transfer: the statuses of an owner's restart over the warm volume, which serves at the attempt that the
    /// transfer moves on from.
    fn new(laid: Laid) -> Self {
        let named = handed().1;
        let (ends, serving) = comes_up(&World::warm(false), Begins::under(Label::Rerun));
        let before = named.before;
        let served = Ends::serves(road_of(&before), RecoveryKind::Restart, Label::Rerun);
        assert_eq!(ends, served, "A's tenure ahead of the transfer");
        let mut feed = Feed(Vec::new());
        feed.run(&serving, 1, (1, 2), SERVES);
        let hosts = [a_host(), c_host(), b_host(), host(21), host(22)];
        let placement: Vec<(Host, Partition)> =
            hosts.into_iter().zip((1..).map(Partition)).collect();
        let peer = |host: Host| Peer {
            host,
            agent: Agent::new(
                (&HostGate::qualified(), &Source::INITIAL),
                (host, boot_of(host), 1_000),
                second_bounds(),
                keys(host),
                reporting(host, 10 * STATUS_US),
            )
            .expect("an agent"),
            link: Rc::default(),
            beats: Vec::new(),
            probes: Vec::new(),
        };
        Self {
            laid,
            at: 0,
            now: Rc::default(),
            world: World {
                standby: false,
                ..named.world
            },
            peers: hosts.map(peer).into(),
            directory: directory(1, &placement),
            listed: Some(ShardRecord {
                attempts: before.attempts + 1,
                ..before
            }),
            unread: false,
            feed,
            next: None,
            served: None,
            reports: Vec::new(),
            nominated: Vec::new(),
            fenced: None,
            read: Vec::new(),
        }
    }

    fn peer(&self, host: Host) -> &Peer {
        let peer = self.peers.iter().find(|peer| peer.host == host);
        peer.expect("a host of the timeline")
    }

    /// One second: the start of A that falls on it, and then one turn of each live host's agent. A turn takes what
    /// the other agents sent in the second before, the statuses its host's process published since, and the record
    /// as it stands.
    fn second(&mut self) {
        self.at += 1;
        let (at, now) = (self.at, self.at * STATUS_US);
        self.now.set(now);
        self.start();
        let record = self.listed.unwrap_or_else(|| shard_now(&self.world.store));
        let mut sent: Vec<(Host, bool, Vec<u8>)> = Vec::new();
        let mut read = Second {
            at,
            healthy: true,
            nominates: false,
            waits: None,
            record: road_of(&record),
        };
        for peer in &mut self.peers {
            let (beats, probes) = (
                std::mem::take(&mut peer.beats),
                std::mem::take(&mut peer.probes),
            );
            if peer.host == c_host() && at > LOST {
                continue;
            }
            let own = peer.host == a_host();
            let fed = self.feed.0.iter().filter(|(on, _)| own && *on == at);
            let mut statuses: Vec<Status> = fed.map(|(_, status)| *status).collect();
            statuses.extend(std::iter::from_fn(|| peer.link.status.take()));
            let synced = Synced {
                records: &[record],
                directory: &self.directory,
            };
            let out = peer.agent.turn(
                now,
                Turn {
                    statuses: &statuses,
                    heartbeats: &slices(&beats),
                    probes: &slices(&probes),
                    sync: (!own || !self.unread).then_some(synced),
                    clock: clock(now),
                    wall_us: now,
                    ..Turn::NONE
                },
            );
            // A heartbeat goes to each placed host, and one that no record names is refused by its reader. A vote on
            // a round that a sync or a returned suspect ended is refused as it arrives.
            let ordinary = |refusal: &&WatchRefusal| {
                let untracked = WatchRefusal::Beat(BeatError::Sender);
                **refusal == untracked || **refusal == WatchRefusal::Stale
            };
            let refused = out.refused.iter().find(|refusal| !ordinary(refusal));
            assert_eq!(refused, None, "at {at}");
            let beats = out.heartbeats.into_iter();
            sent.extend(beats.map(|(to, bytes)| (to, true, bytes)));
            let probes = out.probes.into_iter();
            sent.extend(probes.map(|(to, bytes)| (to, false, bytes.to_vec())));
            for (_, message) in out.messages {
                if matches!(message, Inbound::Nominate(_)) {
                    self.nominated.push((at, peer.host));
                    read.nominates |= peer.host == b_host();
                }
                assert!(peer.link.inbox.deliver(message), "at {at}");
            }
            if own {
                read.healthy = peer.agent.healthy(now);
                self.reports.extend(out.report.map(|bytes| (at, bytes)));
            }
            if peer.host == b_host() {
                let entry = |status: &Status| status.entry.and_then(|entry| entry.recovery.check);
                read.waits = statuses.last().map(|status| (status.phase, entry(status)));
            }
        }
        for (to, beat, bytes) in sent {
            let peer = self.peers.iter_mut().find(|peer| peer.host == to);
            let peer = peer.expect("a host of the timeline");
            match beat {
                true => peer.beats.push(bytes),
                false => peer.probes.push(bytes),
            }
        }
        self.read.push(read);
    }

    /// The start of A that falls on this second. The first behind the take-back meets Reservation Conflict at its
    /// own preempt, behind its bump. A start on a second of `answers` serves, says that it serves one second on, and
    /// ends in a fault behind the last of them. Each other start meets an attach error at its connect, writes no bump
    /// and holds within its second. The next follows the supervisor's backoff, which doubles from [`BACKOFF_US`] to
    /// [`BACKOFF_CAP_US`] and begins again behind a tenure that served.
    fn start(&mut self) {
        let Some(due) = self.next.take_if(|due| due.at == self.at) else {
            return;
        };
        let (at, run, from) = (due.at, due.run + 1, road(&self.world.store));
        if self.laid.answers.contains(&at) {
            let (ends, statuses) = comes_up(&self.world, Begins::under(due.ended));
            let end = self.laid.answers.end;
            self.feed.run(&statuses, due.run, (at, at + 1), end - 1);
            self.served = Some((at, ends));
            self.next = Some(Due {
                at: end + BACKOFF_US / STATUS_US,
                backoff: BACKOFF_US,
                run,
                ended: Label::Fault,
            });
            return;
        }
        let bumps = due.run == RERUN;
        let (refused, issued) = match bumps {
            true => {
                self.world.registry.borrow_mut().mutation_status = Some(conflict());
                (None, vec!["report", "preempt"])
            }
            false => (Some(SpdkAttachError::Connect), Vec::new()),
        };
        let begins = Begins {
            refused,
            ..Begins::under(due.ended)
        };
        let (ends, statuses) = comes_up(&self.world, begins);
        let attempts = from.2 + u32::from(bumps);
        let recovery = target(a_host(), attempts);
        let to: Road = (a_host(), from.1, attempts);
        let held = (Exit::Held { recovery }, to, issued);
        assert_eq!((ends.exit, ends.to, ends.issued), held, "A's start at {at}");
        self.feed.run(&statuses, due.run, (at, at), at);
        self.next = Some(Due {
            at: at + 1 + due.backoff / STATUS_US,
            backoff: (2 * due.backoff).min(BACKOFF_CAP_US),
            run,
            ended: Label::Held,
        });
    }

    /// One second of the wait of `own`'s host, ahead of the role read of that second. The record's owner is fenced
    /// `fence` seconds behind the first nomination that the host's own agent sends here.
    fn waited(&mut self, own: Host, fence: Option<u64>) {
        self.second();
        let first = self.nominated.iter().find(|(_, by)| *by == own);
        let due = first.zip(fence).map(|((at, _), fence)| at + fence);
        if due == Some(self.at) {
            fence_owner(&self.world.store);
            self.fenced = Some(self.at);
        }
    }

    /// The production wait of `identity`'s host from the next second on, to its end or to its role read of the second
    /// `until`, with the fence of [`Seconds::waited`].
    fn waits(
        &mut self,
        identity: Identity,
        refused: Option<SpdkAttachError>,
        fence: Option<u64>,
        until: u64,
    ) -> Taken {
        let (store, registry) = (self.world.store.clone(), Rc::clone(&self.world.registry));
        let (link, now) = (
            Rc::clone(&self.peer(identity.host).link),
            Rc::clone(&self.now),
        );
        let (from, logged) = (road(&store), commands(&registry).len());
        let mut second = || {
            self.waited(identity.host, fence);
            self.at >= until
        };
        let took = waits_on(
            (&store, &registry),
            identity,
            refused,
            (&link, &now),
            &mut second,
        );
        Taken {
            from,
            to: road(&store),
            issued: commands(&registry).split_off(logged),
            took,
        }
    }
}

/// The road of the module's text under `laid`, to the designation of B between the bump and the next second. The
/// seconds it read are those behind the take-back.
fn designated(laid: Laid) -> Seconds {
    let mut run = Seconds::new(laid);
    while run.at < SERVES {
        run.second();
    }
    run.listed = None;
    run.second();
    let successor: Road = (c_host(), Some(a_host()), 6);
    let answered = designates(&run.world.store, a_host());
    assert_eq!(answered, Ok(successor), "A's designation");
    let refused = run.laid.refused.clone();
    let taken = run.waits(Identity::owner(), refused, Some(0), 2 * BACK);
    let back: Road = (a_host(), None, 7);
    let stopped = (back, Some(Exit::Rerun(Rerun::Takeover)), BACK);
    let ended = (taken.to, taken.took.exit, run.at);
    assert_eq!(ended, stopped, "the take-back");
    run.read.clear();
    run.fenced = None;

    run.next = Some(Due {
        at: BUMP,
        backoff: BACKOFF_US,
        run: RERUN,
        ended: Label::Takeover,
    });
    run.unread = run.laid.reads == Reads::BehindTheBump;
    run.second();
    run.unread = false;
    run.second();
    let beside: Road = (a_host(), Some(b_host()), 8);
    let answered = designates(&run.world.store, b_host());
    assert_eq!(answered, Ok(beside), "B's designation");
    run
}

/// What one run left behind the designation of B.
struct Left {
    /// The seconds from the take-back to the designation.
    before: Vec<Second>,
    /// Each second from the designation to the end.
    read: Vec<Second>,
    /// The second on which A was fenced, and [`END`] where no nomination of B's agent brought the fence.
    fenced: u64,
    /// The end of B's wait, and its second.
    third: (Taken, u64),
    /// The start of A that served: its second and its end.
    served: Option<(u64, Ends)>,
    /// The reports that A's agent sealed behind the take-back, each with its second.
    reports: Vec<(u64, Vec<u8>)>,
}

/// The road of the module's text under `laid`, with the production wait of B behind its designation.
fn taken_back_on_seconds(laid: Laid) -> Left {
    let mut run = designated(laid);
    let before = std::mem::take(&mut run.read);
    let (fence, until) = (run.laid.fence, run.laid.until);
    let third = run.waits(Identity::third(), None, fence, until);
    let third = (third, run.at);
    run.second();
    run.second();
    run.reports.retain(|(at, _)| *at > BACK);
    Left {
        before,
        read: run.read,
        fenced: run.fenced.unwrap_or(END),
        third,
        served: run.served,
        reports: run.reports,
    }
}

/// The inputs of the two cases in which each start of A holds. The fence of A falls past the first start of A behind
/// the restart grace.
fn laid(reads: Reads) -> Laid {
    Laid {
        refused: None,
        reads,
        fence: Some(60),
        answers: 0..0,
        until: END,
    }
}

/// Each value of `of` that differs from the one a second before, with its second.
fn changes<T: PartialEq>(read: &[Second], of: impl Fn(&Second) -> T) -> Vec<(u64, T)> {
    let mut changes: Vec<(u64, T)> = Vec::new();
    for second in read {
        let value = of(second);
        if changes.last().is_none_or(|(_, last)| *last != value) {
            changes.push((second.at, value));
        }
    }
    changes
}

/// The first second on which B's agent sent a nomination.
fn nominated(read: &[Second]) -> Option<u64> {
    let sent = read.iter().find(|second| second.nominates);
    sent.map(|second| second.at)
}

/// A's agent first reads its take-back behind the bump of A's next start, two attempts above the nomination it sent.
/// Such a takeover takes no mark, and the agent judges A as any owner ("The takeover mark" of the runbook
/// `RB-blocker.md`). So a hold of A turns its host's bit beside the named standby, B's agent nominates, and once A is
/// fenced B takes the shard over: a second takeover within two minutes of the first.
///
/// The decision of 2026-12-27 in `docs/DECISIONS.md` that opens "One fault of a shard makes one automatic move" reads
/// otherwise for this road; the case asserts what the code does today, and B's name is an input that stands for a
/// loop which was started again.
///
/// What the helper lays on the seconds is an input and no reading: C's last turn, each start of A, the designation of
/// B, and the fence of A. The mark of that fence starts B's takeover by itself, with no nomination
/// (`Takeover::at_mark`). So the helper counts the fence from the first nomination of B's agent and lays none where
/// none comes.
///
/// The seconds that the case asserts, by the rules that state them:
///
/// - 18, the bit falls. A's first start, whose own preempt meets Reservation Conflict, publishes a final status in
///   phase `Held`. That status leaves the start's `Starting` row, which carries no hold, so the bit stands while the
///   record names B from 17 on. The second start carries the exit label `held` (HOST-HEALTH in `host::agent`).
/// - 24, B's agent first nominates. The unhealthy heartbeat of 18 arrives at 19, the windows that close at 20, 21 and
///   22 read it declared (DECLARED-FRESH in `failover::detect::host`), and a probe and its answer take a second each.
/// - 26, B's agent takes the refusal of the takeover that the nomination of 24 started. A stands unfenced
///   (TAKEOVER-FENCE in `failover::takeover`), and the wait publishes a refusal at its next role read, on 25.
/// - The fence's own second: B's takeover completes in that second's role read. It registers B's pair and preempts
///   A's.
/// - One second on: the record names B alone, one attempt up, and A's host owns nothing that could turn its bit.
#[test]
fn a_host_that_first_reads_its_take_back_behind_the_next_bump_loses_the_shard_to_its_named_standby()
{
    let left = taken_back_on_seconds(laid(Reads::BehindTheBump));
    let fenced = left.fenced;
    let healthy = changes(&left.read, |second| second.healthy);
    let turned = [(17, true), (18, false), (fenced + 1, true)];
    assert_eq!(healthy, turned, "the health bit of A's host");
    let first = nominated(&left.read);
    assert_eq!(first, Some(24), "the first nomination of B's agent");
    let waits = changes(&left.read, |second| second.waits);
    let standing = |check| Some((Phase::Standby, check));
    let published = [
        (17, None),
        (18, standing(None)),
        (26, standing(Some(RecoveryCheck::Unfenced))),
        (fenced + 2, None),
    ];
    assert_eq!(waits, published, "the statuses of B's wait");
    let beside: Road = (a_host(), Some(b_host()), 8);
    let commands = ["report", "register", "lineage", "report"];
    let completed = Taken::completed((beside, b_host()), &commands);
    assert_eq!(left.third, (completed, fenced), "the end of B's wait");
    let record = changes(&left.read, |second| second.record);
    let moved = [(17, beside), (fenced + 1, (b_host(), None, 9))];
    assert_eq!(record, moved, "the shard record");
}

/// A's agent reads its take-back between the write and the bump, one attempt above the nomination it sent, and marks
/// the shard. Its host then reads healthy over each start that holds, past one restart grace and ten windows of the
/// detector, B's agent nominates nobody, and B's wait issues no write and no reservation command.
///
/// The control plants the mark out of the agent's reading. The bit falls and B's agent nominates, each on the second
/// that the case of the late read derives.
#[test]
fn a_host_that_reads_its_take_back_ahead_of_the_next_bump_keeps_the_shard_and_the_control_with_no_mark_does_not()
 {
    let run = || taken_back_on_seconds(laid(Reads::AheadOfTheBump));
    let left = run();
    let healthy = changes(&left.read, |second| second.healthy);
    assert_eq!(healthy, [(17, true)], "the health bit of A's host");
    let first = nominated(&left.read);
    assert_eq!(first, None, "the nominations of B's agent");
    let beside: Road = (a_host(), Some(b_host()), 8);
    let waited = Taken {
        from: beside,
        to: beside,
        issued: Vec::new(),
        took: Took {
            exit: Some(Exit::Stopped),
            tenure: None,
            class: None,
            device: "unconnected",
            writes: Vec::new(),
            recovery: (None, None, None, None),
        },
    };
    assert_eq!(left.third.0, waited, "the end of B's wait");

    let (left, fired) = planted("unmarked", || (run(), fired()));
    assert!(fired, "control: the plant changed a reading of the mark");
    let healthy = changes(&left.read, |second| second.healthy);
    let turned = [(17, true), (18, false), (left.fenced + 1, true)];
    assert_eq!(healthy, turned, "control: the health bit of A's host");
    let first = nominated(&left.read);
    assert_eq!(first, Some(24), "control: the first nomination");
}

/// A's agent reads its take-back ahead of A's next start and marks the shard. A's starts then refuse their connect
/// from 18 to 80, nine starts over 62 seconds and so past one restart grace, and the next start serves. A's host
/// reads healthy from the sync that names it owner again to that tenure's first serving status and through the
/// tenure, and B's agent nominates nobody in that time. The mark ends with the tenure ("The takeover mark" of the
/// runbook `RB-blocker.md`), so a hold behind it turns the bit and B's agent nominates.
///
/// The inputs are those of the case of the late read, less the fence: no second fences A, so B takes nothing over.
/// A's connect is answered from 81 to 95, and a fault ends the tenure behind 95.
///
/// The seconds that the case asserts, by the rules that state them:
///
/// - 41, the alarm row `producer-missing` fires. Each report from 21 on counts the owned role that no process serves,
///   beside the entry of the hold (HELD-RESTART-LATCH in `host::agent`), and the row fires at the third in a row.
/// - 89, the start that serves: the supervisor's backoff of 8 seconds stands behind the hold of 80.
/// - 91, the first report with the owner's entry. The start says that it serves on 90 and holds an entry from 91 on.
/// - 99, the bit falls. The start of 97 holds under the exit label of the fault, which its `Starting` row keeps, and
///   the start of 99 carries the exit label `held` (HOST-HEALTH in `host::agent`).
/// - 105, B's agent nominates, six seconds behind the bit as in the case of the late read.
///
/// The control plants the mark out of the agent's reading, over the same timeline. The bit falls with the first start
/// that carries the exit label `held` and rises with the first serving status, and B's agent nominates between them.
#[test]
fn a_host_that_reads_its_take_back_ahead_of_the_next_bump_stays_healthy_over_its_refused_starts_until_one_serves()
 {
    let run = || {
        let left = taken_back_on_seconds(Laid {
            fence: None,
            answers: 81..96,
            until: 106,
            ..laid(Reads::AheadOfTheBump)
        });
        let read = [&left.before[..], &left.read].concat();
        (left, read)
    };
    let (left, read) = run();
    let healthy = changes(&read, |second| second.healthy);
    let turned = [(15, true), (99, false)];
    assert_eq!(healthy, turned, "the health bit of A's host");
    let first = nominated(&read);
    assert_eq!(first, Some(105), "the first nomination of B's agent");
    let beside: Road = (a_host(), Some(b_host()), 8);
    let serves = Ends::serves(beside, RecoveryKind::Restart, Label::Held);
    assert_eq!(left.served, Some((89, serves)), "the start that serves");
    let sealed = Sealed {
        at: (2..=10).map(|period| 1 + 10 * period).collect(),
        fired: (1, Some(41)),
        ..Sealed::quiet("hhhhhhhoh", "111111101", Some(91))
    };
    assert_eq!(reported(left.reports), sealed, "the reports of A's agent");
    let record = changes(&read, |second| second.record);
    let back = |standby, attempts| (a_host(), standby, attempts);
    let raised = [
        (15, back(None, 7)),
        (16, back(None, 8)),
        (17, beside),
        (89, back(Some(b_host()), 9)),
    ];
    assert_eq!(record, raised, "the shard record");

    let ((_, read), fired) = planted("unmarked", || (run(), fired()));
    assert!(fired, "control: the plant changed a reading of the mark");
    let healthy = changes(&read, |second| second.healthy);
    let turned = [(15, true), (18, false), (90, true), (99, false)];
    assert_eq!(healthy, turned, "control: the health bit of A's host");
    let first = nominated(&read);
    assert_eq!(first, Some(24), "control: the first nomination");
}
