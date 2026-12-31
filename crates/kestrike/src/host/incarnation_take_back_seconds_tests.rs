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
use crate::host::agent::tests::{planted, slices};
use crate::host::agent_hosts_tests::watch_bounds as second_bounds;
use crate::host::link::Inbound;
use crate::host::standby_tests::waits_on;
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US};

/// A's agent reads the record with its serving tenure up to this second.
const SERVES: u64 = 5;
/// C's agent makes its last turn at this second.
const LOST: u64 = 7;
/// The seconds the timeline runs behind the bump of A's next start: one restart grace, the first start of A past it,
/// and ten windows of the detector.
const BEHIND: u64 = 75;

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
    directory: crate::failover::zone_loop::directory::Directory<
        crate::failover::zone_loop::directory::HostProjection,
    >,
    /// The record the agents read in the place of the stored one, while A serves.
    listed: Option<ShardRecord>,
    /// Whether A's agent makes its turns with no record.
    unread: bool,
    /// The statuses of A's incarnations. Those of its wait come through its link.
    feed: Feed,
    /// A's starts behind its take-back: the second of the next, the supervisor's backoff behind it, and its run.
    next: Option<(u64, u64, u32)>,
    /// How each start of A behind its take-back ended.
    starts: Vec<(u64, Ends)>,
    /// Each nomination an agent sent its process, with its second.
    nominated: Vec<(u64, Host)>,
    read: Vec<Second>,
}

impl Seconds {
    /// The hosts at second zero over the world behind A's transfer, with A's serving tenure ahead of that transfer
    /// in the feed: the owner's restart over the warm volume opens the tenure that the transfer then ends.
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
            starts: Vec::new(),
            nominated: Vec::new(),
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
    /// own preempt, behind its bump, and each later one an attach error at its connect. Each ends in its second, and
    /// the next follows the supervisor's backoff, which doubles from [`BACKOFF_US`] to [`BACKOFF_CAP_US`].
    fn start(&mut self) {
        let Some((at, backoff, pid)) = self.next.filter(|(at, ..)| *at == self.at) else {
            return;
        };
        let begins = match self.starts.is_empty() {
            true => {
                self.world.registry.borrow_mut().mutation_status = Some(conflict());
                Begins::under(Label::Takeover)
            }
            false => Begins {
                refused: Some(SpdkAttachError::Connect),
                ..Begins::under(Label::Held)
            },
        };
        let (ends, statuses) = comes_up(&self.world, begins);
        self.feed.run(&statuses, pid, (at, at), at);
        self.starts.push((at, ends));
        let later = (2 * backoff).min(BACKOFF_CAP_US);
        self.next = Some((at + 1 + backoff / STATUS_US, later, pid + 1));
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

/// What one run left.
struct Left {
    /// A's take-back, and the second it ended on.
    back: (Taken, u64),
    /// Each start of A behind it, with its second.
    starts: Vec<(u64, Ends)>,
    /// The seconds from the designation of B to the end.
    read: Vec<Second>,
    /// The end of B's wait, and the second it ended on.
    third: (Taken, u64),
    /// The shard record at the end.
    record: Road,
}

/// The road of the module's text under `laid`.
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
    let taken = run.waits(Identity::owner(), laid.refused.clone(), 0, 40);
    let (back, ended): (Road, u64) = ((a_host(), None, 7), run.at);
    assert_eq!(taken.to, back, "the take-back's write");

    run.next = Some((ended + 2, BACKOFF_US, 8));
    run.unread = laid.reads == Reads::BehindTheBump;
    run.second();
    run.unread = false;
    run.second();
    let bumped: Road = (a_host(), None, 8);
    assert_eq!(road(&run.world.store), bumped, "the bump of A's next start");
    let beside: Road = (a_host(), Some(b_host()), 8);
    let answered = designates(&run.world.store, b_host());
    assert_eq!(answered, Ok(beside), "B's designation");
    run.read.clear();
    let until = ended + 2 + BEHIND;
    let third = run.waits(Identity::third(), None, laid.fence, until);
    let third = (third, run.at);
    run.second();
    run.second();
    Left {
        back: (taken, ended),
        starts: run.starts,
        read: run.read,
        third,
        record: road(&run.world.store),
    }
}

#[test]
fn a_predecessor_whose_agent_first_reads_its_take_back_behind_the_next_bump() {
    use crate::host::agent::tests::fired;
    let laid = |reads| Laid {
        refused: None,
        reads,
        fence: 65,
    };
    let shows = |name: &str, left: &Left| {
        println!(
            "== {name}: the take-back ended on {}: {:?}",
            left.back.1, left.back.0
        );
        for (at, ends) in &left.starts {
            println!("   start of A at {at}: {ends:?}");
        }
        for read in &left.read {
            println!("   {read:?}");
        }
        println!("   B's wait ended on {}: {:?}", left.third.1, left.third.0);
        println!("   the record at the end: {:?}", left.record);
    };
    let ahead = taken_back_on_seconds(&laid(Reads::AheadOfTheBump));
    shows("the read ahead of the bump", &ahead);
    let (control, fired) = planted("unmarked", || {
        let left = taken_back_on_seconds(&laid(Reads::AheadOfTheBump));
        (left, fired())
    });
    shows("the control, its mark planted out", &control);
    println!("   fired: {fired}");
    let behind = taken_back_on_seconds(&laid(Reads::BehindTheBump));
    shows("the read behind the bump", &behind);
}
