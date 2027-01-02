//! A predecessor's take-back that stopped behind its write, laid on whole seconds through the production agents of
//! the hosts, the production wait of the predecessor and that of a third host.
//!
//! A serves the warm volume, its duties commit a transfer to C, and a designation names A over C's tenure. C's host
//! falls silent before C serves. A's agent nominates A's process, C is fenced, and A's wait takes the shard back and
//! ends behind its acknowledged write. A's next start bumps the record and holds behind that bump, at its own
//! preempt. B then attaches, enrolls and is designated, and each later start of A holds at a connect that refuses,
//! up to one that serves where a case lays it. In one case A's connect refuses from the take-back on, and then no
//! start of A bumps the record. A start of A that falls behind B's takeover waits.
//!
//! One agent of A's host lives through all of it, or up to its restart where a case lays one. What it reads ahead of
//! A's wait is a replay: the transfer has committed before the timeline begins, and the statuses of A's serving
//! tenure come from an owner's restart over another warm volume, and not from the process whose duties transferred.
//! From that wait on, each status that the agent takes is one that a wait or an incarnation over the timeline's own
//! world published.
//!
//! The designation of B is an input: a loop that had counted both moves names no standby (MOVE-BOUND in
//! `failover::zone_loop::slot`), so B's name stands for one that was started again. The fence of A is the loop's act
//! and an input as well. B's nominations, its wait, its writes and its tenure are its host's own.

use std::ops::Range;

use super::*;
use crate::bind::supervise::POLICY;
use crate::failover::detect::beat::BeatError;
use crate::failover::detect::host::{Revalidated, WatchRefusal};
use crate::failover::detect::{Failure, Liveness};
use crate::failover::takeover::tests::{b_record, holder_of};
use crate::failover::zone_loop::directory::{Directory, HostProjection};
use crate::host::agent::tests::{fired, planted, slices};
use crate::host::agent_hosts_tests::watch_bounds as second_bounds;
use crate::host::link::Inbound;
use crate::host::serve::tests::content;
use crate::host::standby_tests::waits_on;
use crate::host::supervise::{Core, Event as Supervised, Output};
use crate::net::owner_tests::{PRINCIPALS, entries};
use crate::net::ownership::Shard;

/// A's agent reads the record with its serving tenure up to this second.
const SERVES: u64 = 5;
/// C's agent makes its last turn at this second.
const LOST: u64 = 7;
/// A's take-back ends behind its write on this second. C's last heartbeat arrives one second behind its turn and
/// fills the window that closes at 9. Three empty windows close by 12, a probe and its answer take a second each,
/// and the answers of 14 make the quorum that A's agent nominates on.
const BACK: u64 = 14;
/// A's next start bumps the record on this second: the supervisor's core waits one second behind the take-back, and
/// the start says that it starts one second behind the core's tick.
const BUMP: u64 = BACK + 2;
/// B's wait is stopped on this second ahead of its role read, unless it ends before: one restart grace behind the
/// bump, the first start of A past that grace two seconds on, and ten windows of the detector.
const END: u64 = BUMP + 72;
/// The run of A's first start behind the take-back. A's wait ran as the one before, and each later start of A is the
/// run next to the one ahead of it. A's agent orders the starts by run.
const RERUN: u32 = 8;

/// Where A's agent first reads the record that names A owner again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    /// Between the take-back's write and A's next start, one attempt above the nomination it sent.
    AheadOfTheBump,
    /// Behind the bump of that start, two attempts above it.
    BehindTheBump,
}

/// The inputs of one run.
struct Laid {
    /// The attach error of A's connects from its take-back on. Without one the take-back stops at A's own holder and
    /// A's first start behind it at its own preempt.
    refused: Option<SpdkAttachError>,
    reads: Reads,
    /// The seconds from the first nomination that B's agent sends to the fence of A, and none for no fence.
    fence: Option<u64>,
    /// The seconds in which A's connect is answered. A start of A that falls on one serves, and the last of them is the
    /// second that the end of its tenure is given.
    answers: Range<u64>,
    /// The second ahead of whose turn A's agent starts again, alone on its host.
    again: Option<u64>,
    /// B's wait is stopped on this second ahead of its role read, unless it ends before.
    until: u64,
}

/// A start of A that the supervisor's core gave.
struct Due {
    /// The second on which it says that it starts, one behind the core's tick.
    at: u64,
    run: u32,
    /// The exit label that the core starts it with.
    ended: Label,
}

/// The start of A's run `pid` under the exit label `ended`. It is settled, whatever the supervisor's core says of it:
/// that is read where a changed role ends a run, and none of A's ends so here.
fn starts(pid: u32, ended: Label) -> Begins {
    Begins {
        run: run(pid),
        unsettled: false,
        ..Begins::under(ended)
    }
}

/// One host of the timeline: its agent, the link to its process, and what other agents sent it in the last second.
struct Peer {
    host: Host,
    agent: Agent,
    link: Rc<Link>,
    beats: Vec<Vec<u8>>,
    probes: Vec<Vec<u8>>,
}

/// The agent of `host`, started at `booted_at_us` with a boot nonce of that start.
fn agent_of(host: Host, booted_at_us: u64) -> Agent {
    let mut boot = boot_of(host);
    boot[..8].copy_from_slice(&booted_at_us.to_le_bytes());
    Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (host, boot, booted_at_us),
        second_bounds(),
        keys(host),
        reporting(host, 10 * STATUS_US),
    )
    .expect("an agent")
}

/// What a status of B's wait says: its phase, and the check its last takeover attempt was refused at.
type Standing = (Phase, Option<RecoveryCheck>);

fn standing(status: &Status) -> Standing {
    let check = status.entry.and_then(|entry| entry.recovery.check);
    (status.phase, check)
}

/// What one second read, behind the take-back.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Second {
    at: u64,
    /// The health bit of A's host.
    healthy: bool,
    /// The failure that B's agent reads A's host dead by.
    dead: Option<Failure>,
    /// Whether B's agent sent its process a nomination.
    nominates: bool,
    /// The status of B's wait that B's agent took.
    waits: Option<Standing>,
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
    /// The supervisor's core of A's process under the shell's policy, from the start of A's wait on. The tenure ahead
    /// of that wait served, so no unplanned end stands behind the core there. [`Seconds::ended`] says what it is given.
    core: Core,
    next: Option<Due>,
    /// The starts of A that met the attach error, each with the exit label that its `Starting` status carries.
    refused: Vec<(u64, Option<Label>)>,
    /// The start of A behind its take-back that served: its second and its end.
    served: Option<(u64, Ends)>,
    /// The start of A that found the record naming another host: its second, and the view periods that it waited.
    displaced: Option<(u64, u32)>,
    /// The reports that A's agent sealed, each with its second and the record that the agents read there.
    reports: Vec<(u64, ShardRecord, Vec<u8>)>,
    /// Each nomination an agent sent its process, with its second.
    nominated: Vec<(u64, Host)>,
    /// The nominations that the last wait took from the inbox of its process, each as its own call returned it.
    handed: Vec<Revalidated>,
    /// The second on which the last fence was laid.
    fenced: Option<u64>,
    read: Vec<Second>,
}

impl Seconds {
    /// The hosts at second zero over the world behind A's transfer. The feed replays a serving tenure of A ahead of
    /// that transfer: the statuses of an owner's restart over a warm volume of its own, which serves at the attempt
    /// that the transfer moves on from. Its suffix is certified one block further than that of the volume that was
    /// transferred.
    fn new(laid: Laid) -> Self {
        let named = handed().1;
        let (ends, serving) = comes_up(&World::warm(false), starts(1, Label::Rerun));
        let before = named.before;
        let served = Ends::serves(road_of(&before), RecoveryKind::Restart, Label::Rerun);
        assert_eq!(ends, served, "A's tenure ahead of the transfer");
        let mut feed = Feed(Vec::new());
        feed.run(&serving, (1, 2), SERVES);
        let hosts = [a_host(), c_host(), b_host(), host(21), host(22)];
        let placement: Vec<(Host, Partition)> =
            hosts.into_iter().zip((1..).map(Partition)).collect();
        let peer = |host: Host| Peer {
            host,
            agent: agent_of(host, 1_000),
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
            core: Core::new(POLICY, None, &Source::INITIAL).expect("the initial namespace"),
            next: None,
            refused: Vec::new(),
            served: None,
            displaced: None,
            reports: Vec::new(),
            nominated: Vec::new(),
            handed: Vec::new(),
            fenced: None,
            read: Vec::new(),
        }
    }

    fn peer(&self, host: Host) -> &Peer {
        let peer = self.peers.iter().find(|peer| peer.host == host);
        peer.expect("a host of the timeline")
    }

    /// One second: the start of A and the start of its agent that fall on it, and then one turn of each live host's
    /// agent. A turn takes what the other agents sent in the second before, the statuses its host's process published
    /// since, and the record as it stands.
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
            dead: None,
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
            if own && self.laid.again == Some(at) {
                peer.agent = agent_of(peer.host, now);
            }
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
            for (volume, message) in out.messages {
                let ours = inputs().holder().volume;
                assert_eq!(volume, ours, "the volume of a message at {at}");
                if matches!(message, Inbound::Nominate(_)) {
                    self.nominated.push((at, peer.host));
                    read.nominates |= peer.host == b_host();
                }
                assert!(peer.link.inbox.deliver(message), "at {at}");
            }
            if own {
                read.healthy = peer.agent.healthy(now);
                self.reports
                    .extend(out.report.map(|bytes| (at, record, bytes)));
            }
            if peer.host == b_host() {
                read.waits = statuses.last().map(standing);
                read.dead = match peer.agent.watch().liveness(a_host()) {
                    Some(Liveness::Dead(suspicion)) => Some(suspicion.failure),
                    _ => None,
                };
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
    /// own preempt, behind its bump, unless A's connect refuses from the take-back on. A start on a second of
    /// `answers` serves and says that it serves one second on. Its first serving turn with an entry returns a fault.
    /// The feed then repeats the last status each second to the last of `answers`, and that second is given as the
    /// end's: both lay the tenure's length, and the incarnation does not run through those seconds. Each other start
    /// calls its connector once, meets the attach error there, writes no bump and holds within its second. Behind each
    /// of these ends the supervisor's core gives the next start.
    ///
    /// A start that finds the record naming another host leaves the stored item at its version and its bytes, issues
    /// no reservation command, though its connect would be answered, and ends waiting. The core is given nothing of it,
    /// so no start follows it.
    fn start(&mut self) {
        let Some(due) = self.next.take_if(|due| due.at == self.at) else {
            return;
        };
        let (at, from) = (due.at, road(&self.world.store));
        if from.0 != a_host() {
            // No other writer runs between the two reads of the item, so a write of any value there is this start's.
            let item = || (self.world.store.0.borrow().current(&Key::Shard(shard()))).cloned();
            let successor = item();
            let periods = Rc::new(Cell::new(0));
            let waited = Rc::clone(&periods);
            let begins = Begins {
                parking: Box::new(move || waited.set(waited.get() + 1)),
                ..starts(due.run, due.ended)
            };
            let (ends, statuses) = comes_up(&self.world, begins);
            let behind = item();
            self.displaced = Some((at, periods.get()));
            self.feed.run(&statuses, (at, at), at);
            let left = ((ends.exit, ends.unnamed), ends.to, ends.issued, behind);
            let waits = ((Exit::Stopped, true), from, Vec::new(), successor);
            assert_eq!(left, waits, "A's start at {at}, behind its successor");
            return;
        }
        if self.laid.answers.contains(&at) {
            let begins = Begins {
                exit: Some(Exit::Fault("a fault of a serving turn".to_owned())),
                ..starts(due.run, due.ended)
            };
            let (ends, statuses) = comes_up(&self.world, begins);
            let last = self.laid.answers.end - 1;
            self.feed.run(&statuses, (at, at + 1), last);
            self.ended(due.run, last, &ends.exit, &statuses);
            self.served = Some((at, ends));
            return;
        }
        let bumps = due.run == RERUN && self.laid.refused.is_none();
        let (refused, open, issued) = match bumps {
            true => {
                self.world.registry.borrow_mut().mutation_status = Some(conflict());
                let preempt = restart::Check::Preempt(restart::Failed(Some(conflict())));
                (None, Cause::Restart(preempt), vec!["report", "preempt"])
            }
            false => {
                let connect = SpdkAttachError::Connect;
                let driver = OpenReason::Driver(connect.clone());
                (Some(connect), Cause::Open(driver), Vec::new())
            }
        };
        let connects = Rc::new(Cell::new(0));
        let connecting = Rc::clone(&connects);
        let begins = Begins {
            refused,
            connecting: Box::new(move || connecting.set(connecting.get() + 1)),
            ..starts(due.run, due.ended)
        };
        let (ends, statuses) = comes_up(&self.world, begins);
        self.feed.run(&statuses, (at, at), at);
        self.ended(due.run, at, &ends.exit, &statuses);
        if !bumps {
            let starting = |status: &&Status| status.phase == Phase::Starting;
            let label = statuses.iter().find(starting).and_then(|says| says.ended);
            self.refused.push((at, label));
        }
        let attempts = from.2 + u32::from(bumps);
        let recovery = target(a_host(), attempts);
        let to: Road = (a_host(), from.1, attempts);
        let held = (Exit::Held { recovery }, to, Opening::Refused(open), issued);
        let left = (ends.exit, ends.to, ends.open, ends.issued);
        assert_eq!((left, connects.get()), (held, 1), "A's start at {at}");
    }

    /// The supervisor's core ticks at `now_us` and gives a start of A, with the exit label it starts it with.
    fn ticks(&mut self, now_us: u64) -> Option<Label> {
        let started = self.core.step(Supervised::Tick { now_us });
        let Some(Output::Start { ended, .. }) = started else {
            panic!("A's start at {now_us} us: {started:?}");
        };
        ended
    }

    /// The run `run` of A ends in `exit` on the second `at`, behind `statuses`, and the supervisor's core gives the
    /// wake and the exit label of the next start. That wake falls on a whole second, as the timeline's seconds need.
    ///
    /// The core is given what this call gives it, and runs under no shell. Of each status it gets whether the status is
    /// one of a served tenure, under the incarnation that the core started last and not under the one that the status
    /// names. The second of the end is its caller's word.
    fn ended(&mut self, run: u32, at: u64, exit: &Exit, statuses: &[Status]) {
        let incarnation = self.core.last().expect("a start of A");
        for status in statuses {
            let served = status.served();
            let _ = (self.core).step(Supervised::Status {
                incarnation,
                served,
            });
        }
        let woken = self.core.step(Supervised::End {
            incarnation,
            now_us: at * STATUS_US,
            label: Some(Label::from(exit)),
            planned: false,
            unpublished: None,
        });
        let Some(Output::Wake { at_us }) = woken else {
            panic!("A's end at {at}: {woken:?}");
        };
        assert!(at_us.is_multiple_of(STATUS_US), "A's wake at {at_us} us");
        self.next = Some(Due {
            at: at_us / STATUS_US + 1,
            run: run + 1,
            ended: self.ticks(at_us).expect("the label of A's end"),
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

    /// The production wait of `identity`'s host from the next second on, to its end or to its stop ahead of the role
    /// read of the second `until`, with the fence of [`Seconds::waited`].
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
        let (took, handed) = waits_on(
            (&store, &registry),
            identity,
            refused,
            (&link, &now),
            &mut second,
        );
        self.handed = handed;
        Taken {
            from,
            to: road(&store),
            issued: commands(&registry).split_off(logged),
            took,
        }
    }

    /// The production incarnation of B from the next second on, with the fence of [`Seconds::waited`]: its wait, and
    /// the tenure of the takeover that ends that wait. A client then gets the first object of the warm volume, and the
    /// incarnation stops at a serving turn behind that GET. B's agent takes the statuses of the wait, one second at a
    /// time, and those of the tenure come back in the end.
    ///
    /// B enters with its enrolled pair's write-back settled, as the harness gives each enrolled standby. A standby
    /// whose write-back is unread owes the shard record one write of its own value, and no such write is laid here.
    fn third_comes_up(&mut self) -> Served {
        let world = World {
            store: self.world.store.clone(),
            registry: Rc::clone(&self.world.registry),
            media: self.world.media.clone(),
            other: Some(b_record),
            ..World::standby()
        };
        let ahead = (shard_now(&world.store), commands(&world.registry).len());
        let link = Rc::clone(&self.peer(b_host()).link);
        let now = Rc::clone(&self.now);
        // B's own requests alone: the fence and the cases' other writes go through clients of their own.
        let recorder = Recorder::new(&world.store);
        let connected = Rc::new(Cell::new(false));
        let last = Rc::new(Cell::new(None));
        let connecting = {
            let (link, recorder) = (Rc::clone(&link), recorder.clone());
            let (connected, last) = (Rc::clone(&connected), Rc::clone(&last));
            move || {
                // B's agent turns no more from here on, so the last status of the wait is read here.
                last.set(link.status.take().as_ref().map(standing));
                recorder.device("connect");
                connected.set(true);
            }
        };
        let statuses = RefCell::new(Vec::new());
        let take = || statuses.borrow_mut().extend(link.status.take());
        let principals = entries();
        let keys = Keys {
            principals: &PRINCIPALS[..1],
            entries: &principals[..1],
            epoch: 1,
            put: &[],
        };
        let mut key = [0; KEY_LEN];
        key.copy_from_slice(principals[0].key);
        let (fence, periods) = (self.laid.fence, self.laid.until - self.at);
        let mut park = || {
            let unfenced = self.fenced.is_none();
            self.waited(b_host(), fence);
            if unfenced && self.fenced.is_some() {
                recorder.device("fence");
            }
        };
        let drive = Drive {
            holder: holder_of(b_host()),
            entered: true,
            witness_us: Box::new(move || now.get()),
            park: &mut park,
            park_periods: periods as u32,
            connecting: Box::new(connecting),
            reading: Box::new(|_, _, _| {
                if connected.get() {
                    take();
                }
            }),
            keyed: Some((keys, key)),
            recorder: Some(recorder.clone()),
            ..Drive::plain()
        };
        let mut ran = incarnation(&world, &link, drive);
        take();
        let got = (ran.client, std::mem::take(&mut ran.fetched));
        let mut writes = vec![Vec::new()];
        for request in [std::mem::take(&mut ran.before_stop), recorder.take()].concat() {
            match request {
                Request::Device(_) => writes.push(Vec::new()),
                Request::Write(key, _) => writes.last_mut().expect("a part").push(key),
                Request::Read(_) => {}
            }
        }
        let (ends, _) = ends_of(&world, ahead, ran, statuses.take());
        Served {
            at: self.at,
            last: last.get(),
            ends,
            writes,
            got,
        }
    }
}

/// What the production incarnation of B left.
#[derive(Debug, PartialEq)]
struct Served {
    /// The second of the wait's last view period, in which its takeover starts. The timeline stands from there on, so
    /// this times neither the takeover nor the service behind it.
    at: u64,
    /// The last status that the wait published, as the connect of its takeover found it.
    last: Option<Standing>,
    /// Its end, with the statuses of its tenure.
    ends: Ends,
    /// The keys of the store writes that B's process issued over its whole incarnation, in three parts: ahead of the
    /// fence of A, from that fence to the connect of its takeover, and behind that connect. A write of the value
    /// that stands counts as any other.
    writes: Vec<Vec<Key>>,
    /// The state of the client's session with the outcome of its GET, and the bytes the GET returned.
    got: (Option<(SessionState, Option<Fetched>)>, Vec<u8>),
}

/// The road of the module's text under `laid`, to the designation of B one second behind A's first start. The seconds
/// it read are those behind the take-back.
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
    // The core starts A's process as its wait begins.
    run.ticks(run.at * STATUS_US);
    let taken = run.waits(Identity::owner(), refused, Some(0), 2 * BACK);
    let exit = taken.took.exit.clone().expect("the take-back's exit");
    let back: Road = (a_host(), None, 7);
    let own_holds = Cause::Takeover(takeover::Check::Holder(HolderRefusal::Own));
    let holds = (own_holds, RecoveryCheck::Holder);
    let stopped = match run.laid.refused {
        None => Taken::refused((successor, back), holds, "driver", &["report"]),
        Some(_) => Taken::unconnected((successor, back)),
    };
    assert_eq!((taken, run.at), (stopped, BACK), "the take-back");
    // The wait takes a valid nomination of the tenure it reads ahead of the mark of that tenure's fence. The fence is
    // laid on the nomination's own second, and its mark alone starts the same takeover, so the end above reads the
    // same where the nomination is lost.
    let now = run.at * STATUS_US;
    let handed = (run.handed.iter()).map(|sent| (sent.shard, sent.target, now < sent.until_us));
    let handed: Vec<(Shard, Target, bool)> = handed.collect();
    let over = (shard(), target(c_host(), successor.2), true);
    assert_eq!(handed, [over], "the nomination that A's wait was handed");
    run.read.clear();
    run.fenced = None;

    // A wait publishes no status of a served tenure, so the core is given its end alone.
    run.ended(RERUN - 1, BACK, &exit, &[]);
    let next = run.next.as_ref().map(|due| due.at);
    assert_eq!(next, Some(BUMP), "A's next start");
    run.unread = run.laid.reads == Reads::BehindTheBump;
    run.second();
    run.unread = false;
    run.second();
    let bumped = u32::from(run.laid.refused.is_none());
    let beside: Road = (a_host(), Some(b_host()), 7 + bumped);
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
    /// The start of A behind B's takeover: its second, and the view periods that it waited.
    displaced: Option<(u64, u32)>,
    /// The starts of A that met the attach error, each with the exit label that its `Starting` status carries.
    refused: Vec<(u64, Option<Label>)>,
    /// The reports that A's agent sealed behind the take-back, each with its second and the record read there.
    reports: Vec<(u64, ShardRecord, Vec<u8>)>,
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
    run.reports.retain(|(at, ..)| *at > BACK);
    Left {
        before,
        read: run.read,
        fenced: run.fenced.unwrap_or(END),
        third,
        served: run.served,
        displaced: run.displaced,
        refused: run.refused,
        reports: run.reports,
    }
}

/// The inputs of the two cases in which each start of A up to its fence holds and one agent of A lives to the end.
/// The fence of A falls past the first start of A behind the restart grace.
fn laid(reads: Reads) -> Laid {
    Laid {
        refused: None,
        reads,
        fence: Some(60),
        answers: 0..0,
        again: None,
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

/// A's agent first reads its take-back behind the bump of A's next start, two attempts above the nomination it sent,
/// and it took no status of a served tenure above that nomination's attempt. So it marks the shard on that read ("The
/// takeover mark" of the runbook `RB-blocker.md`; the decision
/// `docs/decisions/2027-01-01-0215-takeover-mark-behind-a-later-bump.md`). No start of A serves from there to the end,
/// so the mark stands. A's host reads healthy over each start that holds, past one restart grace and ten windows of
/// the detector, B's agent nominates nobody, and B's wait issues no write and no reservation command and lasts to its
/// stop on [`END`]. The record stays on A beside B, and no start of A finds it naming another host.
///
/// The control plants the mark out of the agent's reading, and the agent then judges A as any owner. A hold of A turns
/// its host's bit beside the named standby, B's agent nominates, and once A is fenced B takes the shard over: a second
/// takeover within two minutes of the first.
///
/// What the helper lays on the seconds is an input and no reading: C's last turn, the second on which each incarnation
/// of A ends, the designation of B, and the fence of A. The supervisor's core gives the backoff behind each of those
/// ends. The mark of A's fence starts B's takeover by itself, with no nomination (`Takeover::at_mark`). So the helper
/// counts the fence from the first nomination of B's agent and lays none where none comes. B's name stands for a loop
/// that was started again.
///
/// The seconds that the control asserts, by the rules that state them:
///
/// - 19, the bit falls. A's first start, whose own preempt meets Reservation Conflict, publishes a final status in
///   phase `Held`. That status leaves the start's `Starting` row, which carries no hold, so the bit stands while the
///   record names B from 17 on. The second start carries the exit label `held` (HOST-HEALTH in `host::agent`). It
///   follows the hold of 16 by the supervisor's backoff for a second unplanned end, two seconds.
/// - 25, B's agent first nominates. The unhealthy heartbeat of 19 arrives at 20, the windows that close at 21, 22 and
///   23 read it declared (DECLARED-FRESH in `failover::detect::host`), and a probe and its answer take a second each.
/// - 27, B's agent takes the refusal of the takeover that the nomination of 25 started. A stands unfenced
///   (TAKEOVER-FENCE in `failover::takeover`), and the wait publishes a refusal at its next role read, on 26.
/// - The fence's own second: B's takeover completes in that second's role read. It registers B's pair and preempts
///   A's.
/// - One second on: the record names B alone, one attempt up, and A's host owns nothing that could turn its bit.
/// - 87, two seconds behind that takeover: A's next start. It finds B named and waits, to the harness's stop on its
///   second view period.
#[test]
fn a_host_that_first_reads_its_take_back_behind_the_next_bump_keeps_the_shard_and_the_control_with_no_mark_does_not()
 {
    let run = || taken_back_on_seconds(laid(Reads::BehindTheBump));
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
            cause: None,
            device: "unconnected",
            writes: Vec::new(),
            recovery: (None, None, None, None),
        },
    };
    assert_eq!(left.third, (waited, END), "the end of B's wait");
    let record = changes(&left.read, |second| second.record);
    assert_eq!(record, [(17, beside)], "the shard record");
    assert_eq!(left.displaced, None, "A's starts behind a successor");

    let (left, fired) = planted("unmarked", || (run(), fired()));
    assert!(fired, "control: the plant changed a reading of the mark");
    let fenced = left.fenced;
    let healthy = changes(&left.read, |second| second.healthy);
    let turned = [(17, true), (19, false), (fenced + 1, true)];
    assert_eq!(healthy, turned, "control: the health bit of A's host");
    let first = nominated(&left.read);
    assert_eq!(first, Some(25), "control: the first nomination");
    let waits = changes(&left.read, |second| second.waits);
    let standing = |check| Some((Phase::Standby, check));
    let published = [
        (17, None),
        (18, standing(None)),
        (27, standing(Some(RecoveryCheck::Unfenced))),
        (fenced + 2, None),
    ];
    assert_eq!(waits, published, "control: the statuses of B's wait");
    let commands = ["report", "register", "lineage", "report"];
    let completed = Taken::completed((beside, b_host()), &commands);
    let third = (completed, fenced);
    assert_eq!(left.third, third, "control: the end of B's wait");
    let record = changes(&left.read, |second| second.record);
    let moved = [(17, beside), (fenced + 1, (b_host(), None, 9))];
    assert_eq!(record, moved, "control: the shard record");
    let waited = Some((87, 2));
    assert_eq!(
        left.displaced, waited,
        "control: A's start behind its successor"
    );
}

/// A's agent reads its take-back between the write and the bump, one attempt above the nomination it sent, and marks
/// the shard. Its host then reads healthy over each start that holds, past one restart grace and ten windows of the
/// detector, B's agent nominates nobody, and B's wait issues no write and no reservation command and lasts to its
/// stop on [`END`].
///
/// The control plants the mark out of the agent's reading. The bit falls and B's agent nominates, each on the second
/// that the case of the late read derives for its control, and once A is fenced B's wait takes the shard over as it
/// does there.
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
            cause: None,
            device: "unconnected",
            writes: Vec::new(),
            recovery: (None, None, None, None),
        },
    };
    assert_eq!(left.third, (waited, END), "the end of B's wait");

    let (left, fired) = planted("unmarked", || (run(), fired()));
    assert!(fired, "control: the plant changed a reading of the mark");
    let healthy = changes(&left.read, |second| second.healthy);
    let turned = [(17, true), (19, false), (left.fenced + 1, true)];
    assert_eq!(healthy, turned, "control: the health bit of A's host");
    let first = nominated(&left.read);
    assert_eq!(first, Some(25), "control: the first nomination");
    let commands = ["report", "register", "lineage", "report"];
    let completed = Taken::completed((beside, b_host()), &commands);
    let third = (completed, left.fenced);
    assert_eq!(left.third, third, "control: the end of B's wait");
    let record = changes(&left.read, |second| second.record);
    let moved = [(17, beside), (left.fenced + 1, (b_host(), None, 9))];
    assert_eq!(record, moved, "control: the shard record");
}

/// A's agent reads its take-back ahead of A's next start, one attempt above the nomination it sent, and marks the
/// shard. A's starts then refuse their connect from 19 to 87, nine starts over 68 seconds and so past one restart
/// grace, and the next start serves. A's host reads healthy from the sync that names it owner again to that tenure's
/// first serving status and through the tenure, and B's agent nominates nobody in that time.
///
/// The agent ends the mark at a serving status of the tenure ("The takeover mark" of the runbook `RB-blocker.md`).
/// The case shows less: at the hold behind the tenure the mark protects A no longer, so that hold turns the bit, and
/// B's agent nominates. It reads the same where the mark ends at a later status of that tenure than the first.
///
/// The inputs are those of the case of the late read, less the fence: no second fences A, so B takes nothing over.
/// A's connect is answered from 88 to 102. The start of 96 serves, and its first serving turn with an entry returns a
/// fault. A's agent is fed that entry on 98 and the same status again on each second from 99 to 102, and 102 is the
/// second that the tenure's end is given.
///
/// The seconds that the case asserts, by the rules that state them:
///
/// - 19 to 87, the starts that refuse. The hold of 16 is the second unplanned end in a row, so the supervisor waits
///   two seconds behind it, then four, and then eight, its cap. Each start says that it starts one second behind the
///   supervisor's tick. Behind the tenure that served the waits begin again at one second, so the starts of 104, 106,
///   109 and 114 refuse as well.
/// - 41, the alarm row `producer-missing` fires. Each report from 21 to 91 counts the owned role that no process
///   serves, beside the entry of the hold (HELD-RESTART-LATCH in `host::agent`), and the row fires at the third in a
///   row. The report of 101 counts none, and that of 111 is the first beside the later hold.
/// - 96, the start that serves: the supervisor's backoff of 8 seconds stands behind the hold of 87.
/// - 101, the first report with the owner's entry. The start says that it serves on 97 and holds an entry from 98 on.
/// - 106, the bit falls. The start of 104 says that it starts under the exit label `fault`, which the product gives the
///   tenure's end and which the start's row keeps, and the start of 106 carries the exit label `held` (HOST-HEALTH in
///   `host::agent`).
/// - 112, B's agent nominates, six seconds behind the bit as in the control of the case of the late read.
///
/// The control plants the mark out of the agent's reading, over the same timeline. The bit falls with the first start
/// that carries the exit label `held` and rises with the first serving status, and B's agent nominates between them.
#[test]
fn a_host_that_reads_its_take_back_ahead_of_the_next_bump_stays_healthy_over_its_refused_starts_until_one_serves()
 {
    let run = || {
        let left = taken_back_on_seconds(Laid {
            fence: None,
            answers: 88..103,
            until: 113,
            ..laid(Reads::AheadOfTheBump)
        });
        let read = [&left.before[..], &left.read].concat();
        (left, read)
    };
    let (left, read) = run();
    let refused = [19, 24, 33, 42, 51, 60, 69, 78, 87];
    let met = [
        &refused.map(|at| (at, Some(Label::Held)))[..],
        &[(104, Some(Label::Fault))],
        &[106, 109, 114].map(|at| (at, Some(Label::Held))),
    ]
    .concat();
    assert_eq!(left.refused, met, "the starts that meet the refusal");
    let span_us = (refused[refused.len() - 1] - refused[0]) * STATUS_US;
    assert!(span_us > RESTART_GRACE_US, "past one restart grace");
    let healthy = changes(&read, |second| second.healthy);
    let turned = [(15, true), (106, false)];
    assert_eq!(healthy, turned, "the health bit of A's host");
    let first = nominated(&read);
    assert_eq!(first, Some(112), "the first nomination of B's agent");
    let beside: Road = (a_host(), Some(b_host()), 8);
    let serves = Ends {
        exit: Exit::Fault("a fault of a serving turn".to_owned()),
        ..Ends::serves(beside, RecoveryKind::Restart, Label::Held)
    };
    assert_eq!(left.served, Some((96, serves)), "the start that serves");
    let sealed = Reports {
        at: (2..=11).map(|period| 1 + 10 * period).collect(),
        marks: "hhhhhhhhoh".to_owned(),
        missing: "1111111101".to_owned(),
        owned: Some(101),
        fired: (1, Some(41)),
    };
    let read_back = reported(a_host(), left.reports);
    assert_eq!(read_back, sealed, "the reports of A's agent");
    let record = changes(&read, |second| second.record);
    let back = |standby, attempts| (a_host(), standby, attempts);
    let raised = [
        (15, back(None, 7)),
        (16, back(None, 8)),
        (17, beside),
        (96, back(Some(b_host()), 9)),
    ];
    assert_eq!(record, raised, "the shard record");

    let ((_, read), fired) = planted("unmarked", || (run(), fired()));
    assert!(fired, "control: the plant changed a reading of the mark");
    let healthy = changes(&read, |second| second.healthy);
    let turned = [(15, true), (19, false), (97, true), (106, false)];
    assert_eq!(healthy, turned, "control: the health bit of A's host");
    let first = nominated(&read);
    assert_eq!(first, Some(25), "control: the first nomination");
}

/// A's take-back stops at a connect that refuses, behind its write and ahead of its preempt, and A's connect refuses
/// from there on. A's agent reads the record one attempt above the nomination it sent, marks the shard, and its host
/// reads healthy beside the named standby. Then A's agent alone starts again. The mark ends with the agent that held
/// it ("The takeover mark" of the runbook `RB-blocker.md`), so the new agent judges the next hold of the same A as
/// any owner's: the bit falls, B's agent nominates, and once A is fenced B takes the shard over and serves its
/// retained contents.
///
/// The inputs: the start of A's agent on 40, the second on which each incarnation of A ends, the designation of B, and
/// the fence of A 60 seconds behind the first nomination of B's agent. B's name stands for a loop that was started
/// again. B's side is one production incarnation: its wait takes the nominations of its own agent, and its takeover
/// goes on to the tenure.
///
/// The seconds that the case asserts, by the rules that state them:
///
/// - 42, the bit falls. A's start of that second is the first behind the agent's, and it carries the exit label
///   `held` (HOST-HEALTH in `host::agent`).
/// - 46, B's agent reads A's host dead by its own declaration. The heartbeat of 42 arrives at 43, and the windows that
///   close at 44, 45 and 46 read it declared (DECLARED-FRESH in `failover::detect::host`).
/// - 48, B's agent nominates: a probe and its answer take a second each.
/// - 50, B's agent takes the refusal of the takeover that the nomination started, since A stands unfenced
///   (TAKEOVER-FENCE in `failover::takeover`).
/// - The view period of the fence's own second: B's takeover starts. It writes the record once, registers B's pair,
///   preempts A's, and serves warm at the epoch of its attempt. The timeline stands from there on, so the case reads
///   the order of these and no second of B's service. The last status that the wait published still shows the
///   refusal.
/// - One second on: the record names B alone, one attempt up, and A's host owns nothing that could turn its bit.
///
/// B's process issues no store write ahead of the fence, over each view period of its wait. Between the fence and its
/// connect it writes the shard record once. Behind the connect it fences the two coverage pages and then, as the
/// tenure opens, writes its own shard record twice: the confirm of the value that stands and the start of its own
/// suffix.
#[test]
fn a_host_whose_agent_alone_starts_again_behind_its_stopped_take_back_loses_the_shard_to_its_named_standby()
 {
    let mut run = designated(Laid {
        refused: Some(SpdkAttachError::Connect),
        again: Some(40),
        until: 120,
        ..laid(Reads::AheadOfTheBump)
    });
    let third = run.third_comes_up();
    run.second();
    run.second();
    let (read, fenced) = (run.read, run.fenced.unwrap_or(120));
    let healthy = changes(&read, |second| second.healthy);
    let turned = [(15, true), (42, false), (fenced + 1, true)];
    assert_eq!(healthy, turned, "the health bit of A's host");
    let dead = read.iter().find(|second| second.dead.is_some());
    let dead = dead.map(|second| (second.at, second.dead));
    let declared = Some((46, Some(Failure::Declared)));
    assert_eq!(dead, declared, "what B's agent reads of A's host");
    let first = nominated(&read);
    assert_eq!(first, Some(48), "the first nomination of B's agent");
    // B's agent takes a status a second up to the fence's. The timeline gives it none of the tenure's.
    let waiting = read.iter().filter(|second| second.at <= fenced).copied();
    let waits = changes(&waiting.collect::<Vec<_>>(), |second| second.waits);
    let published = [
        (15, None),
        (17, Some((Phase::Starting, None))),
        (18, Some((Phase::Standby, None))),
        (50, Some((Phase::Standby, Some(RecoveryCheck::Unfenced)))),
    ];
    assert_eq!(waits, published, "the statuses of B's wait");
    let beside: Road = (a_host(), Some(b_host()), 7);
    let completed = Some(RecoveryOutcome::Completed);
    let entry = (
        Some((shard_record().generation, epoch(8))),
        Some(RecordedRole::Owner),
        Some(State::Serving),
        Some(RecoveryKind::Takeover),
        completed,
    );
    let ends = Ends {
        to: (b_host(), None, 8),
        recovery: (Some(RecoveryKind::Takeover), completed, None, None, None),
        said: vec![
            (Phase::Serving, None, None),
            (Phase::Serving, None, Some(entry)),
        ],
        ..Ends::serves(beside, RecoveryKind::Lineage, Label::Rerun)
    };
    let (record, page) = (Key::Shard(shard()), |at| Key::Page(shard(), at));
    let served = Served {
        at: fenced,
        last: Some((Phase::Standby, Some(RecoveryCheck::Unfenced))),
        ends,
        writes: vec![
            Vec::new(),
            vec![record],
            vec![page(0), page(1), record, record],
        ],
        got: (
            Some((SessionState::Active, Some(Fetched::Complete))),
            content(1, 1),
        ),
    };
    assert_eq!(third, served, "B's incarnation");
    let record = changes(&read, |second| second.record);
    let moved = [
        (15, (a_host(), None, 7)),
        (17, beside),
        (fenced + 1, (b_host(), None, 8)),
    ];
    assert_eq!(record, moved, "the shard record");
}
