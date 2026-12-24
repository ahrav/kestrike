//! Each run drives one zone with one host reporting an incorrect or stale value. It counts the shards without a
//! live, enrolled standby on each tick, and the census slots and attach requests that name that host.

use core::num::NonZeroU64;
use std::collections::BTreeMap;

use crate::failover::detect::tests::{bounds as watch_bounds, clock};
use crate::failover::records::{ERA, Host, MIN_ERA, ShardRecord, VolumeId};
use crate::failover::report::status::{Class, ZonePart};
use crate::failover::report::tests::unavailable_headroom;
use crate::failover::report::{
    BuildIdentity, Gauge, Headroom, HostState, Members, Phase, Reader, RecordedRole, ReportKey,
    VolumeEntry, Writer,
};
use crate::failover::sim::host;
use crate::failover::zone_loop::actuate::Outcome;
use crate::failover::zone_loop::config::ZoneConfig;
use crate::failover::zone_loop::plan::{Survey, cures};
use crate::failover::zone_loop::status::ShardState;
use crate::host::HostGate;
use crate::host::agent::tests::{boot_of, keys};
use crate::host::agent::{Agent, HostSample, Inputs, Synced};
use crate::host::link::Status;
use crate::host::link::tests::run;
use crate::net::ownership::ShardGeneration;
use crate::storage::store::Key;

use super::actuate::{Cell, census_of, owner, shard};
use super::config::{REPORT_PERIOD_US, config_of};
use super::directory::{host_key, instance};
use super::world::Event;

const SLOTS: u64 = 28;
const UNITS: u64 = 2;

fn gauges(attached: u64, recovering: u64) -> Headroom {
    Headroom {
        attachments: Gauge::known(attached, SLOTS),
        recovery: Gauge::known(recovering, UNITS),
        ..unavailable_headroom()
    }
}

fn tenure(cell: &Cell, number: u32) -> (Host, ShardGeneration, VolumeId) {
    let record = cell.shard(number);
    (record.owner, record.generation, record.active)
}

#[derive(Debug, Default)]
struct Figures {
    /// Per tick, the count of shards without a live, enrolled standby.
    bare: Vec<usize>,
    /// Per shard, the first tick from which it held a live, enrolled standby through the run's last tick.
    settled: BTreeMap<u32, usize>,
    /// Per shard, the ticks at which its census slot came to name the wrong host.
    drawn: BTreeMap<u32, Vec<usize>>,
    /// The most census slots that named the wrong host on one tick.
    held: usize,
    /// The most in-flight units a survey counted.
    inflight: usize,
    attaches: usize,
    /// The attach requests that named the wrong host's instance.
    attaches_wrong: usize,
    detaches: usize,
    /// Shard-ticks without a standby, keyed by the survey row's state and blocker.
    labels: BTreeMap<String, usize>,
    /// Shard-ticks whose survey row read overdue.
    overdue: usize,
}

impl Figures {
    fn last(&self) -> usize {
        self.settled.values().copied().max().unwrap_or(0)
    }

    fn wait_ticks(&self) -> usize {
        self.bare.iter().sum()
    }

    fn print(&self, name: &str, config: &ZoneConfig) {
        let target = (config.standby_target_us / config.tick_us) as f64;
        let times = |ticks: usize| ticks as f64 / target;
        println!("== {name}");
        println!(
            "  last shard settled at tick {} ({:.2} x standby_target_us); shard-ticks without a standby {}",
            self.last(),
            times(self.last()),
            self.wait_ticks()
        );
        let settled: Vec<String> = (self.settled.iter())
            .map(|(shard, tick)| format!("{shard}:{tick}"))
            .collect();
        println!("  settled (shard:tick) {}", settled.join(" "));
        let drawn: Vec<String> = (self.drawn.iter())
            .map(|(shard, ticks)| format!("{shard}:{ticks:?}"))
            .collect();
        println!(
            "  wrong host: most slots at once {}, draws (shard:ticks) {}",
            self.held,
            drawn.join(" ")
        );
        println!(
            "  calls: attach {} (wrong host's instance {}), detach {}; most in-flight units {}; overdue shard-ticks {}",
            self.attaches, self.attaches_wrong, self.detaches, self.inflight, self.overdue
        );
        for (label, count) in &self.labels {
            println!("  {count:>6} shard-ticks {label}");
        }
    }
}

struct Lab {
    cell: Cell,
    wrong: u64,
    /// The gauges the wrong host's report states in place of its true ones.
    told: Option<Headroom>,
    /// The wrong host's instance is at its attachment limit.
    full: bool,
    holds: bool,
    product: bool,
    turn: Option<Turn>,
    at: At,
    turned: Option<usize>,
    roles: BTreeMap<u64, (Vec<u32>, Vec<u32>)>,
    agents: Option<BTreeMap<u64, Agent>>,
    /// Each shard's owner, generation and active volume at the run's start.
    origin: Vec<(Host, ShardGeneration, VolumeId)>,
    /// The shards a named standby took over in `lose`.
    moved: Vec<u32>,
    deposed: Option<VolumeEntry>,
    /// The switches of `plan::cures` this run sets: `FOLLOWS` and `IDLE_FAILS`.
    cure: (bool, bool),
    leaves_out: bool,
    /// The state and blocker of each row of the last survey.
    rows: Vec<(u32, String)>,
    dead: Vec<u64>,
    figures: Figures,
    cursor: usize,
    slots: Vec<u32>,
    /// The recovery units each host has.
    units: u64,
    /// Each host's `busy` value supplies the round's recovery usage; `truth` caps it at `units`.
    busy: BTreeMap<u64, u64>,
    /// The owner's entry reads `Phase::Recovering` for these shards on this round.
    recovering: Vec<u32>,
    /// While true, `close` runs `ZoneLoop::tick` and keeps its status part and each row's class.
    parts: bool,
    part: Option<ZonePart>,
    classes: Vec<(u32, Class)>,
    syncs: bool,
    mute: Option<(u64, u32)>,
    missing: BTreeMap<u64, usize>,
    unwell: BTreeMap<u64, usize>,
    ailing: Vec<u64>,
    refusals: usize,
    starting: Vec<(u64, u32)>,
    quiet: Vec<(u64, u32)>,
    twist: Option<Twist>,
    stamp: Option<u64>,
    unsealed: Vec<String>,
}

type Twist = fn(&Lab, HostState, Vec<VolumeEntry>) -> (HostState, Vec<VolumeEntry>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    Hold,
    EraLow,
    EraHigh,
    Bump,
    BumpRoomLow,
    Frozen,
    Lost,
}

impl Lab {
    fn new(hosts: u64, shards: u32, wrong: u64) -> Self {
        Self::with_config(hosts, shards, wrong, config_of(shards as usize))
    }

    fn with_config(hosts: u64, shards: u32, wrong: u64, config: ZoneConfig) -> Self {
        let bounds = config.validate().unwrap();
        cures::reset();
        let cell = Cell::with(hosts, shards, true, bounds);
        let origin = (1..=shards).map(|number| tenure(&cell, number)).collect();
        Self {
            cell,
            wrong,
            told: None,
            full: false,
            holds: false,
            product: false,
            turn: None,
            at: At::Reserved,
            turned: None,
            roles: BTreeMap::new(),
            agents: None,
            origin,
            moved: Vec::new(),
            deposed: None,
            cure: (false, false),
            leaves_out: false,
            rows: Vec::new(),
            dead: Vec::new(),
            figures: Figures::default(),
            cursor: 0,
            slots: Vec::new(),
            units: UNITS,
            busy: BTreeMap::new(),
            recovering: Vec::new(),
            parts: false,
            part: None,
            classes: Vec::new(),
            syncs: false,
            mute: None,
            missing: BTreeMap::new(),
            unwell: BTreeMap::new(),
            ailing: Vec::new(),
            refusals: 0,
            starting: Vec::new(),
            quiet: Vec::new(),
            twist: None,
            stamp: None,
            unsealed: Vec::new(),
        }
    }

    fn config(&self) -> ZoneConfig {
        self.cell.bounds.config().clone()
    }

    fn fill(&mut self) {
        self.full = true;
        let world = &mut self.cell.fixture.world;
        world.faults.full.push(instance(self.wrong));
    }

    /// Host `number` samples the attachment count from the zone double, or the attachment limit for a full
    /// instance. Its recovery gauge uses `units` as the limit and caps the host's `busy` value at that limit. A
    /// missing `busy` entry counts as zero.
    fn truth(&self, number: u64) -> Headroom {
        let id = instance(number);
        let rows = self.cell.fixture.world.volumes.iter();
        let listed = rows
            .filter(|row| row.attachments.iter().any(|held| held == id.as_str()))
            .count() as u64;
        let attached = if self.full && number == self.wrong {
            SLOTS
        } else {
            listed
        };
        let busy = self.busy.get(&number).copied().unwrap_or(0);
        Headroom {
            recovery: Gauge::known(busy.min(self.units), self.units),
            ..gauges(attached, 0)
        }
    }

    fn round(&mut self) -> (Survey, Vec<Outcome>) {
        self.turn();
        self.ailing.clear();
        for number in 1..=self.cell.fixture.hosts {
            if self.cell.silent.contains(&number) {
                continue;
            }
            let stated = match self.told {
                Some(told) if number == self.wrong => told,
                _ => self.truth(number),
            };
            self.cell.fixture.headroom = stated;
            let entries = self.entries(number);
            if self.agents.is_some() {
                self.seal(number, stated, &entries);
                continue;
            }
            if let Some(twist) = self.twist.filter(|_| number == self.wrong) {
                let state = self.cell.fixture.state(number);
                let (state, entries) = twist(self, state, entries);
                let fixture = &mut self.cell.fixture;
                match fixture.sealed_as(number, &state, &entries, self.stamp) {
                    Ok(bytes) => drop(fixture.world.reports.insert(host(number), bytes)),
                    Err(error) => self.unsealed.push(format!("{error:?}")),
                }
                continue;
            }
            self.cell.fixture.publish(number, &entries);
        }
        self.close()
    }

    /// `close` runs one survey over `fixture.world.reports`, actuates the survey's plan, and counts the round.
    fn close(&mut self) -> (Survey, Vec<Outcome>) {
        cures::FOLLOWS.set(self.cure.0);
        cures::IDLE_FAILS.set(self.cure.1);
        cures::LEAVES_OUT.set(self.leaves_out);
        let directory = Ok(self.cell.fixture.directory());
        let now_us = self.cell.now_us;
        let survey = match self.parts {
            false => (self.cell.zone).survey(directory, &mut self.cell.fixture.world, now_us),
            true => {
                let tick = (self.cell.zone).tick(directory, &mut self.cell.fixture.world, now_us);
                let rows = tick.survey.status().shards.iter();
                self.classes = rows.map(|row| row.shard.get()).zip(tick.classes).collect();
                self.part = Some(tick.part);
                tick.survey
            }
        };
        let outcomes = self.cell.actuate(&survey);
        self.cell.after_actuate();
        self.count(&survey);
        (survey, outcomes)
    }

    fn covered(&self, number: u32) -> bool {
        let (record, volume) = (self.cell.shard(number), self.cell.volume(number));
        record.standby.is_some_and(|named| {
            !self.dead.contains(&named.get())
                && volume.live(named).is_some()
                && volume.enrolled(named).is_some()
        })
    }
}

impl Lab {
    fn count(&mut self, survey: &Survey) {
        let tick = self.figures.bare.len();
        let wrong: Host = host(self.wrong);
        let mut bare = 0;
        for number in 1..=self.cell.fixture.shards {
            if self.covered(number) {
                self.figures.settled.entry(number).or_insert(tick);
            } else {
                bare += 1;
                self.figures.settled.remove(&number);
            }
        }
        self.figures.bare.push(bare);
        let census = census_of(self.cell.store());
        let named: Vec<u32> = (census.iter())
            .flat_map(|census| census.entries())
            .filter(|(_, entry)| entry.host == wrong)
            .map(|(shard, _)| shard.get())
            .collect();
        for number in named.iter().filter(|number| !self.slots.contains(number)) {
            self.figures.drawn.entry(*number).or_default().push(tick);
        }
        let figures = &mut self.figures;
        figures.held = figures.held.max(named.len());
        self.slots = named;
        figures.inflight = figures.inflight.max(survey.plan().inflight);
        let log = self.cell.fixture.world.log.borrow();
        for event in &log[self.cursor..] {
            match event {
                Event::Attach(_, id) => {
                    figures.attaches += 1;
                    figures.attaches_wrong += usize::from(*id == instance(self.wrong));
                }
                Event::Detach(..) => figures.detaches += 1,
                _ => {}
            }
        }
        self.cursor = log.len();
        let rows = survey.status().shards.iter();
        self.rows = rows
            .map(|row| {
                (
                    row.shard.get(),
                    format!("{:?}, {:?}", row.state, row.blocker),
                )
            })
            .collect();
        for row in &survey.status().shards {
            figures.overdue += usize::from(row.overdue);
            let state = match row.state {
                ShardState::Protected => continue,
                ShardState::Enrolling { phase, host, .. } if host == wrong => {
                    format!("Enrolling {phase:?} on the wrong host")
                }
                ShardState::Enrolling { phase, .. } => {
                    format!("Enrolling {phase:?} on another host")
                }
                other => format!("{other:?}"),
            };
            let blocker = row.blocker.map_or("none".to_owned(), |b| format!("{b:?}"));
            let label = format!("{state}, blocker {blocker}");
            *figures.labels.entry(label).or_default() += 1;
        }
    }
}

/// The gauges of a host with every attachment slot and far more recovery units free than any host of the run has.
fn roomy() -> Headroom {
    Headroom {
        attachments: Gauge::known(0, SLOTS),
        recovery: Gauge::known(0, 1000),
        ..unavailable_headroom()
    }
}

impl Lab {
    /// Restarts the counts at the current tick.
    fn restart_counts(&mut self) {
        self.figures = Figures::default();
        self.cursor = self.cell.fixture.world.log.borrow().len();
        self.slots.clear();
    }

    /// The shards each host owns and the shards whose record names it standby.
    fn roles(&self) -> BTreeMap<u64, (Vec<u32>, Vec<u32>)> {
        let mut roles: BTreeMap<u64, (Vec<u32>, Vec<u32>)> = BTreeMap::new();
        for number in 1..=self.cell.fixture.shards {
            let record = self.cell.shard(number);
            roles.entry(record.owner.get()).or_default().0.push(number);
            if let Some(named) = record.standby {
                roles.entry(named.get()).or_default().1.push(number);
            }
        }
        roles
    }

    /// Host `lost` ends: its instance terminates, its reports stop, and the named standby of each shard it owns
    /// takes that shard over.
    fn lose(&mut self, lost: u64) {
        self.cell.lose(lost);
        self.dead.push(lost);
        for number in 1..=self.cell.fixture.shards {
            let record = self.cell.shard(number);
            if record.owner == host(lost) && record.standby.is_some() {
                super::actuate::take_over(&self.cell, number);
                self.moved.push(number);
            }
        }
    }
}

impl Lab {
    fn named(&self) -> Vec<u32> {
        let census = census_of(self.cell.store());
        let wrong = host(self.wrong);
        (census.iter())
            .flat_map(|census| census.entries())
            .filter(|(_, entry)| entry.host == wrong)
            .map(|(shard, _)| shard.get())
            .collect()
    }

    fn turn(&mut self) {
        let Some(turn) = self.turn else {
            return;
        };
        let named = self.named();
        if self.turned.is_some() || !self.due(&named) {
            return;
        }
        self.turned = Some(self.figures.bare.len());
        match turn {
            Turn::Hold => self.holds = true,
            Turn::EraLow => self.rebuild(MIN_ERA - 1),
            Turn::EraHigh => self.rebuild(u32::MAX),
            Turn::Lost => {
                self.cell.lose(self.wrong);
                self.dead.push(self.wrong);
            }
            Turn::Bump | Turn::BumpRoomLow => {
                let mut client = owner(self.cell.store());
                for number in named {
                    let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
                    client.bump(&read.unwrap()).unwrap();
                }
                if turn == Turn::BumpRoomLow {
                    self.told = Some(gauges(SLOTS, UNITS));
                }
            }
            Turn::Frozen => self.cell.silent.push(self.wrong),
        }
    }

    fn entries(&self, number: u64) -> Vec<VolumeEntry> {
        let own = host(number);
        let held = match self.holds && number == self.wrong {
            true => self.named(),
            false => Vec::new(),
        };
        let mut entries = Vec::new();
        for number in 1..=self.cell.fixture.shards {
            let (record, volume) = (self.cell.shard(number), self.cell.volume(number));
            let generation = record.generation.get();
            let mut entry = super::observe::entry("vol-0a", number, generation, record.attempts);
            entry.volume = record.active;
            if held.contains(&number) {
                entry.tenure = None;
                entry.role = Some(RecordedRole::Unrecorded);
                entry.phase = Some(Phase::Held);
            } else if (self.product || self.agents.is_some()) && record.owner == own {
                entry.phase = Some(match self.recovering.contains(&number) {
                    true => Phase::Recovering,
                    false => Phase::Serving,
                });
            } else if (self.product || self.agents.is_some()) && volume.live(own).is_some() {
                entry.tenure = None;
                entry.role = Some(match volume.enrolled(own) {
                    Some(_) => RecordedRole::Standby,
                    None => RecordedRole::Unrecorded,
                });
                entry.phase = Some(Phase::Standby);
            } else {
                continue;
            }
            entries.push(entry);
        }
        if let Some(held) = self.deposed.filter(|_| number == self.wrong) {
            entries.retain(|entry| entry.shard != held.shard);
            entries.push(held);
        }
        if let Some((_, muted)) = self.mute.filter(|(host, _)| *host == number) {
            entries.retain(|entry| entry.shard.get() != muted);
        }
        entries.retain(|entry| !self.quiet.contains(&(number, entry.shard.get())));
        entries
    }
}

impl Figures {
    fn line(&self, shards: u32) -> String {
        format!(
            "last settled {}, never settled {}, shard-ticks bare {}, most slots {}, drawn {}, attach calls {} ({} wrong)",
            self.last(),
            shards as usize - self.settled.len(),
            self.wait_ticks(),
            self.held,
            self.drawn.len(),
            self.attaches,
            self.attaches_wrong
        )
    }
}

fn agent_of(number: u64, hosts: u64, era: u32) -> Agent {
    let own = host(number);
    let peers: Vec<Host> = (1..=hosts).filter(|n| *n != number).map(host).collect();
    let period = NonZeroU64::new(REPORT_PERIOD_US).unwrap();
    let writer = Writer::new(own, &host_key(number), period).unwrap();
    let digest = Some([0xB1; 32]);
    let build = BuildIdentity { era, digest };
    let bounds = match hosts > 12 {
        true => own_word::bounds(),
        false => watch_bounds(),
    };
    let agent = Agent::new(
        &HostGate::qualified(),
        (own, boot_of(own), 500),
        bounds,
        keys(own, &peers),
        (writer, build),
    );
    agent.unwrap()
}

impl Lab {
    /// Every host's report comes from an `Agent` of its own, sealed in `Agent::turn` over the statuses of the host's
    /// processes and the host's gauge sample.
    fn with_agents(mut self) -> Self {
        let hosts = self.cell.fixture.hosts;
        let agents = (1..=hosts).map(|number| (number, agent_of(number, hosts, ERA)));
        self.agents = Some(agents.collect());
        self
    }

    fn rebuild(&mut self, era: u32) {
        let hosts = self.cell.fixture.hosts;
        self.cell.fixture.eras.insert(self.wrong, era);
        if let Some(agents) = &mut self.agents {
            agents.insert(self.wrong, agent_of(self.wrong, hosts, era));
        }
    }

    fn seal(&mut self, number: u64, stated: Headroom, entries: &[VolumeEntry]) {
        let mut statuses: Vec<Status> = (entries.iter())
            .map(|entry| Status {
                tenure: entry.tenure,
                entry: Some(*entry),
                ended: entry.ended,
                ..Status::idle(
                    entry.shard,
                    entry.volume,
                    run(entry.shard.get()),
                    entry.phase.unwrap(),
                )
            })
            .collect();
        let (begun, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.starting)
            .into_iter()
            .partition(|(host, _)| *host == number);
        self.starting = later;
        for (_, begun) in begun {
            let active = self.cell.shard(begun).active;
            let starting = Status::idle(shard(begun), active, run(begun), Phase::Starting);
            statuses.push(starting);
        }
        let known = Gauge::known(1, 4);
        let headroom = Headroom {
            ram: known,
            cpu_load: known,
            iops: known,
            bandwidth: known,
            workers: known,
            ..stated
        };
        let now_us = self.cell.now_us;
        let shards = 1..=self.cell.fixture.shards;
        let records: Vec<ShardRecord> = shards.map(|shard| self.cell.shard(shard)).collect();
        let listing = self.cell.fixture.listing.as_ref();
        let placed = listing.into_iter().flat_map(|listing| listing.hosts.iter());
        let placement: Vec<_> = placed
            .map(|entry| (entry.host, entry.placement.partition))
            .collect();
        let sync = Synced {
            records: &records,
            placement: &placement,
        };
        let inputs = Inputs {
            statuses: &statuses,
            sync: self.syncs.then_some(sync),
            clock: clock(now_us),
            wall_us: now_us,
            host: HostSample {
                headroom,
                recovery_io: known,
            },
            ..Inputs::NONE
        };
        let agent = self.agents.as_mut().unwrap().get_mut(&number).unwrap();
        let out = agent.turn(now_us, inputs);
        self.refusals += out.refused.len();
        let report = out.report.expect("the agent seals a report each period");
        let key = |_| Some(ReportKey::derive(&host_key(number)));
        let read = Reader::default().accept(&report, key).unwrap();
        assert_eq!(read.entries.len(), entries.len(), "host {number}");
        if read
            .host
            .health
            .is_some_and(|health| format!("{health:?}") == "Unhealthy")
        {
            *self.unwell.entry(number).or_default() += 1;
            self.ailing.push(number);
        }
        if matches!(read.host.producer_missing, Members::Known { used, .. } if used > 0) {
            *self.missing.entry(number).or_default() += 1;
        }
        self.cell.fixture.world.reports.insert(host(number), report);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Maker {
    /// The fixture's writer seals each report, with no entry but the wrong host's.
    Fixture,
    /// `Agent::turn` seals each report.
    Agent,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Reserved,
    Recorded,
    Attached,
    Enrolled,
}

impl Lab {
    /// Whether a shard whose census slot names the wrong host has reached the phase `self.at` on that host.
    fn due(&self, named: &[u32]) -> bool {
        let own = host(self.wrong);
        let id = instance(self.wrong);
        named.iter().any(|&number| match self.at {
            At::Reserved => true,
            At::Recorded => self.cell.volume(number).live(own).is_some(),
            At::Attached => (self.cell.listed(number).iter()).any(|held| held == id.as_str()),
            At::Enrolled => self.cell.volume(number).enrolled(own).is_some(),
        })
    }
}

/// The ticks of each run: 15 times `standby_target_us`, 10 times `attach_stuck_us` and `debt_max_us`, and 30
/// times `enroll_stuck_us`, at the default configuration.
const RUN: usize = 900;
const MAKERS: [Maker; 2] = [Maker::Fixture, Maker::Agent];

/// A zone in which every shard needs its first standby at once and every host has room.
fn zone((hosts, shards): (u64, u32), wrong: u64, maker: Maker) -> Lab {
    let lab = Lab::new(hosts, shards, wrong);
    match maker {
        Maker::Fixture => lab,
        Maker::Agent => lab.with_agents(),
    }
}

impl Lab {
    fn run(mut self, ticks: usize) -> Self {
        for _ in 0..ticks {
            self.round();
        }
        self
    }

    fn turning(mut self, turn: Turn, at: At) -> Self {
        (self.turn, self.at) = (Some(turn), at);
        self
    }

    /// The shards that hold no live, enrolled standby at the run's last tick.
    fn never(&self) -> Vec<u32> {
        let shards = 1..=self.cell.fixture.shards;
        shards
            .filter(|number| !self.figures.settled.contains_key(number))
            .collect()
    }

    /// The shard-ticks whose label holds `part`.
    fn labelled(&self, part: &str) -> usize {
        let labels = self.figures.labels.iter();
        labels
            .filter(|(label, _)| label.contains(part))
            .map(|(_, count)| count)
            .sum()
    }

    fn show(&self, name: &str) {
        self.figures.print(name, &self.config());
        println!(
            "  turned at tick {:?}; never settled {:?}",
            self.turned,
            self.never()
        );
        let world = &self.cell.fixture.world;
        assert!(self.cell.breaks.is_empty() && world.breaks.is_empty());
        for number in (1..=self.cell.fixture.shards).filter(|number| !self.moved.contains(number)) {
            let kept = self.origin[number as usize - 1];
            assert_eq!(tenure(&self.cell, number), kept, "shard {number}");
        }
    }
}

/// A settled zone that loses host `lost`. Through the bring-up the wrong host, whose instance is at its attachment
/// limit, reports its true gauges and takes no role. From the loss on its report states `told`, or the true gauges
/// for `None`.
fn settled_loss(
    size: (u64, u32),
    (wrong, lost): (u64, u64),
    told: Option<Headroom>,
    maker: Maker,
) -> Lab {
    let mut lab = zone(size, wrong, maker);
    lab.fill();
    lab = lab.run(200);
    assert_eq!(lab.figures.bare.last(), Some(&0), "the bring-up settles");
    lab.roles = lab.roles();
    lab.lose(lost);
    lab.told = told;
    lab.restart_counts();
    lab.run(RUN)
}

fn once(lab: &Lab) -> bool {
    lab.figures.drawn.values().all(|ticks| ticks.len() == 1)
}

#[test]
fn a_host_that_reports_room_it_lacks_keeps_each_draw_to_the_stuck_bound_and_no_shard_returns() {
    for maker in MAKERS {
        let full = |told: Option<Headroom>| {
            let mut lab = zone((6, 3), 5, maker);
            lab.fill();
            lab.told = told;
            lab.run(RUN)
        };
        let (wrong, truth) = (full(Some(roomy())), full(None));
        wrong.show(&format!(
            "room too high, bring-up of 6 hosts and 3 shards, wrong host 5, {maker:?}"
        ));
        truth.show("twin: the true gauges");
        assert!(truth.never().is_empty() && truth.figures.drawn.is_empty());
        assert!(wrong.never().is_empty() && once(&wrong));
        let (held, free) = (wrong.figures.settled[&3], truth.figures.settled[&3]);
        assert!(free <= 10 && (120..=180).contains(&held), "{free} {held}");

        let wrong = settled_loss((12, 36), (7, 1), Some(roomy()), maker);
        let truth = settled_loss((12, 36), (7, 1), None, maker);
        println!(
            "  roles at the loss (host: owned / standby of): {:?}",
            wrong.roles
        );
        wrong.show(&format!(
            "room too high, 12 hosts and 36 shards lose host 1, wrong host 7, {maker:?}"
        ));
        truth.show("twin: the true gauges");
        assert!(truth.never().is_empty() && truth.figures.drawn.is_empty());
        assert!(truth.figures.last() <= 10);
        assert!(wrong.never().is_empty() && once(&wrong));
        assert_eq!(wrong.figures.held, 4);
        assert!((240..=300).contains(&wrong.figures.last()));
    }
}

#[test]
fn a_slot_host_that_reports_a_device_hold_keeps_each_slot_and_its_unit_to_the_end_of_the_run() {
    for maker in MAKERS {
        for (size, bare, behind) in [((6, 3), 1, 0), ((6, 24), 10, 6), ((30, 24), 1, 0)] {
            let hold = zone(size, 1, maker)
                .turning(Turn::Hold, At::Reserved)
                .run(RUN);
            let truth = zone(size, 1, maker).run(RUN);
            let lost = zone(size, 1, maker)
                .turning(Turn::Lost, At::Reserved)
                .run(RUN);
            hold.show(&format!(
                "a hold on each reserved slot, size {size:?}, wrong host 1, {maker:?}"
            ));
            truth.show("twin: no hold");
            lost.show("control: the wrong host's instance ends at the same tick");
            assert!(truth.never().is_empty() && lost.never().is_empty());
            assert!(lost.figures.last() <= 80, "another host serves every shard");
            let never = hold.never();
            let undrawn = |number: &&u32| !hold.figures.drawn.contains_key(number);
            assert_eq!(
                (never.len(), never.iter().filter(undrawn).count()),
                (bare, behind)
            );
            let named = "Enrolling Reserved on the wrong host, blocker DeviceFailureHold";
            assert!(hold.labelled(named) >= RUN - 10);
        }
    }
}

/// The hold in each phase of the slot's enrollment, in a zone of 6 hosts and 3 shards.
#[test]
fn the_hold_keeps_a_recorded_and_an_enrolled_slot_and_an_attached_one_moves_at_the_enroll_bound() {
    for maker in MAKERS {
        let size = (6, 3);
        for at in [At::Recorded, At::Enrolled] {
            let hold = zone(size, 1, maker).turning(Turn::Hold, at).run(RUN);
            hold.show(&format!("a hold from the {at:?} phase, {maker:?}"));
            assert_eq!(hold.never(), [1]);
            assert!(hold.labelled("blocker DeviceFailureHold") >= RUN - 10);
            let names_host = hold.labelled("on the wrong host, blocker DeviceFailureHold") > 0;
            assert_eq!(
                names_host,
                maker == Maker::Agent,
                "the row names the slot's host"
            );
        }
        let waiting = |turn: Option<Turn>| {
            let mut lab = zone(size, 1, maker);
            lab.cell.unenrolled.push(1);
            (lab.turn, lab.at) = (turn, At::Attached);
            lab.run(RUN)
        };
        let (hold, plain) = (waiting(Some(Turn::Hold)), waiting(None));
        hold.show(&format!(
            "a hold from the Attached phase on a host that enrolls no pair, {maker:?}"
        ));
        plain.show("twin: no hold, and the host enrolls no pair");
        assert!(hold.never().is_empty() && plain.never().is_empty());
        assert!(hold.figures.last() <= plain.figures.last() + 1 && plain.figures.last() <= 45);
    }
}

#[test]
fn an_era_below_the_floor_keeps_a_reserved_slot_and_a_higher_era_is_stored_in_the_attach_entry() {
    for maker in MAKERS {
        for size in [(6, 3), (30, 24)] {
            let low = zone(size, 1, maker)
                .turning(Turn::EraLow, At::Reserved)
                .run(RUN);
            let later = zone(size, 1, maker)
                .turning(Turn::EraLow, At::Recorded)
                .run(RUN);
            let high = zone(size, 1, maker)
                .turning(Turn::EraHigh, At::Reserved)
                .run(RUN);
            let truth = zone(size, 1, maker).run(RUN);
            low.show(&format!(
                "an era below MIN_ERA from the Reserved phase, size {size:?}, {maker:?}"
            ));
            later.show("the same era from the Recorded phase");
            high.show("the highest era from the Reserved phase");
            truth.show("twin: the build's era");
            assert_eq!(low.never(), [1]);
            let named = "Enrolling Reserved on the wrong host, blocker NoEligibleHost";
            assert!(low.labelled(named) >= RUN - 10);
            assert!(later.never().is_empty() && high.never().is_empty());
            assert_eq!(later.figures.last(), truth.figures.last());
            assert_eq!(high.figures.last(), truth.figures.last());
            let stored = |lab: &Lab| {
                let volume = lab.cell.volume(1);
                let own = volume.events.iter().find(|event| event.host == host(1));
                own.map(|event| event.era)
            };
            assert_eq!((stored(&high), stored(&truth)), (Some(u32::MAX), Some(ERA)));
        }
    }
}

#[test]
fn gauges_with_no_room_keep_a_slot_that_an_owner_bump_left_at_an_earlier_target() {
    for maker in MAKERS {
        for size in [(6, 3), (30, 24)] {
            for (at, ends) in [
                (At::Reserved, false),
                (At::Recorded, true),
                (At::Enrolled, false),
            ] {
                let low = zone(size, 1, maker).turning(Turn::BumpRoomLow, at).run(RUN);
                let truth = zone(size, 1, maker).turning(Turn::Bump, at).run(RUN);
                low.show(&format!(
                    "a bump and no room from the {at:?} phase, size {size:?}, {maker:?}"
                ));
                truth.show("twin: the bump and the true gauges");
                assert!(truth.never().is_empty());
                assert_eq!(low.never().is_empty(), ends);
                let headroom = low.labelled("NoCandidate, blocker Headroom");
                match ends {
                    true => assert!((80..=100).contains(&headroom), "{headroom}"),
                    false => assert!(headroom >= RUN - 10, "{headroom}"),
                }
            }
        }
    }
}

#[test]
fn a_report_that_froze_behind_its_reservation_leaves_its_slot_unconfirmed() {
    for maker in MAKERS {
        for size in [(6, 3), (6, 24), (30, 24)] {
            let frozen = zone(size, 1, maker)
                .turning(Turn::Frozen, At::Reserved)
                .run(RUN);
            frozen.show(&format!(
                "the last report at the Reserved phase, size {size:?}, {maker:?}"
            ));
            assert!(frozen.labelled("blocker LossUnconfirmed") >= RUN - 20);
        }
    }
}

/// A settled zone of 6 hosts and 3 shards in which shard 1's owner, host 2, holds on a device fault and shard 1's
/// named standby takes the shard over. Host 2 keeps the hold in each later report, or with `lost` its instance ends
/// and the report with the hold is its last.
fn deposed(maker: Maker, lost: bool) -> Lab {
    let mut lab = zone((6, 3), 2, maker).run(100);
    assert_eq!(lab.figures.bare.last(), Some(&0), "the bring-up settles");
    let record = lab.cell.shard(1);
    assert_eq!(record.owner, host(2));
    let generation = record.generation.get();
    let mut held = super::observe::entry("vol-0a", 1, generation, record.attempts);
    held.volume = record.active;
    held.phase = Some(Phase::Held);
    lab.deposed = Some(held);
    lab.round();
    super::actuate::take_over(&lab.cell, 1);
    lab.moved.push(1);
    if lost {
        lab.cell.lose(2);
        lab.dead.push(2);
    }
    lab.restart_counts();
    lab.run(RUN)
}

#[test]
fn a_deposed_owner_s_hold_stops_a_reservation_while_the_new_owner_s_entry_is_absent() {
    use Maker::{Agent, Fixture};
    let cases = [
        (Fixture, false, false),
        (Fixture, true, true),
        (Agent, false, true),
        (Agent, true, true),
    ];
    for (maker, lost, settles) in cases {
        let lab = deposed(maker, lost);
        lab.show(&format!(
            "a deposed owner's hold, its instance ended: {lost}, {maker:?}"
        ));
        assert_eq!(lab.never().is_empty(), settles);
        let guarded = lab.labelled("NoCandidate, blocker DeviceFailureHold");
        println!("  shard-ticks under the guard: {guarded}");
        let range = match (maker, lost) {
            (Fixture, false) => RUN..=RUN,
            (Fixture, true) => 1..=10,
            (Agent, _) => 0..=0,
        };
        assert!(range.contains(&guarded), "{guarded}");
    }
}

/// `plan::cures` holds two test-only rules: a slot holds an in-flight unit only while the plan gives it a step or an
/// attach request of its entry is out (`FOLLOWS`), and a slot that has taken no step for `attach_stuck_us` counts as
/// failed for its host (`IDLE_FAILS`). Each row below is the count of shards that never settle under one setting of
/// the two switches.
#[test]
fn two_prototype_rules_for_a_slot_that_takes_no_step() {
    let cures = [(false, false), (true, false), (false, true), (true, true)];
    let expected = |hosts: u64, cure: (bool, bool), turn: Turn| match (cure, turn, hosts) {
        ((false, false), Turn::Hold, 6) => 10,
        ((true, false), Turn::Hold, 6) => 4,
        ((true, true), Turn::Hold, 6) => 1,
        ((_, true), _, _) => 0,
        _ => 1,
    };
    for maker in MAKERS {
        for size in [(6, 24), (30, 24)] {
            for cure in cures {
                for turn in [Turn::Hold, Turn::EraLow, Turn::BumpRoomLow] {
                    let mut lab = zone(size, 1, maker).turning(turn, At::Reserved);
                    lab.cure = cure;
                    let lab = lab.run(RUN);
                    let line = lab.figures.line(size.1);
                    println!("== rules {cure:?}, {turn:?}, size {size:?}, {maker:?}: {line}");
                    let never = lab.never();
                    let rows = lab.rows.iter().filter(|(number, _)| never.contains(number));
                    let rows: Vec<_> = rows.collect();
                    println!("   never {never:?}; last rows {rows:?}");
                    println!("   drawn {:?}", lab.figures.drawn);
                    assert_eq!(never.len(), expected(size.0, cure, turn));
                }
            }
        }
    }
}

mod at_scale;
mod own_word;
mod replace_road;
mod report_ends;
