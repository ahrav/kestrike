//! A's owner process outlives its host agent's restart. Hosts A, C, 21 and 22 each run an [`Agent`]: A owns the
//! warm volume's shard, C is its named standby and 21 and 22 probe, so each prober's vote is its own detector's
//! reading of A's heartbeats. Every agent takes one turn a detector window, in the order A, 21, 22, C: a message to
//! a host that turns later arrives in the window it was sent in, and a message to one that turned earlier arrives
//! in the next window.

use super::*;
use crate::failover::detect::host::WatchRefusal;
use crate::failover::report::{Health, HostReport};
use crate::host::Rerun;

/// The stamp of each host's first agent, as [`agent_of`] gives it.
const FIRST_STAMP: u64 = 1_000;

fn hosts() -> [Host; 4] {
    [a_host(), host(21), host(22), c_host()]
}

fn place(of: Host) -> usize {
    (hosts().iter().position(|host| *host == of)).expect("a host of the fleet")
}

/// A step a case runs ahead of each window of its fleet.
type Ahead = Box<dyn FnMut(&mut Fleet)>;

/// The heartbeats and probe messages addressed to one host that its next turn takes.
#[derive(Default)]
struct Mail {
    beats: Vec<Vec<u8>>,
    probes: Vec<Vec<u8>>,
}

/// What one window left: the time, A's health bit where A's agent turned, the reading C, 21 and 22 hold of A, and
/// the nominations C's agent has sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Window {
    now: u64,
    bit: Option<bool>,
    read: [Option<Liveness>; 3],
    nominations: usize,
}

struct Fleet {
    store: Shared,
    now: u64,
    /// `None` while A's agent is ended.
    a: Option<Agent>,
    /// A's agents so far.
    boots: u8,
    probers: [Agent; 2],
    c: Agent,
    /// The cell A's owner process publishes to.
    a_link: &'static Link,
    c_link: &'static Link,
    /// Whether C's standby wait runs and publishes to `c_link`.
    waiting: bool,
    /// A status A's agent takes at every turn, where no owner process publishes to `a_link`.
    standing: Option<Status>,
    mail: [Mail; 4],
    nominations: usize,
    windows: Vec<Window>,
    /// Each refusal C's agent returned, with its window's time.
    refused: Vec<(u64, WatchRefusal)>,
    /// Each report an agent of A sealed.
    reports: Vec<HostReport>,
    /// While set, no heartbeat passes between A and C in either direction; the probers hear both.
    cut: bool,
    /// Called with the fleet ahead of each window.
    ahead: Option<Ahead>,
}

impl Fleet {
    fn new(store: &Shared) -> Self {
        Self {
            store: store.clone(),
            now: 0,
            a: Some(agent_of(a_host(), store)),
            boots: 1,
            probers: [agent_of(host(21), store), agent_of(host(22), store)],
            c: agent_of(c_host(), store),
            a_link: Box::leak(Box::default()),
            c_link: Box::leak(Box::default()),
            waiting: false,
            standing: None,
            mail: Default::default(),
            nominations: 0,
            windows: Vec::new(),
            refused: Vec::new(),
            reports: Vec::new(),
            cut: false,
            ahead: None,
        }
    }

    /// A's agent ends. The mail addressed to it is lost until a new agent starts.
    fn end(&mut self) {
        self.a = None;
    }

    /// A new agent of A starts with a fresh boot nonce and `stamp`, the wall clock its host reads at the start. It
    /// holds no status, sync or heartbeat of the ended agent.
    fn start(&mut self, stamp: u64) {
        let own = a_host();
        let peers: Vec<_> = (hosts().into_iter()).filter(|peer| *peer != own).collect();
        self.boots += 1;
        let agent = Agent::new(
            &HostGate::qualified(),
            (own, [0xB0 | self.boots; 16], stamp),
            watch_bounds(),
            keys(own, &peers),
            reporting(own, 3 * H),
        );
        self.a = Some(agent.unwrap());
    }

    fn turn_of(&mut self, own: Host, statuses: &[Status]) -> Outputs {
        let mail = std::mem::take(&mut self.mail[place(own)]);
        let (records, placement) = ([shard_now(&self.store)], placement());
        let agent = match place(own) {
            0 => self.a.as_mut().expect("A's agent runs"),
            3 => &mut self.c,
            at => &mut self.probers[at - 1],
        };
        let out = agent.turn(
            self.now,
            Inputs {
                statuses,
                heartbeats: &slices(&mail.beats),
                probes: &slices(&mail.probes),
                sync: Some(Synced {
                    records: &records,
                    placement: &placement,
                }),
                clock: clock(self.now),
                ..Inputs::NONE
            },
        );
        for (to, beat) in &out.heartbeats {
            let between = [own, *to] == [a_host(), c_host()] || [own, *to] == [c_host(), a_host()];
            if !(self.cut && between) {
                self.mail[place(*to)].beats.push(beat.clone());
            }
        }
        for (to, message) in &out.probes {
            self.mail[place(*to)].probes.push(message.to_vec());
        }
        out
    }

    /// One detector window of the four hosts.
    fn window(&mut self) {
        if let Some(mut ahead) = self.ahead.take() {
            ahead(self);
            self.ahead = Some(ahead);
        }
        self.now += H;
        let mut bit = None;
        if self.a.is_some() {
            let mut statuses: Vec<Status> = self.standing.into_iter().collect();
            statuses.extend(self.a_link.status.take());
            let out = self.turn_of(a_host(), &statuses);
            for (_, message) in &out.messages {
                let _ = self.a_link.inbox.deliver(*message);
            }
            if let Some(report) = &out.report {
                let report = Reader::default().accept(report, reader_key).unwrap();
                self.reports.push(report);
            }
            bit = Some(self.a.as_ref().unwrap().healthy(self.now));
        } else {
            self.mail[0] = Mail::default();
        }
        for prober in [host(21), host(22)] {
            self.turn_of(prober, &[]);
        }
        let statuses: Vec<Status> = match self.waiting {
            true => self.c_link.status.take().into_iter().collect(),
            false => vec![Status::idle(shard(), volume_id(), run(3), Phase::Standby)],
        };
        let out = self.turn_of(c_host(), &statuses);
        self.nominations += deliver(&out, self.c_link);
        let now = self.now;
        (self.refused).extend(out.refused.iter().map(|refusal| (now, *refusal)));
        let of = |agent: &Agent| agent.watch().liveness(a_host());
        self.windows.push(Window {
            now,
            bit,
            read: [of(&self.c), of(&self.probers[0]), of(&self.probers[1])],
            nominations: self.nominations,
        });
    }

    fn run(&mut self, windows: u64) {
        for _ in 0..windows {
            self.window();
        }
    }
}

/// The standby periods a wait of [`take_over`] runs before it stops.
const WAIT_PERIODS: u32 = 12;

/// The windows A's agents turn before the first one ends.
const WARM: u64 = 30;

/// A fleet over the warm volume's records whose first agent of A turned for [`WARM`] windows and then ended; where
/// `stamp` is given, a new agent starts under it after `down` windows with no agent, and the fleet runs `after`
/// windows more.
fn ended(down: u64, stamp: Option<u64>, after: u64) -> Fleet {
    let store = warm_volume_certified(0).0.clone();
    let mut fleet = Fleet::new(&store);
    fleet.standing = Some(Status::idle(shard(), volume_id(), run(1), Phase::Serving));
    fleet.run(WARM);
    fleet.end();
    fleet.run(down);
    if let Some(stamp) = stamp {
        fleet.start(stamp);
    }
    fleet.run(after);
    fleet
}

fn dead(read: Option<Liveness>) -> bool {
    matches!(read, Some(Liveness::Dead(_)))
}

/// The count of windows behind the end of A's first agent at which `holds` first held, one for the first window
/// with no agent.
fn first(fleet: &Fleet, holds: impl Fn(&Window) -> bool) -> Option<u64> {
    let behind = |window: &Window| window.now / H - WARM;
    (fleet.windows.iter())
        .filter(|window| window.now > WARM * H)
        .find(|window| holds(window))
        .map(behind)
}

/// What a serving tenure of A left: A's exit, C's tenure where its takeover ran with the fleet's windows at its
/// start and at its end, the stored shard record and the fleet.
struct Served {
    exit: Exit,
    taken: Option<(Succeeded, u64, u64)>,
    record: ShardRecord,
    fleet: Fleet,
    /// The GETs of A's client that ended complete with the retained bytes, and the ones that ended any other way.
    answered: (u64, u64),
    /// The waits of C that a nomination started and that ended with no takeover.
    unstarted: u32,
}

/// C's standby wait from the window of its first nomination, and its tenure where a takeover commits, as
/// [`succeed_beside`] runs them. The wait's first period ends at once, as a wait that was running when the witness
/// arrived reads it inside the witness's window; each later period is one window of the fleet. A wait that ran
/// [`WAIT_PERIODS`] periods with no takeover stops and returns `None`. A's owner process takes no turn meanwhile.
fn take_over(
    store: &Shared,
    media: &Media,
    registry: &Control,
    fleet: &RefCell<Fleet>,
) -> Option<Succeeded> {
    let stop = AtomicBool::new(false);
    let periods = Cell::new(0);
    let link = fleet.borrow().c_link;
    fleet.borrow_mut().waiting = true;
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let run = || {
        staged_by(
            (registry.clone(), c_pair(), false),
            (store.clone(), media.clone()),
            (|| storage(1), 0),
            |disk, arena, fencing_clock, serving| {
                let fencer = fencer_of(disk, c_pair(), arena, fencing_clock);
                let recovery = stand_by(
                    (&HostGate::qualified(), &StandbyGate::qualified()),
                    (&inputs_of(c_host()), &instance),
                    &mut client(store),
                    &stored_c(),
                    |_| panic!("the named standby persists nothing"),
                    fencer,
                    serving,
                    Signals {
                        stop: &stop,
                        period: |_| {
                            periods.set(periods.get() + 1);
                            if periods.get() == 1 {
                                return false;
                            }
                            if periods.get() > WAIT_PERIODS {
                                stop.store(true, Ordering::Release);
                            }
                            fleet.borrow_mut().window();
                            true
                        },
                        nominations: || link.inbox.nomination(),
                        now: || fleet.borrow().now,
                        status: &link.status,
                        run: crate::host::link::tests::run(3),
                        window_us: H,
                        recovery: &mut attempts,
                    },
                );
                match recovery {
                    Ok(tenure) => *tenure,
                    Err(ended) => panic!("the standby ended {:?}", ended.exit),
                }
            },
            |mut stage| {
                let link: &'static Link = Box::leak(Box::default());
                let mut duties = linked_duties(
                    &stage,
                    Records {
                        holder: holder_of(c_host()),
                        instance: &instance,
                    },
                    link,
                );
                let mut gets = Gets::default();
                let (served, _) = stage.serve_until(
                    |rounds, _, stop| {
                        gets.step(rounds);
                        if gets.done.len() == 4 {
                            stop.store(true, Ordering::Release);
                        }
                    },
                    |owner: &mut TestOwner<'_>, now| duties.turn(owner, now),
                );
                Succeeded {
                    exit: served.exit,
                    served: gets.done,
                    nominations: fleet.borrow().nominations,
                }
            },
        )
    };
    // A wait that stopped ends the stage's recovery with a panic, which is this run's `None`.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).ok()
}

/// A's client: one GET at a time of objects 1 to 4 in turn while its session is active, each followed to its
/// outcome, so the owner's answered requests rise while it serves.
#[derive(Default)]
struct Asking {
    pending: Option<(u8, RequestId, Vec<u8>)>,
    /// The GETs that ended complete with the retained bytes of their object.
    complete: u64,
    /// The GETs that ended any other way.
    other: u64,
}

impl Asking {
    fn step(&mut self, rounds: &Rounds<'_>) {
        if let Some((n, id, bytes)) = self.pending.as_mut()
            && let Some(outcome) = rounds.fetched(*id, bytes)
        {
            match outcome == Fetched::Complete && *bytes == retained(*n) {
                true => self.complete += 1,
                false => self.other += 1,
            }
            self.pending = None;
        }
        let active = rounds.client.borrow().state() == SessionState::Active;
        if active && self.pending.is_none() {
            let n = ((self.complete + self.other) % 4) as u8 + 1;
            if let Ok(id) = rounds.try_get(n) {
                self.pending = Some((n, id, Vec::new()));
            }
        }
    }
}

/// A serves the warm volume through the production duties and answers its client's GETs for `windows` of the
/// fleet, or to its own exit. The fleet takes one window each time the owner's clock has passed a detector window,
/// and `ahead` runs ahead of each. With `takes`, C's standby wait starts at C's first nomination.
fn serving(windows: u64, ahead: impl FnMut(&mut Fleet) + 'static, takes: bool) -> Served {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    staged_over(volume, |mut stage| {
        let mut fleet = Fleet::new(&store);
        fleet.ahead = Some(Box::new(ahead));
        let a_link = fleet.a_link;
        let fleet = RefCell::new(fleet);
        let mut duties = linked_duties(&stage, records(), a_link);
        let (registry, media) = (stage.registry.clone(), stage.media.clone());
        let taken = RefCell::new(None);
        let asking = RefCell::new(Asking::default());
        let turned = Cell::new(None);
        let (seen, unstarted) = (Cell::new(0), Cell::new(0));
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                asking.borrow_mut().step(rounds);
                if fleet.borrow().now >= windows * H {
                    stop.store(true, Ordering::Release);
                }
            },
            |a: &mut TestOwner<'_>, now| {
                let exit = duties.turn(a, now);
                let last = turned.get().unwrap_or(now);
                turned.set(Some(last));
                if now - last >= H {
                    turned.set(Some(now));
                    fleet.borrow_mut().window();
                }
                let sent = fleet.borrow().nominations;
                if takes && taken.borrow().is_none() && sent > seen.get() {
                    let from = fleet.borrow().now / H;
                    let succeeded = take_over(&store, &media, &registry, &fleet);
                    let to = fleet.borrow().now / H;
                    seen.set(fleet.borrow().nominations);
                    match succeeded {
                        Some(succeeded) => *taken.borrow_mut() = Some((succeeded, from, to)),
                        None => {
                            fleet.borrow_mut().waiting = false;
                            unstarted.set(unstarted.get() + 1);
                        }
                    }
                }
                exit
            },
        );
        let asking = asking.into_inner();
        Served {
            exit: served.exit,
            taken: taken.into_inner(),
            record: shard_now(&store),
            fleet: fleet.into_inner(),
            answered: (asking.complete, asking.other),
            unstarted: unstarted.get(),
        }
    })
}

/// The script of one restart of A's agent: it ends behind window [`WARM`], and a new one starts under `stamp`
/// after `down` windows with no agent.
fn restart(down: u64, stamp: u64) -> impl FnMut(&mut Fleet) + 'static {
    move |fleet| {
        let done = fleet.now / H;
        if done == WARM {
            fleet.end();
        }
        if done == WARM + down {
            fleet.start(stamp);
        }
    }
}

/// [`restart`], and then no heartbeat passes between A and C for `cut` windows from window `at`.
fn restart_then_cut(
    down: u64,
    stamp: u64,
    (at, cut): (u64, u64),
) -> impl FnMut(&mut Fleet) + 'static {
    let mut restart = restart(down, stamp);
    move |fleet| {
        restart(fleet);
        let done = fleet.now / H;
        fleet.cut = (at..at + cut).contains(&done);
    }
}

impl Fleet {
    /// A new agent of `own`, C or a prober, starts with a fresh boot nonce under `stamp` and holds nothing of the
    /// ended one.
    fn start_of(&mut self, own: Host, stamp: u64) {
        let peers: Vec<_> = (hosts().into_iter()).filter(|peer| *peer != own).collect();
        self.boots += 1;
        let agent = Agent::new(
            &HostGate::qualified(),
            (own, [0xC0 | self.boots; 16], stamp),
            watch_bounds(),
            keys(own, &peers),
            reporting(own, 3 * H),
        )
        .unwrap();
        match place(own) {
            3 => self.c = agent,
            at => self.probers[at - 1] = agent,
        }
    }

    /// The windows from `from` on in which the prober at `at` read A dead, and the fleet's windows from `from` on.
    fn dead_windows(&self, at: usize, from: u64) -> (usize, usize) {
        let later = || self.windows.iter().filter(move |w| w.now > from * H);
        (
            later().filter(|w| dead(w.read[at])).count(),
            later().count(),
        )
    }
}

/// A fleet whose owner process of A publishes nothing, as one that ended ahead of the fleet's first window. A's
/// agent ends every `every` windows and a new one starts under a later stamp one window later; `None` keeps the
/// first agent. Runs `windows`.
fn silent_owner(every: Option<u64>, windows: u64) -> Fleet {
    let store = warm_volume_certified(0).0.clone();
    let mut fleet = Fleet::new(&store);
    for done in 0..windows {
        match every {
            Some(every) if done > 0 && done % every == 0 => fleet.end(),
            Some(every) if done % every == 1 && done > 1 => {
                let stamp = FIRST_STAMP + done;
                fleet.start(stamp);
            }
            _ => {}
        }
        fleet.window();
    }
    fleet
}

/// The windows a case's fleet runs behind [`WARM`].
const BEHIND: u64 = 60;

fn replays(fleet: &Fleet) -> usize {
    let replay = |(_, refusal): &&(u64, WatchRefusal)| *refusal == WatchRefusal::Replay;
    fleet.refused.iter().filter(replay).count()
}

/// C's tenure as [`take_over`] returned it, held to the tree's own takeover case: it served the four retained
/// objects and ended at its stop.
fn took_the_retained_set(succeeded: &Succeeded) {
    assert_eq!(succeeded.exit, Exit::Stopped);
    let expected: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
    assert_eq!(succeeded.served, expected, "C serves the retained set");
}

/// The control of the takeover case below. A's agent ends while A serves, and a new agent under a later stamp
/// starts with at most four windows between the two agents' turns. C sends no nomination, A answers every GET of
/// its client to its own stop, and the record names A with C standing by. At four windows C and both probers read
/// A silent for one window, and the new boot's first heartbeat ends that reading.
#[test]
fn an_agent_that_starts_again_within_four_windows_keeps_its_serving_owner() {
    for down in [0, 1, 3, 4] {
        let served = serving(WARM + BEHIND, restart(down, FIRST_STAMP + 1), true);
        let fleet = &served.fleet;
        assert_eq!(served.exit, Exit::Stopped, "down {down}");
        assert_eq!(fleet.nominations, 0, "down {down}");
        assert!(served.taken.is_none(), "down {down}");
        assert_eq!(served.unstarted, 0, "down {down}");
        let record = &served.record;
        assert_eq!((record.owner, record.standby), (a_host(), Some(c_host())));
        let (complete, other) = served.answered;
        assert!(
            complete > 100 && other == 0,
            "down {down}: {complete}, {other}"
        );
        for at in 0..3 {
            let suspected = first(fleet, |w| dead(w.read[at]));
            assert_eq!(
                suspected,
                (down == 4).then_some(4),
                "down {down}, observer {at}"
            );
        }
        let last = fleet.windows.last().unwrap();
        assert_eq!(last.read, [Some(Liveness::Alive); 3], "down {down}");
        assert_eq!(replays(fleet), 0, "down {down}");
    }
}

/// A's agent ends while A serves, and no agent of A turns for five windows or more. A's agents read A healthy at
/// every turn they took and A answered every GET of its client. C and both probers read A silent at the fourth
/// window, C nominates A's target at the fifth, and C's standby wait takes the volume inside that window: C serves
/// the retained set, the record names C with no standby, and A's tenure ends on the recorded holder.
#[test]
fn a_serving_owner_whose_agent_is_absent_five_windows_loses_its_volume() {
    for down in [5, 12] {
        let served = serving(WARM + BEHIND, restart(down, FIRST_STAMP + 1), true);
        let fleet = &served.fleet;
        let bits = fleet.windows.iter().filter_map(|w| w.bit);
        assert!(bits.clone().count() as u64 >= WARM, "down {down}");
        assert!(bits.clone().all(|healthy| healthy), "down {down}");
        let (complete, other) = served.answered;
        assert!(
            complete > 50 && other == 0,
            "down {down}: {complete}, {other}"
        );
        for at in 0..3 {
            assert_eq!(first(fleet, |w| dead(w.read[at])), Some(4), "down {down}");
        }
        assert_eq!(first(fleet, |w| w.nominations > 0), Some(5), "down {down}");
        let (succeeded, from, to) = served.taken.as_ref().expect("C's takeover committed");
        assert_eq!((from - WARM, to - WARM), (5, 5), "down {down}");
        assert_eq!(served.unstarted, 0, "down {down}");
        took_the_retained_set(succeeded);
        let record = &served.record;
        assert_eq!((record.owner, record.standby), (c_host(), None));
        assert_eq!(
            served.exit,
            Exit::Rerun(Rerun::RecordedHolder),
            "down {down}"
        );
    }
}

/// A new agent of A starts under a stamp equal to or below the ended agent's, with no window or one window between
/// the two agents' turns. C, whose heartbeats A's agent acknowledges, refuses the new boot as a replay until its own
/// window close reads the earlier boot silent, admits it in that turn and never reads A dead. The probers, which no
/// record of A's sync names and whose heartbeats A's agent therefore never acknowledges, read A silent from the
/// fourth window behind the earlier agent's end at every window of the run. Under a later stamp no observer reads
/// A dead at any window.
#[test]
fn a_new_agent_under_a_stamp_that_is_not_later_reads_silent_at_every_prober_while_it_runs() {
    const RUN: u64 = 20_000;
    for stamp in [FIRST_STAMP, FIRST_STAMP - 1] {
        for down in [0, 1] {
            let fleet = ended(down, Some(stamp), RUN);
            assert_eq!(fleet.dead_windows(0, WARM).0, 0, "{stamp}, down {down}: C");
            for prober in [1, 2] {
                let (dead, windows) = fleet.dead_windows(prober, WARM + 3);
                assert_eq!(windows as u64, RUN + down - 3, "{stamp}, down {down}");
                assert_eq!(dead, windows, "{stamp}, down {down}: prober {prober}");
            }
            assert_eq!(fleet.nominations, 0, "{stamp}, down {down}");
            assert_eq!(replays(&fleet) as u64, 3 - down, "{stamp}, down {down}");
        }
    }
    let fleet = ended(1, Some(FIRST_STAMP + 1), RUN);
    for observer in 0..3 {
        assert_eq!(
            fleet.dead_windows(observer, WARM).0,
            0,
            "observer {observer}"
        );
    }
    assert_eq!(replays(&fleet), 0);
}

/// The probers' silent reading of such a boot ends for every observer at a later agent of A whose stamp is above
/// every earlier one, and for one prober at a new agent of that prober, which holds no stamp of A.
#[test]
fn the_silent_reading_ends_at_a_later_stamp_or_at_a_new_agent_of_the_prober() {
    let mut fleet = ended(1, Some(FIRST_STAMP - 1), 100);
    assert_eq!(
        fleet.windows.last().unwrap().read.map(dead),
        [false, true, true]
    );
    fleet.end();
    fleet.run(1);
    fleet.start(FIRST_STAMP + 1);
    fleet.run(20);
    assert_eq!(fleet.windows.last().unwrap().read.map(dead), [false; 3]);

    let mut fleet = ended(1, Some(FIRST_STAMP - 1), 100);
    fleet.start_of(host(21), FIRST_STAMP + 1);
    fleet.run(20);
    assert_eq!(
        fleet.windows.last().unwrap().read.map(dead),
        [false, false, true]
    );
}

/// A's agent starts again one window behind its end, and thirty windows later no heartbeat passes between A and
/// C for three windows, the shortest loss at which C reads A silent. Behind a later stamp the probers hear A and
/// veto: C sends no nomination, under a loss of three windows and of six, and A serves to its own stop. Behind a
/// stamp that is not later the probers already read A silent, so their votes carry C's suspicion: C nominates A's
/// target one window behind its own reading and takes the volume from the serving owner.
#[test]
fn a_three_window_loss_between_owner_and_standby_takes_the_volume_behind_a_stamp_that_is_not_later()
{
    let windows = WARM + 30 + BEHIND;
    for cut in [3, 6] {
        let script = restart_then_cut(1, FIRST_STAMP + 1, (WARM + 30, cut));
        let served = serving(windows, script, true);
        let fleet = &served.fleet;
        assert_eq!(first(fleet, |w| dead(w.read[0])), Some(34), "cut {cut}");
        for prober in [1, 2] {
            assert_eq!(first(fleet, |w| dead(w.read[prober])), None, "cut {cut}");
        }
        assert_eq!(fleet.nominations, 0, "cut {cut}");
        assert_eq!(served.exit, Exit::Stopped, "cut {cut}");
        let record = &served.record;
        assert_eq!((record.owner, record.standby), (a_host(), Some(c_host())));
        assert_eq!(served.answered.1, 0, "cut {cut}");
    }
    for stamp in [FIRST_STAMP, FIRST_STAMP - 1] {
        let script = restart_then_cut(1, stamp, (WARM + 30, 3));
        let served = serving(windows, script, true);
        let fleet = &served.fleet;
        let bits = fleet.windows.iter().filter_map(|w| w.bit);
        assert!(bits.clone().all(|healthy| healthy), "{stamp}");
        assert_eq!(first(fleet, |w| dead(w.read[0])), Some(34), "{stamp}");
        for prober in [1, 2] {
            assert_eq!(first(fleet, |w| dead(w.read[prober])), Some(4), "{stamp}");
        }
        assert_eq!(first(fleet, |w| w.nominations > 0), Some(35), "{stamp}");
        let (succeeded, from, to) = served.taken.as_ref().expect("C's takeover committed");
        assert_eq!((from - WARM, to - WARM), (35, 35), "{stamp}");
        assert_eq!(served.unstarted, 0, "{stamp}");
        took_the_retained_set(succeeded);
        let record = &served.record;
        assert_eq!((record.owner, record.standby), (c_host(), None));
        assert_eq!(served.exit, Exit::Rerun(Rerun::RecordedHolder), "{stamp}");
        let (complete, other) = served.answered;
        assert!(complete > 100 && other == 0, "{stamp}: {complete}, {other}");
    }
}

/// The standby's side. A is lost with its agent. A C whose agent keeps turning nominates A's target at the fifth
/// window behind A's end. A C whose agent ends and starts again two windows behind A's end holds no reading of A
/// from the ended agent and nominates at the fifth window behind its own start.
#[test]
fn a_new_agent_of_the_standby_nominates_a_lost_owner_five_windows_behind_its_own_start() {
    let lost = |restarts: Option<u64>| {
        let store = warm_volume_certified(0).0.clone();
        let mut fleet = Fleet::new(&store);
        fleet.run(WARM);
        fleet.end();
        if let Some(at) = restarts {
            fleet.run(at);
            fleet.start_of(c_host(), FIRST_STAMP + 1);
        }
        fleet.run(20);
        first(&fleet, |w| w.nominations > 0)
    };
    assert_eq!(lost(None), Some(5));
    assert_eq!(lost(Some(2)), Some(7));
}

/// An owner process of A that publishes nothing, under a record that names C standby. One agent reads the role
/// unreported and the host unhealthy one window past the restart grace behind its first sync, and C nominates four
/// windows later. Agents that each start half a grace behind the one before, under later stamps and one window
/// apart, each count the grace from their own first sync: over two graces no agent reads the host unhealthy, C
/// never reads A dead, and every report reads the host healthy with its one owned role missing a producer.
#[test]
fn each_new_agent_gives_an_owner_with_no_status_a_restart_grace_of_its_own() {
    let grace = RESTART_GRACE_US / H;
    let windows = 2 * grace + 100;
    let unhealthy = |fleet: &Fleet| {
        let at = fleet.windows.iter().find(|w| w.bit == Some(false));
        at.map(|w| w.now / H)
    };
    let nominated = |fleet: &Fleet| {
        let at = fleet.windows.iter().find(|w| w.nominations > 0);
        at.map(|w| w.now / H)
    };

    let one = silent_owner(None, windows);
    assert_eq!(unhealthy(&one), Some(grace + 1));
    assert_eq!(nominated(&one), Some(grace + 5));

    let many = silent_owner(Some(grace / 2), windows);
    assert_eq!(many.boots, 5);
    assert_eq!(unhealthy(&many), None);
    assert_eq!(nominated(&many), None);
    assert!(many.windows.iter().all(|w| !dead(w.read[0])));
    let missing = Members::Known { used: 1, limit: 1 };
    assert!(many.reports.len() as u64 > windows / 4);
    for report in &many.reports {
        assert_eq!(report.host.health, Some(Health::Healthy));
        assert_eq!(report.host.producer_missing, missing);
    }
}
