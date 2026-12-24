use super::*;
use crate::failover::arbiter::{ArbiterBounds, Partition};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::beat::BeatError;
use crate::failover::detect::host::{WatchBounds, WatchRefusal};
use crate::failover::report::{Ended, Health, Members, Metadata, held_tenure};
use crate::failover::retire::Target;
use crate::host::agent::tests::{set_threshold, slices};
use crate::host::agent::{Outputs, SELF_SUSPECT, Synced};
use crate::host::link::{Inbound, Incarnation};
use crate::storage::{LoadCause, LoadRefusal};

use super::super::observe::ZONE as ZONE_KEY;

const H: u64 = 1_000_000;
const STEP: u64 = H / 2;

thread_local! {
    static WINDOWS: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    static HOLDER_HALVES: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

pub(super) fn bounds() -> WatchBounds {
    let h = H * WINDOWS.get();
    WatchBounds {
        detect: DetectBounds {
            h,
            d: 3,
            tau: 0,
            jitter: h / 2,
            peer_grace: 2 * h,
            exit_windows: 2,
            dwell: 3 * h,
            hosts: 32,
        },
        arbiter: ArbiterBounds {
            h,
            holder_grace: h * HOLDER_HALVES.get() / 2,
            k: 2,
            rounds: 3,
            clock_age: 100 * h,
            dwell: 2 * h,
            hosts: 8,
        },
        shards: 128,
        per_tick: 4,
        self_suspect: SELF_SUSPECT,
    }
}

fn agent_at(number: u64, hosts: u64) -> Agent {
    let own = host(number);
    let peers: Vec<Host> = (1..=hosts).filter(|n| *n != number).map(host).collect();
    let period = NonZeroU64::new(REPORT_PERIOD_US).unwrap();
    let writer = Writer::new(own, &host_key(number), period).unwrap();
    let build = BuildIdentity {
        era: ERA,
        digest: Some([0xB1; 32]),
    };
    let agent = Agent::new(
        &HostGate::qualified(),
        (own, boot_of(own), 500),
        bounds(),
        keys(own, &peers),
        (writer, build),
    );
    agent.unwrap()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Move {
    at_us: u64,
    shard: u32,
    from: u64,
    to: u64,
}

#[derive(Debug, Default)]
struct Seen {
    moves: Vec<Move>,
    health_changes: BTreeMap<u64, Vec<(u64, bool)>>,
    unhealthy_reports: BTreeMap<u64, usize>,
    missing_reports: BTreeMap<u64, usize>,
    repair_turns: BTreeMap<u64, usize>,
    row_ticks: BTreeMap<u32, BTreeMap<String, usize>>,
    overdue_ticks: BTreeMap<u32, usize>,
    refused: Vec<String>,
    able: BTreeMap<u32, Vec<u64>>,
    refusals: BTreeMap<(u64, u32), usize>,
    starts: BTreeMap<(u64, u32), Vec<u64>>,
    served: BTreeMap<(u64, u32), u64>,
    nominations: Vec<(u64, u64, u32)>,
    out_refusals: usize,
    unwell: Vec<(u64, u32)>,
    ticks: Vec<Vec<(u32, String)>>,
    acts: Vec<Vec<String>>,
    kinds: BTreeMap<String, usize>,
    sealed: Vec<(u64, u64, usize, String)>,
}

#[derive(Debug, Default)]
struct Mail {
    beats: Vec<Vec<u8>>,
    probes: Vec<Vec<u8>>,
}

struct Mesh {
    lab: Lab,
    agents: BTreeMap<u64, Agent>,
    mail: BTreeMap<u64, Mail>,
    placement: Vec<(Host, Partition)>,
    quiet: Vec<(u64, u32)>,
    records: Vec<ShardRecord>,
    statuses: BTreeMap<u64, Vec<Status>>,
    gauges: BTreeMap<u64, Headroom>,
    sync: bool,
    sub: u64,
    healthy: BTreeMap<u64, bool>,
    watched: Vec<u32>,
    yields_after: Option<usize>,
    streak: BTreeMap<u64, usize>,
    held: BTreeMap<(u64, u32), u64>,
    bumps: bool,
    side: fn(u64) -> u8,
    refusing: Vec<u64>,
    unopenable: Vec<(u64, u32)>,
    unopened: BTreeMap<(u64, u32), u64>,
    later: BTreeMap<(u64, u32), u64>,
    procs: BTreeMap<(u64, u32), health_forms::Proc>,
    out: Option<(u64, u64)>,
    rising_us: Option<u64>,
    agenda: agent_restart::Agenda,
    seen: Seen,
}

impl Mesh {
    fn new((hosts, shards): (u64, u32)) -> Self {
        let mut lab = Lab::new(hosts, shards, 1);
        lab.product = true;
        let listing = lab.cell.fixture.listing.as_ref().unwrap();
        let placed = listing.hosts.iter();
        let placement = placed.map(|entry| (entry.host, entry.placement.partition));
        let placement = placement.collect();
        Self {
            lab,
            agents: (1..=hosts).map(|n| (n, agent_at(n, hosts))).collect(),
            mail: BTreeMap::new(),
            placement,
            quiet: Vec::new(),
            records: Vec::new(),
            statuses: BTreeMap::new(),
            gauges: BTreeMap::new(),
            sync: false,
            sub: 0,
            healthy: BTreeMap::new(),
            watched: Vec::new(),
            yields_after: None,
            streak: BTreeMap::new(),
            held: BTreeMap::new(),
            bumps: false,
            side: whole,
            refusing: Vec::new(),
            unopenable: Vec::new(),
            unopened: BTreeMap::new(),
            later: BTreeMap::new(),
            procs: BTreeMap::new(),
            out: None,
            rising_us: None,
            agenda: agent_restart::Agenda::default(),
            seen: Seen::default(),
        }
    }

    fn alive(&self) -> Vec<u64> {
        let hosts = 1..=self.lab.cell.fixture.hosts;
        hosts.filter(|n| !self.lab.dead.contains(n)).collect()
    }

    fn refresh(&mut self) {
        let shards = self.lab.cell.fixture.shards;
        self.records = (1..=shards).map(|n| self.lab.cell.shard(n)).collect();
        self.statuses.clear();
        for number in self.alive() {
            let entries = self.lab.entries(number);
            let speaks = |entry: &&VolumeEntry| !self.quiet.contains(&(number, entry.shard.get()));
            let statuses = entries.iter().filter(speaks).map(|entry| Status {
                tenure: entry.tenure,
                entry: Some(*entry),
                ..Status::idle(
                    entry.shard,
                    entry.volume,
                    self.run_of(number, entry.shard.get()),
                    entry.phase.unwrap(),
                )
            });
            let statuses = statuses.collect();
            self.statuses.insert(number, statuses);
            self.gauges.insert(number, self.lab.truth(number));
        }
        self.sync = true;
    }

    fn step(&mut self) {
        let now = self.lab.cell.now_us + self.sub * STEP;
        if self.bump_held(now) {
            self.refresh();
        }
        let scripted = self.scripted(now);
        let outage = self.outage(now);
        let mut unwell = 0u32;
        let known = Gauge::known(1, 4);
        let mut nominated = Vec::new();
        let alive = self.alive();
        for &number in &alive {
            let Mail { beats, probes } = self.mail.remove(&number).unwrap_or_default();
            let Some(entered) = self.present(number, now) else {
                continue;
            };
            let mut statuses = self.statuses[&number].clone();
            statuses.extend(self.held_statuses(number, now));
            statuses.extend(self.unopened_statuses(number, now));
            statuses.extend(scripted.get(&number).into_iter().flatten().copied());
            if entered == agent_restart::Entered::Bare {
                statuses.clear();
            }
            let synced = self.sync || entered != agent_restart::Entered::Ran;
            let (beats, probes) = (slices(&beats), slices(&probes));
            let headroom = Headroom {
                ram: known,
                cpu_load: known,
                iops: known,
                bandwidth: known,
                workers: known,
                ..self.gauges[&number]
            };
            let sync = Synced {
                records: &self.records,
                placement: &self.placement,
            };
            let inputs = Inputs {
                statuses: &statuses,
                heartbeats: &beats,
                probes: &probes,
                sync: (synced && !outage).then_some(sync),
                clock: clock(now),
                wall_us: now,
                host: HostSample {
                    headroom,
                    recovery_io: known,
                },
            };
            let agent = self.agents.get_mut(&number).unwrap();
            let out = agent.turn(now, inputs);
            let healthy = agent.healthy(now);
            if self.healthy.insert(number, healthy) != Some(healthy) {
                let changes = self.seen.health_changes.entry(number).or_default();
                changes.push((now, healthy));
            }
            unwell |= u32::from(!healthy) << number;
            self.route(number, now, out, &alive, &mut nominated);
        }
        self.seen.unwell.push((now, unwell));
        self.sync = self.sync && outage;
        self.sub += 1;
        for (by, shard, target) in nominated {
            self.take(by, shard, target, now);
        }
    }
}

impl Mesh {
    fn route(
        &mut self,
        number: u64,
        now: u64,
        out: Outputs,
        alive: &[u64],
        nominated: &mut Vec<(u64, u32, Target)>,
    ) {
        for (to, bytes) in out.heartbeats {
            if alive.contains(&to.get()) && (self.side)(number) == (self.side)(to.get()) {
                self.mail.entry(to.get()).or_default().beats.push(bytes);
            }
        }
        for (to, bytes) in out.probes {
            if alive.contains(&to.get()) && (self.side)(number) == (self.side)(to.get()) {
                let probes = &mut self.mail.entry(to.get()).or_default().probes;
                probes.push(bytes.to_vec());
            }
        }
        for (_, message) in out.messages {
            if let Inbound::Nominate(witness) = message {
                nominated.push((number, witness.shard.get(), witness.target));
            }
        }
        if out.repair.is_some() {
            *self.seen.repair_turns.entry(number).or_default() += 1;
        }
        let stray = [WatchRefusal::Beat(BeatError::Sender), WatchRefusal::Prober];
        for refusal in out
            .refused
            .into_iter()
            .filter(|refusal| !stray.contains(refusal))
        {
            *self.seen.kinds.entry(format!("{refusal:?}")).or_default() += 1;
            if self.seen.refused.len() < 20 {
                let line = format!("{now} host {number}: {refusal:?}");
                self.seen.refused.push(line);
            }
        }
        if let Some(refusal) = out.seal_refused {
            let line = format!("{now} host {number}: seal {refusal:?}");
            self.seen.refused.push(line);
        }
        let Some(report) = out.report else {
            return;
        };
        let key = |_| Some(ReportKey::derive(&host_key(number)));
        let read = Reader::default().accept(&report, key).unwrap();
        if self.agenda.booted(number) {
            let missing = format!("{:?}", read.host.producer_missing);
            let sealed = (now, number, read.entries.len(), missing);
            self.seen.sealed.push(sealed);
        }
        let streak = self.streak.entry(number).or_default();
        *streak = match read.host.health {
            Some(Health::Unhealthy) => *streak + 1,
            _ => 0,
        };
        if read.host.health == Some(Health::Unhealthy) {
            *self.seen.unhealthy_reports.entry(number).or_default() += 1;
        }
        if matches!(read.host.producer_missing, Members::Known { used, .. } if used > 0) {
            *self.seen.missing_reports.entry(number).or_default() += 1;
        }
        let reports = &mut self.lab.cell.fixture.world.reports;
        reports.insert(host(number), report);
    }

    fn take(&mut self, by: u64, number: u32, target: Target, now: u64) {
        let record = self.lab.cell.shard(number);
        if record.standby != Some(host(by)) || Target::of(&record) != target {
            return;
        }
        if self
            .seen
            .nominations
            .iter()
            .all(|seen| (seen.1, seen.2) != (by, number))
        {
            self.seen.nominations.push((now, by, number));
        }
        if self.outage(now) {
            self.seen.out_refusals += 1;
            return;
        }
        if self.refusing.contains(&by) {
            *self.seen.refusals.entry((by, number)).or_default() += 1;
            return;
        }
        super::super::actuate::take_over(&self.lab.cell, number);
        let deposed = record.owner.get();
        if self.unopened.remove(&(deposed, number)).is_some() {
            self.quiet.retain(|quiet| *quiet != (deposed, number));
            *self.later.entry((deposed, number)).or_default() += 1_000;
        }
        if self.unopenable.contains(&(by, number)) {
            self.hush(by, number);
            self.unopened.insert((by, number), now + STEP);
        }
        self.lab.moved.push(number);
        self.rise(by, number, now);
        self.seen.moves.push(Move {
            at_us: now,
            shard: number,
            from: record.owner.get(),
            to: by,
        });
        self.refresh();
    }

    fn round(&mut self) {
        self.refresh();
        self.sub = 0;
        for _ in 0..self.lab.config().tick_us / STEP {
            self.step();
        }
        let declaring = self.declaring();
        cures::DECLARING.set(declaring);
        let unread = self
            .outage(self.lab.cell.now_us)
            .then_some(Key::Standbys(ZONE_KEY));
        self.lab.cell.faults.borrow_mut().unread = unread;
        let (survey, outcomes) = self.lab.close();
        self.lab.cell.faults.borrow_mut().unread = None;
        self.seen.ticks.push(self.lab.rows.clone());
        let acts = outcomes.iter().map(|outcome| format!("{outcome:?}"));
        self.seen.acts.push(acts.collect());
        for row in &survey.status().shards {
            let number = row.shard.get();
            if !self.watched.contains(&number) {
                continue;
            }
            let label = format!("{:?}, {:?}", row.state, row.blocker);
            let rows = self.seen.row_ticks.entry(number).or_default();
            *rows.entry(label).or_default() += 1;
            *self.seen.overdue_ticks.entry(number).or_default() += usize::from(row.overdue);
        }
    }

    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.round();
        }
    }

    fn settled(size: (u64, u32)) -> Self {
        let mut mesh = Self::new(size);
        let mut ticks = 0;
        while mesh.lab.figures.bare.last() != Some(&0) {
            mesh.round();
            ticks += 1;
            assert!(ticks < 900, "the bring-up settles");
        }
        let config = mesh.lab.config();
        mesh.run((config.attach_window_us / config.tick_us) as usize + 1);
        assert_eq!(mesh.lab.figures.bare.last(), Some(&0));
        assert_eq!(mesh.seen.moves, []);
        println!("   bring-up of {size:?} settled at tick {ticks}");
        mesh.lab.restart_counts();
        mesh.seen = Seen::default();
        mesh.plan_restarts();
        mesh
    }
}

impl Mesh {
    fn hush(&mut self, number: u64, shard: u32) {
        self.quiet.push((number, shard));
    }

    fn end(&mut self, number: u64) {
        self.lab.cell.lose(number);
        self.lab.dead.push(number);
        self.mail.remove(&number);
    }

    fn edges(&self) -> Vec<(u64, u64, u32)> {
        let shards = 1..=self.lab.cell.fixture.shards;
        let edge = |number: u32| {
            let record = self.lab.cell.shard(number);
            Some((record.owner.get(), record.standby?.get(), number))
        };
        shards.filter_map(edge).collect()
    }

    fn rings_of_two(&self) -> Vec<(u64, u64, u32, u32)> {
        let edges = self.edges();
        let mut rings = Vec::new();
        for &(a, b, x) in &edges {
            for &(c, d, y) in &edges {
                if a < b && (c, d) == (b, a) {
                    rings.push((a, b, x, y));
                }
            }
        }
        rings
    }

    fn rings_of_three(&self) -> Vec<[(u64, u32); 3]> {
        let edges = self.edges();
        let mut rings = Vec::new();
        for &(a, b, x) in &edges {
            for &(b2, c, y) in edges.iter().filter(|edge| edge.0 == b) {
                for &(c2, a2, z) in edges.iter().filter(|edge| edge.0 == c) {
                    if a < b && a < c && b != c && (b2, c2, a2) == (b, c, a) {
                        rings.push([(a, x), (b, y), (c, z)]);
                    }
                }
            }
        }
        rings
    }

    fn able(&self, number: u32) -> Vec<u64> {
        let record = self.lab.cell.shard(number);
        let owner = record.owner.get();
        let edges = self.edges();
        let census = census_of(self.lab.cell.store());
        let slots = |n: u64| {
            let entries = census.iter().flat_map(|census| census.entries());
            entries.filter(|(_, entry)| entry.host == host(n)).count()
        };
        let roles = |n: u64| edges.iter().filter(|e| e.0 == n || e.1 == n).count();
        let config = self.lab.config();
        let able = |n: &u64| {
            let n = *n;
            self.healthy.get(&n) == Some(&true)
                && n != owner
                && Some(host(n)) != record.standby
                && n % 3 != owner % 3
                && n % 2 != owner % 2
                && slots(n) < config.standbys_per_host_max as usize
                && roles(n) < crate::failover::zone_loop::config::HOST_ROLES_MAX as usize
        };
        self.alive().into_iter().filter(able).collect()
    }

    fn show(&self, name: &str, from_us: u64) {
        let seconds = |at: u64| (at as f64 - from_us as f64) / 1e6;
        println!("== {name}");
        for moved in &self.seen.moves {
            let Move {
                at_us,
                shard,
                from,
                to,
            } = *moved;
            println!(
                "   shard {shard} moved from host {from} to host {to} at {:.1} s",
                seconds(at_us)
            );
        }
        for (number, changes) in &self.seen.health_changes {
            let changes = changes
                .iter()
                .filter(|(at, healthy)| *at >= from_us || !healthy);
            let line: Vec<String> = changes
                .map(|(at, healthy)| {
                    format!(
                        "{} at {:.1} s",
                        if *healthy { "healthy" } else { "unhealthy" },
                        seconds(*at)
                    )
                })
                .collect();
            if !line.is_empty() {
                println!("   host {number}: {}", line.join(", "));
            }
        }
        println!(
            "   reports sealed unhealthy {:?}, with a producer missing {:?}, turns with a repair demand {:?}",
            self.seen.unhealthy_reports, self.seen.missing_reports, self.seen.repair_turns
        );
        for (number, rows) in &self.seen.row_ticks {
            let overdue = self.seen.overdue_ticks.get(number).copied().unwrap_or(0);
            println!("   shard {number}: rows {rows:?}, overdue ticks {overdue}");
        }
        if !self.seen.refused.is_empty() {
            println!("   refused: {:?}", self.seen.refused);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Hush(u64, u32),
    End(u64),
    Speak(u64, u32),
    Hold(u64, u32),
    Refuse(u64),
    Unopenable(u64, u32),
}

impl Mesh {
    fn apply(&mut self, fault: Fault) {
        match fault {
            Fault::Hush(number, shard) => self.hush(number, shard),
            Fault::End(number) => self.end(number),
            Fault::Speak(number, shard) => self.quiet.retain(|quiet| *quiet != (number, shard)),
            Fault::Hold(number, shard) => {
                self.hush(number, shard);
                self.held.insert((number, shard), self.lab.cell.now_us);
            }
            Fault::Refuse(number) => self.refusing.push(number),
            Fault::Unopenable(number, shard) => self.unopenable.push((number, shard)),
        }
    }
}

fn play(size: (u64, u32), faults: &[(usize, Fault)], watched: &[u32], ticks: usize) -> (Mesh, u64) {
    play_with(size, faults, watched, ticks, None)
}

fn play_with(
    size: (u64, u32),
    faults: &[(usize, Fault)],
    watched: &[u32],
    ticks: usize,
    yields_after: Option<usize>,
) -> (Mesh, u64) {
    let mut mesh = Mesh::settled(size);
    mesh.watched = watched.to_vec();
    mesh.yields_after = yields_after;
    let from = mesh.lab.cell.now_us;
    for tick in 0..ticks {
        for (_, fault) in faults.iter().filter(|(at, _)| *at == tick) {
            mesh.apply(*fault);
        }
        mesh.round();
        if tick == 8 {
            for &number in watched {
                let able = mesh.able(number);
                mesh.seen.able.insert(number, able);
            }
        }
    }
    (mesh, from)
}

impl Mesh {
    fn moves(&self, from_us: u64) -> Vec<(u32, u64, u64, u64)> {
        let moves = self.seen.moves.iter();
        let tenths = |m: &Move| (m.at_us - from_us) / 100_000;
        moves.map(|m| (m.shard, m.from, m.to, tenths(m))).collect()
    }

    fn health(&self, number: u64, from_us: u64) -> Vec<(u64, bool)> {
        let changes = self.seen.health_changes.get(&number);
        let changes = changes.into_iter().flatten();
        let since = changes.filter(|(at, _)| *at >= from_us);
        since
            .map(|(at, healthy)| ((at - from_us) / 100_000, *healthy))
            .collect()
    }

    fn rows(&self, shard: u32) -> Vec<(String, usize)> {
        let rows = self.seen.row_ticks.get(&shard);
        let rows = rows.into_iter().flatten();
        rows.map(|(row, ticks)| (row.clone(), *ticks)).collect()
    }

    fn exposed(&self, hosts: &[u64]) -> Vec<u32> {
        let edges = self.edges().into_iter();
        let named =
            edges.filter(|(owner, standby, _)| hosts.contains(standby) && !hosts.contains(owner));
        named.map(|(.., shard)| shard).collect()
    }
}

const ZONE: (u64, u32) = (30, 72);
const RING: (u64, u64, u32, u32) = (14, 15, 43, 14);
const RUN_TICKS: usize = 900;

fn ring() -> Vec<(usize, Fault)> {
    let (a, b, x, y) = RING;
    vec![(0, Fault::Hush(a, x)), (0, Fault::Hush(b, y))]
}

const HELD: &str = "Protected, None";

#[test]
fn one_quiet_owner_process_moves_to_its_standby_and_its_host_reads_healthy_again() {
    let (mesh, from) = play((6, 3), &[(0, Fault::Hush(2, 1))], &[1], 30);
    mesh.show("one quiet owner process, 6 hosts and 3 shards", from);
    assert_eq!(mesh.moves(from), [(1, 2, 1, 640)]);
    assert_eq!(mesh.health(2, from), [(600, false), (645, true)]);
    assert_eq!(mesh.seen.unhealthy_reports.get(&2), Some(&1));
}

#[test]
fn the_settled_zones_hold_hosts_that_stand_for_each_other() {
    let sizes = [(6, 3), (30, 24), (12, 36), (30, 48), (30, 72)];
    let mut counts = Vec::new();
    for size in sizes {
        let mesh = Mesh::settled(size);
        let (twos, threes) = (mesh.rings_of_two(), mesh.rings_of_three());
        let mut pairs: Vec<(u64, u64)> = twos.iter().map(|ring| (ring.0, ring.1)).collect();
        pairs.sort_unstable();
        pairs.dedup();
        let hosts = size.0 as usize;
        println!(
            "== {size:?}: {} shard pairs in a ring of two, on {} host pairs of {}; {} rings of three",
            twos.len(),
            pairs.len(),
            hosts * (hosts - 1) / 2,
            threes.len()
        );
        println!("   rings of two (host, host, shard, shard): {twos:?}");
        counts.push((twos.len(), pairs.len(), threes.len()));
    }
    println!("   counts {counts:?}");
    assert_eq!(counts[0], (0, 0, 0));
    assert_eq!(counts[1], (0, 0, 0));
    assert_eq!(counts[2], (0, 0, 0));
    assert_eq!(counts[3], (18, 18, 0));
    assert_eq!(counts[4], (42, 30, 0));
    assert!(Mesh::settled(ZONE).rings_of_two().contains(&RING));
}

#[test]
fn two_quiet_owner_processes_on_hosts_that_stand_for_each_other_never_move() {
    let (a, b, x, y) = RING;
    let (mesh, from) = play(ZONE, &[(0, Fault::Hush(a, x))], &[x, y], 60);
    mesh.show("control: one quiet process of the ring", from);
    assert_eq!(mesh.moves(from), [(13, a, 13, 640), (x, a, b, 640)]);
    assert_eq!(mesh.health(a, from), [(600, false), (645, true)]);

    let chain = [(0, Fault::Hush(a, x)), (0, Fault::Hush(b, 44))];
    let (mesh, from) = play(ZONE, &chain, &[x, 44], 60);
    mesh.show("control: two quiet processes in a chain", from);
    assert_eq!(
        mesh.moves(from),
        [(13, a, 13, 640), (44, b, 16, 640), (x, a, b, 650)]
    );
    assert_eq!(mesh.health(b, from), [(600, false), (645, true)]);
    assert_eq!(mesh.health(a, from), [(600, false), (655, true)]);

    let (mesh, from) = play(ZONE, &ring(), &[x, y], RUN_TICKS);
    mesh.show("ring of two quiet processes", from);
    assert_eq!(mesh.moves(from), [(13, a, 13, 640), (44, b, 16, 640)]);
    assert_eq!(mesh.health(a, from), [(600, false)]);
    assert_eq!(mesh.health(b, from), [(600, false)]);
    assert_eq!(mesh.rows(x), [(HELD.to_owned(), RUN_TICKS)]);
    assert_eq!(mesh.rows(y), [(HELD.to_owned(), RUN_TICKS)]);
    assert_eq!(mesh.seen.overdue_ticks[&x] + mesh.seen.overdue_ticks[&y], 0);
    assert_eq!(mesh.seen.able[&x].len(), 9);
    assert_eq!(mesh.seen.able[&y].len(), 9);
    assert_eq!(mesh.seen.unhealthy_reports[&a], 894);
    assert_eq!(mesh.seen.missing_reports[&a], 899);
    assert_eq!(mesh.exposed(&[a, b]), [13, 15, 44, 72]);
    assert_eq!(mesh.seen.refused, Vec::<String>::new());
}

#[test]
fn the_ring_ends_when_one_of_its_hosts_ends_or_one_of_its_processes_speaks_again() {
    let (a, b, x, y) = RING;
    let mut ends = ring();
    ends.push((30, Fault::End(b)));
    let (mesh, from) = play(ZONE, &ends, &[x, y], 120);
    mesh.show("ring, then host b ends at tick 30", from);
    let first = [(13, a, 13, 640), (44, b, 16, 640)];
    assert_eq!(mesh.moves(from)[..2], first);
    assert_eq!(mesh.moves(from)[2..], [(x, a, 13, 4040), (y, b, a, 4050)]);
    assert_eq!(mesh.health(a, from), [(600, false), (4045, true)]);

    let mut speaks = ring();
    speaks.push((30, Fault::Speak(b, y)));
    let (mesh, from) = play(ZONE, &speaks, &[x, y], 120);
    mesh.show("ring, then b's process speaks again at tick 30", from);
    assert_eq!(mesh.moves(from)[..2], first);
    assert_eq!(mesh.moves(from)[2..], [(x, a, b, 3000)]);
    assert_eq!(mesh.health(b, from), [(600, false), (3000, true)]);
    assert_eq!(mesh.health(a, from), [(600, false), (3005, true)]);
}

#[test]
fn an_owner_lost_beside_the_ring_leaves_its_shard_with_no_owner_for_the_run() {
    let (a, b, x, y) = RING;
    let watched = [x, y, 72, 13, 12, 42];
    let (mesh, from) = play(ZONE, &[(30, Fault::End(13))], &watched, 120);
    mesh.show("twin: host 13 ends at tick 30", from);
    let twin = [(12, 13, 12, 3040), (42, 13, 12, 3040), (72, 13, a, 3040)];
    assert_eq!(mesh.moves(from), twin);

    let mut lost = ring();
    lost.push((30, Fault::End(13)));
    let (mesh, from) = play(ZONE, &lost, &watched, RUN_TICKS);
    mesh.show("ring, then host 13 ends at tick 30", from);
    let first = [(13, a, 13, 640), (44, b, 16, 640)];
    assert_eq!(mesh.moves(from)[..2], first);
    assert_eq!(mesh.moves(from)[2..], twin[..2]);
    assert_eq!(mesh.lab.cell.shard(72).standby, Some(host(a)));
    assert_eq!(mesh.lab.cell.shard(13).standby, Some(host(a)));
    assert_eq!(mesh.rows(72), [(HELD.to_owned(), RUN_TICKS)]);
    assert_eq!(mesh.rows(13).last(), Some(&(HELD.to_owned(), 898)));
    assert_eq!(
        mesh.seen.overdue_ticks[&72] + mesh.seen.overdue_ticks[&13],
        0
    );
    assert_eq!(mesh.seen.able[&72].len(), 9);
}

#[test]
fn three_quiet_owner_processes_hold_under_the_brake_and_a_silent_owner_still_moves() {
    let quiet = [(14, 43), (15, 44), (16, 45)];
    let mut faults: Vec<(usize, Fault)> =
        quiet.map(|(n, shard)| (0, Fault::Hush(n, shard))).to_vec();
    faults.push((30, Fault::End(13)));
    let watched = [43, 44, 45, 72, 12, 42];
    let (mesh, from) = play(ZONE, &faults, &watched, RUN_TICKS);
    mesh.show(
        "three quiet processes in a chain, then host 13 ends at tick 30",
        from,
    );
    assert_eq!(mesh.moves(from), [(12, 13, 12, 3040), (42, 13, 12, 3040)]);
    for shard in [43, 44, 45, 72] {
        assert_eq!(
            mesh.rows(shard),
            [(HELD.to_owned(), RUN_TICKS)],
            "shard {shard}"
        );
    }
    for number in [14, 15, 16] {
        assert_eq!(mesh.health(number, from), [(600, false)], "host {number}");
    }
}

#[test]
fn three_hosts_lost_at_once_leave_every_other_host_suspecting_itself_for_the_run() {
    let owned = [2, 32, 62, 12, 42, 72, 22, 52];
    let two = [(0, Fault::End(3)), (0, Fault::End(13))];
    let (mesh, from) = play(ZONE, &two, &owned, 120);
    mesh.show("twin: two hosts end at once", from);
    let moves = mesh.moves(from);
    assert_eq!(moves.len(), 6);
    assert!(moves.iter().all(|moved| moved.3 == 40));
    assert_eq!(mesh.seen.repair_turns.len(), 0);

    let three = [(0, Fault::End(3)), (0, Fault::End(13)), (0, Fault::End(23))];
    let (mesh, from) = play(ZONE, &three, &owned, RUN_TICKS);
    mesh.show("three hosts end at once", from);
    assert_eq!(mesh.moves(from), []);
    assert_eq!(mesh.seen.repair_turns.len(), 27);
    assert!(mesh.seen.repair_turns.values().all(|turns| *turns == 8997));
    let suspect = "Protected, Some(SelfSuspect)".to_owned();
    for shard in owned {
        assert_eq!(
            mesh.rows(shard),
            [(HELD.to_owned(), 1), (suspect.clone(), 899)],
            "shard {shard}"
        );
        assert_eq!(mesh.seen.overdue_ticks[&shard], 0);
    }

    let partition: Vec<(usize, Fault)> = (1..=10).map(|n| (0, Fault::End(3 * n))).collect();
    let (mesh, from) = play(ZONE, &partition, &[], 120);
    mesh.show("one placement partition of ten hosts ends at once", from);
    assert_eq!(mesh.moves(from), []);
    assert_eq!(mesh.seen.repair_turns.len(), 20);

    for (gap, third) in [(1, 1240), (3, 1540)] {
        let apart = [
            (0, Fault::End(3)),
            (gap, Fault::End(13)),
            (2 * gap, Fault::End(23)),
        ];
        let (mesh, from) = play(ZONE, &apart, &owned, 300);
        mesh.show(&format!("three hosts end {gap} ticks apart"), from);
        let moves = mesh.moves(from);
        assert_eq!(moves.len(), 8);
        assert!(moves[..3].iter().all(|moved| moved.3 == 40));
        assert!(
            moves[3..6]
                .iter()
                .all(|moved| moved.3 == 100 * gap as u64 + 40)
        );
        assert_eq!(moves[6..], [(22, 23, 22, third), (52, 23, 24, third)]);
    }
}

impl Mesh {
    fn declaring(&self) -> std::collections::BTreeSet<Host> {
        let Some(after) = self.yields_after else {
            return Default::default();
        };
        let long = self.streak.iter().filter(|(_, streak)| **streak >= after);
        let stated = self.refusing.iter().copied();
        long.map(|(number, _)| *number)
            .chain(stated)
            .map(host)
            .collect()
    }
}

#[test]
fn a_prototype_rule_gives_a_standby_that_declares_for_three_reports_a_successor() {
    let (a, b, x, y) = RING;
    let first = [(13, a, 13, 640), (44, b, 16, 640)];
    let (mesh, from) = play_with(ZONE, &ring(), &[x, y], 120, Some(3));
    mesh.show("prototype: ring of two", from);
    assert_eq!(mesh.moves(from)[..2], first);
    assert_eq!(mesh.moves(from)[2..], [(x, a, 13, 1640), (y, b, 16, 1640)]);
    assert_eq!(mesh.health(a, from), [(600, false), (1645, true)]);
    assert_eq!(mesh.health(b, from), [(600, false), (1645, true)]);

    let mut lost = ring();
    lost.push((30, Fault::End(13)));
    let (mesh, from) = play_with(ZONE, &lost, &[x, y, 72], 120, Some(3));
    mesh.show("prototype: ring, then host 13 ends at tick 30", from);
    assert!(mesh.moves(from).contains(&(72, 13, 20, 3040)));

    let quiet = [(14, 43), (15, 44), (16, 45)];
    let mut faults: Vec<(usize, Fault)> =
        quiet.map(|(n, shard)| (0, Fault::Hush(n, shard))).to_vec();
    faults.push((30, Fault::End(13)));
    let (mesh, from) = play_with(ZONE, &faults, &[43, 44, 45, 72], RUN_TICKS, Some(3));
    mesh.show(
        "prototype: three quiet processes in a chain, then host 13 ends at tick 30",
        from,
    );
    let moves = [(12, 13, 12, 3040), (42, 13, 12, 3040), (72, 13, 24, 3040)];
    assert_eq!(mesh.moves(from), moves);
    for number in [14, 15, 16] {
        assert_eq!(mesh.health(number, from), [(600, false)], "host {number}");
    }
    assert_eq!(mesh.exposed(&[14, 15, 16]), Vec::<u32>::new());

    let one = [(0, Fault::Hush(a, x))];
    let (mesh, from) = play_with(ZONE, &one, &[x, y], 60, Some(3));
    mesh.show("prototype: one quiet process", from);
    assert_eq!(mesh.moves(from), [(13, a, 13, 640), (x, a, b, 640)]);
    assert_eq!(mesh.rows(y), [(HELD.to_owned(), 60)]);

    let (mesh, from) = play_with(ZONE, &ring(), &[x, y], 60, Some(1));
    mesh.show("prototype at one report: ring of two", from);
    assert_eq!(mesh.moves(from)[2..], [(x, a, 13, 1440), (y, b, 16, 1440)]);
    let (mesh, from) = play_with(ZONE, &one, &[x, y], 60, Some(1));
    mesh.show("prototype at one report: one quiet process", from);
    assert_eq!(mesh.moves(from), [(13, a, 13, 640), (x, a, b, 640)]);
    assert_eq!(mesh.lab.cell.shard(y).standby, Some(host(16)));
    assert_eq!(mesh.rows(y).len(), 5);
}

impl Drop for Mesh {
    fn drop(&mut self) {
        cures::DECLARING.take();
    }
}

#[test]
fn the_ring_holds_in_the_zone_of_48_shards_too() {
    let size = (30, 48);
    let (a, b, x, y) = Mesh::settled(size).rings_of_two()[0];
    println!("   ring: host {a} owns shard {x}, host {b} owns shard {y}");
    let faults = [(0, Fault::Hush(a, x)), (0, Fault::Hush(b, y))];
    let (mesh, from) = play(size, &faults, &[x, y], RUN_TICKS);
    mesh.show("ring of two quiet processes, 30 hosts and 48 shards", from);
    assert_eq!((a, b, x, y), (1, 2, 30, 1));
    assert_eq!(mesh.moves(from), [(31, 2, 3, 640)]);
    assert_eq!(mesh.seen.able[&x].len() + mesh.seen.able[&y].len(), 18);
    assert_eq!(mesh.health(a, from), [(600, false)]);
    assert_eq!(mesh.health(b, from), [(600, false)]);
    assert_eq!(mesh.rows(x), [(HELD.to_owned(), RUN_TICKS)]);
    assert_eq!(mesh.rows(y), [(HELD.to_owned(), RUN_TICKS)]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turned {
    Final(u64),
    Starting(u64),
    Recovering(u64),
}

const RUN_US: u64 = 2 * H;

fn turned(elapsed_us: u64) -> Option<Turned> {
    let (mut start, mut cycle) = (0, 0);
    loop {
        let backoff = (1u64 << cycle.min(3)) * H;
        return match elapsed_us {
            at if at == start => Some(Turned::Final(cycle)),
            at if at == start + backoff => Some(Turned::Starting(cycle + 1)),
            at if at == start + backoff + H => Some(Turned::Recovering(cycle + 1)),
            at if at < start + backoff + RUN_US => None,
            _ => {
                start += backoff + RUN_US;
                cycle += 1;
                continue;
            }
        };
    }
}

impl Mesh {
    fn holds(&self, now: u64) -> Vec<(u64, u32, Turned)> {
        let held = self.held.iter();
        let turns = held.filter_map(|(&(number, shard), &since)| {
            let record = &self.records[shard as usize - 1];
            let owns = record.owner == host(number) && !self.lab.dead.contains(&number);
            let turn = turned(now.checked_sub(since)?)?;
            owns.then_some((number, shard, turn))
        });
        turns.collect()
    }

    fn bump_held(&mut self, now: u64) -> bool {
        let recovering = |turn: &(u64, u32, Turned)| matches!(turn.2, Turned::Recovering(_));
        let due: Vec<u32> = (self.holds(now).iter().filter(|turn| recovering(turn)))
            .map(|turn| turn.1)
            .collect();
        if !self.bumps || due.is_empty() {
            return false;
        }
        let mut client = owner(self.lab.cell.store());
        for number in due {
            let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
            client.bump(&read.unwrap()).unwrap();
        }
        true
    }

    fn held_statuses(&self, number: u64, now: u64) -> Vec<Status> {
        let own = self.holds(now).into_iter().filter(|turn| turn.0 == number);
        let statuses = own.map(|(_, number, turn)| {
            let record = &self.records[number as usize - 1];
            let target = Target::of(record);
            let (cycle, phase) = match turn {
                Turned::Final(cycle) => (cycle, Phase::Held),
                Turned::Starting(cycle) => (cycle, Phase::Starting),
                Turned::Recovering(cycle) => (cycle, Phase::Recovering),
            };
            let incarnation = Incarnation::new(u64::from(number) + 1 + cycle).unwrap();
            let run = (number + cycle as u32, incarnation);
            let entry = VolumeEntry {
                role: Some(RecordedRole::Owner),
                tenure: held_tenure(target),
                phase: Some(Phase::Held),
                ended: Some(Ended::Held),
                metadata: Some(Metadata::Unloadable),
                load_refusal: Some(LoadRefusal::Unrestorable),
                load_cause: Some(LoadCause::Clock),
                served: Some(0),
                ..VolumeEntry::unobserved(record.active, record.shard)
            };
            assert!(entry.held_load());
            Status {
                target: Some(target),
                entry: (phase == Phase::Held).then_some(entry),
                ended: Some(Ended::Held),
                ..Status::idle(record.shard, record.active, run, phase)
            }
        });
        statuses.collect()
    }
}

fn restarted(elapsed_us: u64) -> Option<u64> {
    let (mut start, mut cycle) = (0, 0);
    while start < elapsed_us {
        start += H + (1u64 << cycle.min(3)) * H;
        cycle += 1;
    }
    (start == elapsed_us).then_some(cycle)
}

impl Mesh {
    fn run_of(&self, number: u64, shard: u32) -> (u32, Incarnation) {
        let later = self.later.get(&(number, shard)).copied().unwrap_or(0);
        (
            shard,
            Incarnation::new(u64::from(shard) + 1 + later).unwrap(),
        )
    }

    fn unopened_statuses(&self, number: u64, now: u64) -> Vec<Status> {
        let own = self.unopened.iter().filter(|((by, _), _)| *by == number);
        let statuses = own.filter_map(|(&(_, shard), &since)| {
            let record = &self.records[shard as usize - 1];
            let cycle = restarted(now.checked_sub(since)?)?;
            let later = self.later.get(&(number, shard)).copied().unwrap_or(0);
            let incarnation = Incarnation::new(u64::from(shard) + 2 + later + cycle).unwrap();
            let ended = match cycle {
                0 => Ended::Rerun,
                _ => Ended::Held,
            };
            let run = (shard + cycle as u32, incarnation);
            (record.owner == host(number)).then(|| Status {
                target: Some(Target::of(record)),
                ended: Some(ended),
                ..Status::idle(record.shard, record.active, run, Phase::Starting)
            })
        });
        statuses.collect()
    }
}

fn play_held(held: &[(u64, u32)], bumps: bool, watched: &[u32], ticks: usize) -> (Mesh, u64) {
    let mut mesh = Mesh::settled(ZONE);
    mesh.bumps = bumps;
    mesh.watched = watched.to_vec();
    let from = mesh.lab.cell.now_us;
    for &(number, shard) in held {
        mesh.hush(number, shard);
        mesh.held.insert((number, shard), from);
    }
    for tick in 0..ticks {
        mesh.round();
        if tick == 8 {
            for &number in watched {
                let able = mesh.able(number);
                mesh.seen.able.insert(number, able);
            }
        }
    }
    (mesh, from)
}

#[test]
fn two_owners_whose_recoveries_hold_on_hosts_that_stand_for_each_other_never_move() {
    let (a, b, x, y) = RING;
    let held_row = "Protected, Some(DeviceFailureHold)";
    for (bumps, taken, row, attempts) in [(false, 40, held_row, 1), (true, 100, HELD, 902)] {
        let (mesh, from) = play_held(&[(a, x)], bumps, &[x], 30);
        mesh.show(&format!("control: one held owner, bumps {bumps}"), from);
        assert_eq!(mesh.moves(from), [(13, a, 13, 40), (x, a, b, taken)]);
        assert_eq!(mesh.health(a, from), [(0, false), (taken + 5, true)]);

        let (mesh, from) = play_held(&[(a, x), (b, y)], bumps, &[x, y], RUN_TICKS);
        mesh.show(&format!("ring of two held owners, bumps {bumps}"), from);
        assert_eq!(mesh.moves(from), [(13, a, 13, 40), (44, b, 16, 40)]);
        assert_eq!(mesh.health(a, from), [(0, false)]);
        assert_eq!(mesh.health(b, from), [(0, false)]);
        assert_eq!(mesh.seen.unhealthy_reports[&a], RUN_TICKS);
        assert_eq!(mesh.seen.unhealthy_reports[&b], RUN_TICKS);
        assert_eq!(mesh.rows(x), [(row.to_owned(), RUN_TICKS)]);
        assert_eq!(mesh.rows(y), [(row.to_owned(), RUN_TICKS)]);
        assert_eq!(mesh.seen.overdue_ticks[&x] + mesh.seen.overdue_ticks[&y], 0);
        assert_eq!(mesh.seen.able[&x].len() + mesh.seen.able[&y].len(), 18);
        assert_eq!(mesh.lab.cell.shard(x).attempts, attempts);
        assert_eq!(mesh.seen.refused, Vec::<String>::new());
    }
}

fn whole(_: u64) -> u8 {
    0
}

fn lone(number: u64) -> u8 {
    u8::from(number == 13)
}

fn third(number: u64) -> u8 {
    u8::from(number.is_multiple_of(3))
}

fn halves(number: u64) -> u8 {
    u8::from(number > 15)
}

fn play_at(
    threshold: usize,
    side: fn(u64) -> u8,
    faults: &[(usize, Fault)],
    ticks: usize,
) -> (Mesh, u64) {
    set_threshold(Some(threshold));
    let mut mesh = Mesh::settled(ZONE);
    set_threshold(None);
    mesh.side = side;
    let from = mesh.lab.cell.now_us;
    for tick in 0..ticks {
        for (_, fault) in faults.iter().filter(|(at, _)| *at == tick) {
            mesh.apply(*fault);
        }
        mesh.round();
    }
    (mesh, from)
}

fn takers(mesh: &Mesh, from: u64) -> (usize, usize, u64) {
    let moves = mesh.moves(from);
    let cut = moves
        .iter()
        .filter(|moved| (mesh.side)(moved.2) != 0)
        .count();
    let last = moves.iter().map(|moved| moved.3).max().unwrap_or(0);
    (cut, moves.len() - cut, last)
}

#[test]
fn a_threshold_of_eleven_moves_the_shards_of_lost_hosts_and_a_cut_off_side_still_starts_none() {
    let three = [(0, Fault::End(3)), (0, Fault::End(13)), (0, Fault::End(23))];
    let spaced = [(0, Fault::End(3)), (1, Fault::End(13)), (2, Fault::End(23))];
    let partition: Vec<(usize, Fault)> = (1..=10).map(|n| (0, Fault::End(3 * n))).collect();
    let chain = [(14, 43), (15, 44), (16, 45)].map(|(n, shard)| (0, Fault::Hold(n, shard)));
    let ten: Vec<(usize, Fault)> = (1..=10)
        .map(|n| (0, Fault::Hold(3 * n, 3 * n as u32 - 1)))
        .collect();
    let at = |threshold, faults: &[(usize, Fault)]| {
        let (mesh, from) = play_at(threshold, whole, faults, 120);
        let suspecting = mesh.seen.repair_turns.len();
        (mesh.moves(from), suspecting)
    };
    let cut = |threshold, side| {
        let (mesh, from) = play_at(threshold, side, &[], 60);
        (takers(&mesh, from), mesh.seen.repair_turns.len())
    };
    let all_at = |moves: &[(u32, u64, u64, u64)], tenths| moves.iter().all(|m| m.3 == tenths);

    assert_eq!(at(3, &three), (vec![], 27));
    assert_eq!(
        at(3, &spaced).0[6..],
        [(22, 23, 22, 1240), (52, 23, 24, 1240)]
    );
    assert_eq!(at(3, &partition), (vec![], 20));
    assert_eq!(cut(3, lone), ((0, 3, 40), 1));
    assert_eq!(cut(3, third), ((0, 0, 0), 30));
    assert_eq!(cut(3, halves), ((0, 0, 0), 30));
    assert_eq!(at(3, &chain).0, []);
    assert_eq!(at(3, &ten).0, []);

    let (moves, suspecting) = at(11, &three);
    assert!(moves.len() == 8 && all_at(&moves, 40) && suspecting == 0);
    assert_eq!(
        at(11, &spaced).0[6..],
        [(22, 23, 22, 240), (52, 23, 24, 240)]
    );
    let (moves, suspecting) = at(11, &partition);
    assert!(moves.len() == 24 && all_at(&moves, 40) && suspecting == 0);
    assert_eq!(cut(11, lone), ((0, 3, 40), 1));
    assert_eq!(cut(11, third), ((0, 24, 40), 10));
    assert_eq!(cut(11, halves), ((0, 0, 0), 30));
    let moved = [
        (13, 14, 13, 40),
        (45, 16, 17, 40),
        (44, 15, 16, 50),
        (43, 14, 15, 60),
    ];
    assert_eq!(at(11, &chain).0, moved);
    let moves = at(11, &ten).0;
    assert!(moves.len() == 24 && all_at(&moves, 40));
}

mod agent_restart;
mod device_side;
mod health_forms;
mod shared_bit;
