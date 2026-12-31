//! A predecessor's take-back that stopped behind its write, laid on whole seconds through the production agents of
//! the hosts, the production wait of the predecessor and that of a third host.
//!
//! A serves the warm volume, its duties commit a transfer to C, and a designation names A over C's tenure. C's host
//! falls silent before C serves. A's agent nominates A's process, C is fenced, and A's wait takes the shard back and
//! ends behind its acknowledged write. A's next start bumps the record and holds behind that bump, at its own
//! preempt. B then attaches, enrolls and is designated, and each later start of A holds at a connect that refuses.
//!
//! One agent of A's host lives through all of it. The designation of B is an input: a loop that had counted both
//! moves names no standby (MOVE-BOUND in `failover::zone_loop::slot`), so B's name stands for one that was started
//! again. The fence of A is the loop's act and an input as well. B's nominations, its wait and its writes are its
//! host's own.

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
    /// The seconds from the first nomination that B's agent sends to the fence of A.
    fence: u64,
}

/// One host of the timeline: its agent, the link to its process, and what other agents sent it in the last second.
struct Peer {
    host: Host,
    agent: Agent,
    link: Rc<Link>,
    beats: Vec<Vec<u8>>,
    probes: Vec<Vec<u8>>,
}

/// What one second read, behind the designation of B.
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
    /// A's starts behind its take-back: the second of the next, the supervisor's backoff behind it, and its run.
    next: Option<(u64, u64, u32)>,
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
    fn new() -> Self {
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
    /// own preempt, behind its bump, and each later one an attach error at its connect. Each holds within its second,
    /// and the next follows the supervisor's backoff, which doubles from [`BACKOFF_US`] to [`BACKOFF_CAP_US`].
    fn start(&mut self) {
        let Some((at, backoff, run)) = self.next.filter(|(at, ..)| *at == self.at) else {
            return;
        };
        let (begins, issued) = match run {
            RERUN => {
                self.world.registry.borrow_mut().mutation_status = Some(conflict());
                (Begins::under(Label::Takeover), vec!["report", "preempt"])
            }
            _ => {
                let refused = Begins {
                    refused: Some(SpdkAttachError::Connect),
                    ..Begins::under(Label::Held)
                };
                (refused, Vec::new())
            }
        };
        let (ends, statuses) = comes_up(&self.world, begins);
        let recovery = target(a_host(), 8);
        let held = (Exit::Held { recovery }, (a_host(), ends.from.1, 8), issued);
        assert_eq!((ends.exit, ends.to, ends.issued), held, "A's start at {at}");
        self.feed.run(&statuses, run, (at, at), at);
        let later = (2 * backoff).min(BACKOFF_CAP_US);
        self.next = Some((at + 1 + backoff / STATUS_US, later, run + 1));
    }

    /// The production wait of `identity`'s host from the next second on, to its end or to its role read of the second
    /// `until`. The record's owner is fenced `fence` seconds behind the first nomination that the host's own agent
    /// sends here, ahead of the role read of that second.
    fn waits(
        &mut self,
        identity: Identity,
        refused: Option<SpdkAttachError>,
        fence: u64,
        until: u64,
    ) -> Taken {
        let (store, registry) = (self.world.store.clone(), Rc::clone(&self.world.registry));
        let (link, now) = (
            Rc::clone(&self.peer(identity.host).link),
            Rc::clone(&self.now),
        );
        let (from, logged) = (road(&store), commands(&registry).len());
        let mut second = || {
            self.second();
            let first = self.nominated.iter().find(|(_, by)| *by == identity.host);
            if first.is_some_and(|(at, _)| at + fence == self.at) {
                fence_owner(&store);
                self.fenced = Some(self.at);
            }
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

/// What one run left behind the designation of B.
struct Left {
    /// Each second from the designation to the end.
    read: Vec<Second>,
    /// The second on which A was fenced, and [`END`] where no nomination of B's agent brought the fence.
    fenced: u64,
    /// The end of B's wait, and its second.
    third: (Taken, u64),
}

/// The road of the module's text under `laid`. B is designated between the bump and the next second.
fn taken_back_on_seconds(laid: &Laid) -> Left {
    let mut run = Seconds::new();
    while run.at < SERVES {
        run.second();
    }
    run.listed = None;
    run.second();
    let successor: Road = (c_host(), Some(a_host()), 6);
    let answered = designates(&run.world.store, a_host());
    assert_eq!(answered, Ok(successor), "A's designation");
    let taken = run.waits(Identity::owner(), laid.refused.clone(), 0, 2 * BACK);
    let back: Road = (a_host(), None, 7);
    let stopped = (back, Some(Exit::Rerun(Rerun::Takeover)), BACK);
    let ended = (taken.to, taken.took.exit, run.at);
    assert_eq!(ended, stopped, "the take-back");

    run.next = Some((BUMP, BACKOFF_US, RERUN));
    run.unread = laid.reads == Reads::BehindTheBump;
    run.second();
    run.unread = false;
    run.second();
    let beside: Road = (a_host(), Some(b_host()), 8);
    let answered = designates(&run.world.store, b_host());
    assert_eq!(answered, Ok(beside), "B's designation");
    run.read.clear();
    run.fenced = None;
    let third = run.waits(Identity::third(), None, laid.fence, END);
    let third = (third, run.at);
    run.second();
    run.second();
    Left {
        read: run.read,
        fenced: run.fenced.unwrap_or(END),
        third,
    }
}

/// The inputs of this module's cases. The fence of A falls past the first start of A behind the restart grace.
fn laid(reads: Reads) -> Laid {
    Laid {
        refused: None,
        reads,
        fence: 60,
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
    let left = taken_back_on_seconds(&laid(Reads::BehindTheBump));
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
    let run = || taken_back_on_seconds(&laid(Reads::AheadOfTheBump));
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
