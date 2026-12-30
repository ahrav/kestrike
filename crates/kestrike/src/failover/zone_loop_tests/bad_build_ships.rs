use super::*;
use crate::failover::rollout::Action;
use crate::failover::zone_loop::deploy::Predecessor;
use crate::failover::zone_loop::status::ShardState;

const THIRD: [u8; 32] = [0x33; 32];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fail {
    None,
    Nth(usize),
    Each(usize),
    FirstHost,
    Host(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Person {
    Waits,
    Takeovers,
    Ten,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Regain {
    Reopen,
    Record,
    Log,
    Unreleased,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    Admitted,
    Released(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Stale,
    Parked,
    Blind,
    Absent,
    Unnamed,
    TakenOwn,
    TakenBeside,
    OwnUnhealthy,
    StandbyHealthy,
    ReportsTarget,
    ReportsThird,
    CapBelow,
    SlotPast,
    CapBelowBeside,
}

#[derive(Debug, Clone, Copy)]
struct Spec {
    case: Case,
    play_b: bool,
    orders: &'static [[u16; 2]],
    fail: Fail,
    person: Person,
    lose: Option<(usize, When, Regain)>,
    change: Option<(usize, usize, Change)>,
    ahead: Option<Change>,
    ends: bool,
    agents_back: bool,
    mute: Option<(usize, u64, u32)>,
    h: bool,
    f: bool,
    f2: bool,
    prove: bool,
    by_hand: Option<usize>,
    ticks: usize,
    not_before: Option<usize>,
    patience: usize,
    hangs: bool,
    kill: Option<usize>,
    wakes: bool,
    wakes_at: Option<usize>,
    stalls: bool,
    back: Option<(usize, bool)>,
    back_beside: Option<(usize, bool)>,
    lands: Option<(usize, bool)>,
    lands_by_hand: bool,
    take: Option<usize>,
    act: Option<usize>,
    road_from: usize,
    abandon_first: bool,
    fix: bool,
    window: Option<(usize, usize)>,
    dark_s: u64,
    lands_rel: Option<(i64, bool)>,
    back_from: usize,
    lose_standby: Option<usize>,
    log_forward: bool,
    exit_hangs: u8,
    quiet_behind_loss: bool,
    nominate: Option<(i64, usize, bool)>,
    lose_volume: Option<usize>,
    plain_second: bool,
}

thread_local! {
    static FIX: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const FORWARD: &[[u16; 2]] = &[[1, 0]];
const OTHER: &[[u16; 2]] = &[[0, 1]];
const FORWARD_THEN_OTHER: &[[u16; 2]] = &[[1, 0], [0, 1]];
const OTHER_THEN_FORWARD: &[[u16; 2]] = &[[0, 1], [1, 0]];
const NOBODY: &[[u16; 2]] = &[];

fn spec(case: Case, play_b: bool) -> Spec {
    Spec {
        case,
        play_b,
        orders: FORWARD,
        fail: Fail::None,
        person: Person::Takeovers,
        lose: None,
        change: None,
        ahead: None,
        ends: false,
        agents_back: false,
        mute: None,
        h: false,
        f: false,
        f2: false,
        prove: false,
        by_hand: None,
        ticks: BACK,
        not_before: None,
        patience: usize::MAX,
        hangs: false,
        kill: None,
        wakes: false,
        wakes_at: None,
        stalls: false,
        back: None,
        back_beside: None,
        lands: None,
        lands_by_hand: true,
        take: None,
        act: None,
        road_from: 0,
        abandon_first: false,
        fix: false,
        window: None,
        dark_s: 0,
        lands_rel: None,
        back_from: 2,
        lose_standby: None,
        log_forward: false,
        exit_hangs: 0,
        quiet_behind_loss: false,
        nominate: None,
        lose_volume: None,
        plain_second: false,
    }
}

#[derive(Debug, Clone, Copy)]
struct Admit {
    at: usize,
    host: u64,
    shard: u32,
    left: bool,
    sick_row: bool,
    behind_loss: bool,
}

#[derive(Debug, Default)]
struct Went {
    admits: Vec<Admit>,
    hosts: Vec<u64>,
    halts: Vec<(usize, Reason)>,
    resumes: usize,
    done_at: Option<usize>,
    colors_done: usize,
    said: Vec<String>,
    log: Vec<Action>,
    out: Vec<usize>,
    lost_at: Option<usize>,
    changed_at: Option<(usize, u64, u32)>,
    failed: Vec<(usize, u64, u32)>,
    withheld: Option<(usize, Reason)>,
    withheld_ticks: usize,
    withheld_end: Vec<String>,
    sent_back: Vec<(usize, u64)>,
    early: BTreeMap<u64, (usize, usize, String)>,
    reasons: BTreeMap<(u64, u32), Reason>,
    pairs: [usize; 5],
    pairs_first: [Option<usize>; 5],
    bare_ticks: usize,
    bare_most: usize,
    ticks: Vec<String>,
    back_at: Option<usize>,
    alarm_first: Option<usize>,
    alarm_ticks: usize,
    leaks: Vec<String>,
    beside_first: Option<usize>,
    ahead: Option<(usize, usize, usize)>,
    landed: BTreeSet<u32>,
    abandoned_most: usize,
    fenced_forward: (u64, u64),
    began_at: u64,
}

fn reporting(day: &Day) -> BTreeSet<u64> {
    let digests = day.cell.fixture.digests.iter();
    let on = digests.filter(|(_, digest)| **digest == NEW);
    on.map(|(number, _)| *number).collect()
}

fn roll_back(day: &mut Day, id: u64, colors: &[u16], color: u16) {
    let fix = FIX.get();
    let target = if fix { THIRD } else { OLD };
    let mut release = Release {
        id,
        target,
        ..release(colors)
    };
    if fix {
        release.formats.push((THIRD, FormatSet::current()));
    }
    let until_us = day.cell.now_us.saturating_add(LIFE_US);
    let color = Color(color);
    day.pending = Some((release.clone(), color));
    let authorization = Authorization {
        wave: Wave { zone: ZONE, color },
        target,
        until_us,
    };
    let order = Order::of(PHASE_S, 0);
    let command = match fix {
        true => Command::Start {
            release,
            authorization,
            order,
        },
        false => Command::Rollback {
            release,
            authorization,
            order,
        },
    };
    let command = at(day.order(), command);
    day.cell.zone.phased(command).unwrap();
}

fn resume(day: &mut Day) {
    let order = day.order();
    day.cell.zone.phased(Command::Resume { order }).unwrap();
}

fn sick_rows(day: &Day, number: u64) -> usize {
    let records = day.records();
    let owned = records.iter().filter(|record| record.owner == host(number));
    ROWS.with(|rows| {
        let rows = rows.borrow();
        let sick = |record: &&ShardRecord| {
            rows.get(&record.shard.get()) == Some(&ShardState::StandbyUnhealthy)
        };
        owned.filter(sick).count()
    })
}

fn lose_gate(day: &mut Day, how: Regain, log: &[Action], cap: u32) -> String {
    let handed = day.cell.zone.handover();
    let unreleased = day.cell.zone.unreleased().unwrap_or_default();
    let flying = unreleased.len();
    let held = handed.is_some();
    let bounds = Bounds::new(cap, 1, WINDOW_US, PROGRESS_US, 300 * S, 30 * S, 0, LIFE_US);
    let deadline = NonZeroU32::new(20_000_000).unwrap();
    let gate = StandbyGate::qualified();
    let now_us = day.cell.now_us;
    let later = PHASE_S + 100;
    if how == Regain::Reopen {
        let read = Predecessor::Read;
        let opened = (day.cell.zone).open_deploy(&gate, bounds.unwrap(), deadline, later, read);
        let rebuilt = (day.cell.zone).rebuild_deploy(log.to_vec(), Vec::new(), handed, now_us);
        return format!(
            "reopened={opened:?} record_held={held} log_rows={} unreleased_at_loss={flying} rebuilt={rebuilt:?}",
            log.len()
        );
    }
    day.cell.bounds = day.cell.bounds.clone().served();
    day.cell.restart();
    let unread = Predecessor::Unread;
    let opened = (day.cell.zone).open_deploy(&gate, bounds.unwrap(), deadline, later, unread);
    let rebuilt = match how {
        Regain::Log => (day.cell.zone).rebuild_deploy(log.to_vec(), Vec::new(), None, now_us),
        Regain::Unreleased => (day.cell.zone).rebuild_deploy(unreleased, Vec::new(), None, now_us),
        _ => (day.cell.zone).rebuild_deploy(log.to_vec(), Vec::new(), handed, now_us),
    };
    format!(
        "opened={opened:?} record_held={held} log_rows={} unreleased_at_loss={flying} rebuilt={rebuilt:?}",
        log.len()
    )
}

fn force_take(day: &mut Day, number: u32) -> bool {
    let record = day.cell.shard(number);
    let Some(successor) = record.standby.filter(|named| *named != record.owner) else {
        return false;
    };
    let mut client = owner_client(day.cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
    let read = read.unwrap();
    let took = client.take_over(&read, Target::of(read.value()), successor);
    if took.is_err() {
        return false;
    }
    day.taken += 1;
    let now_us = day.cell.now_us;
    let attempts = day.cell.shard(number).attempts;
    let rises = day.rises.entry(number).or_default();
    rises.push((now_us, attempts));
    day.dark.insert(number);
    let process = day.processes.get_mut(&number).unwrap();
    process.kind = RecoveryKind::Takeover;
    (process.starts, process.turned) = (0, false);
    (process.taken_over, process.bumps) = (true, false);
    process.unshown_since_us = None;
    day.show(number, now_us, View::Nothing);
    day.start(number, now_us);
    true
}

fn rewritten(day: &mut Day, number: u32, slot: bool) -> bool {
    let slots = day.cell.volume(number).layout.slots;
    let mut client = owner_client(day.cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
    let read = read.unwrap();
    let record = *read.value();
    let generation = u32::try_from(record.generation.get()).unwrap();
    let named = NamedCheckpoint {
        slot: slots,
        session: session_of(generation, record.attempts * 2),
        capture: record.checkpoint.map_or(1, |named| named.capture + 1),
        units: 1,
    };
    let edited = match slot {
        true => ShardRecord {
            checkpoint: Some(named),
            ..record
        },
        false => ShardRecord {
            page_cap: crate::failover::restart::tests::below_the_empty_page(),
            ..record
        },
    };
    if client.replace(&read, edited).is_ok() {
        return true;
    }
    use crate::failover::records::Record;
    use crate::storage::store::{Outcome, Store, Write};
    let key = Key::Shard(shard(number));
    let item = day.cell.store().0.borrow().current(&key).cloned();
    let Some(item) = item else {
        return false;
    };
    let write = Write::Exact {
        expect: item.version,
        value: edited.encode(),
    };
    let mut raw = day.cell.store().clone();
    matches!(Store::write(&mut raw, &key, &write), Outcome::Committed(_))
}

fn change(day: &mut Day, what: Change, on: u64, number: u32) -> String {
    let record = day.cell.shard(number);
    let standby = record.standby.map_or(0, Host::get);
    let spoil = |how: Spoil| SPOIL.with(|spoil| spoil.borrow_mut().insert(number, how));
    let state =
        |at: u64, health: Health| STATED.with(|stated| stated.borrow_mut().insert(at, health));
    let done = match what {
        Change::Stale => MUTE.with(|mute| mute.borrow_mut().insert(standby)),
        Change::Parked => spoil(Spoil::Parked).is_none(),
        Change::Blind => spoil(Spoil::Blind).is_none(),
        Change::Absent => spoil(Spoil::Absent).is_none(),
        Change::Unnamed => spoil(Spoil::Unnamed).is_none(),
        Change::TakenOwn => force_take(day, number),
        Change::TakenBeside => {
            let records = day.records();
            let mut beside = records
                .iter()
                .filter(|other| other.owner == host(on) && other.shard.get() != number);
            beside
                .next()
                .is_some_and(|other| force_take(day, other.shard.get()))
        }
        Change::OwnUnhealthy => state(on, Health::Unhealthy).is_none(),
        Change::StandbyHealthy => state(standby, Health::Healthy).is_none(),
        Change::ReportsTarget => day.cell.fixture.digests.insert(on, OLD).is_some(),
        Change::ReportsThird => day.cell.fixture.digests.insert(on, THIRD).is_some(),
        Change::CapBelow => rewritten(day, number, false),
        Change::SlotPast => rewritten(day, number, true),
        Change::CapBelowBeside => {
            let records = day.records();
            let mut beside = records
                .iter()
                .filter(|other| other.owner == host(on) && other.shard.get() != number);
            beside
                .next()
                .is_some_and(|other| rewritten(day, other.shard.get(), false))
        }
    };
    format!("{what:?} on host {on} shard {number} standby {standby}: {done}")
}

#[derive(Debug, Default)]
struct Road {
    next: usize,
    running: bool,
    over: bool,
    id: u64,
    colors: [u16; 2],
    left: VecDeque<u16>,
    color: u16,
    asked: bool,
    again: usize,
    regain: u8,
    waited: usize,
    began: usize,
}

impl Road {
    fn begin(&mut self, day: &mut Day, order: [u16; 2], at: usize) {
        self.began = at;
        self.id = 2 + self.next as u64;
        self.colors = order;
        self.left = order.iter().copied().collect();
        self.color = self.left.pop_front().unwrap();
        (self.running, self.asked, self.again) = (true, true, 0);
        roll_back(day, self.id, &self.colors, self.color);
    }
}

fn pairs(day: &Day, at: usize, went: &mut Went) -> bool {
    let Some(gate) = day.cell.zone.gate() else {
        return false;
    };
    let hands: BTreeSet<u64> = gate.unreleased().map(|action| action.host.get()).collect();
    let old: Vec<Action> = gate.abandoned().copied().collect();
    went.abandoned_most = went.abandoned_most.max(old.len());
    let serves = |action: &Action| {
        let (shard, _, attempts) = action.shard;
        let record = day.cell.shard(shard.get());
        let stage = day.processes[&shard.get()].stage;
        let admitted = record.owner == action.host && record.attempts == attempts;
        admitted && matches!(stage, Stage::Serving { .. })
    };
    let mut seen = [false; 5];
    let by_gate: Vec<u32> = BY_GATE.with(|out| out.borrow().iter().copied().collect());
    let out_by_gate: BTreeSet<u32> = (by_gate.into_iter())
        .filter(|number| !matches!(day.processes[number].stage, Stage::Serving { .. }))
        .collect();
    let gate_hosts: BTreeSet<u64> = (out_by_gate.iter())
        .map(|number| day.cell.shard(*number).owner.get())
        .collect();
    let mut bare = 0;
    let struck: BTreeSet<u64> = (went.landed.iter())
        .filter(|number| !matches!(day.processes[*number].stage, Stage::Serving { .. }))
        .map(|number| day.cell.shard(*number).owner.get())
        .collect();
    for record in day.records() {
        let named = record.standby.filter(|named| *named != record.owner);
        let Some(standby) = named else {
            continue;
        };
        let sides = [record.owner.get(), standby.get()];
        seen[0] |= sides.iter().all(|side| hands.contains(side));
        seen[4] |= sides.iter().all(|side| gate_hosts.contains(side));
        let own_out = out_by_gate.contains(&record.shard.get());
        bare += usize::from(own_out && gate_hosts.contains(&sides[1]));
        for (mine, other) in [(sides[0], sides[1]), (sides[1], sides[0])] {
            seen[3] |= struck.contains(&mine) && hands.contains(&other);
        }
        for (mine, other) in [(sides[0], sides[1]), (sides[1], sides[0])] {
            if !hands.contains(&mine) {
                continue;
            }
            for action in old.iter().filter(|action| action.host.get() == other) {
                seen[if serves(action) { 2 } else { 1 }] = true;
            }
        }
    }
    went.bare_ticks += bare;
    went.bare_most = went.bare_most.max(bare);
    for (kind, seen) in seen.into_iter().enumerate() {
        if seen {
            went.pairs[kind] += 1;
            went.pairs_first[kind].get_or_insert(at);
        }
    }
    seen[1]
}

fn rides(day: &mut Day, spec: Spec, marks: &mut Marks) -> Went {
    let mut went = Went::default();
    let mut road = Road::default();
    let (mut lost, mut changed, mut filed) = (false, false, false);
    let mut halted: Option<Reason> = None;
    let mut gone: BTreeSet<u32> = BTreeSet::new();
    let mut woke: Vec<u32> = Vec::new();
    let mut back: Option<(usize, bool)> = spec.back;
    let mut lost_volumes: Vec<u32> = Vec::new();
    let mut lost_rows: BTreeMap<u32, String> = BTreeMap::new();
    went.fenced_forward = crate::failover::rollout::gate::FENCED.with(|fenced| {
        let mut fenced = fenced.borrow_mut();
        let sums = fenced
            .values()
            .fold((0, 0), |sums, row| (sums.0 + row.2, sums.1 + row.3));
        fenced.clear();
        sums
    });
    went.began_at = day.cell.now_us / (10 * S);
    DARK.set(spec.dark_s * S);
    if spec.log_forward {
        went.log = day.cell.zone.unreleased().unwrap_or_default();
    }
    for at in 0..spec.ticks {
        let waits = spec.orders.get(road.next + 1).is_some();
        if road.running && waits && at - road.began >= spec.patience {
            went.said
                .push(format!("{at}:the next order begins over {:?}", marks.pair));
            (road.running, road.next) = (false, road.next + 1);
        }
        if spec.prove && at == 0 {
            let flying = day.cell.zone.unreleased().unwrap_or_default();
            let spared: Vec<u32> = flying.iter().map(|row| row.shard.0.get()).collect();
            SPARED.with(|held| held.borrow_mut().extend(spared.iter().copied()));
            went.said.push(format!("{at}:the fault spares {spared:?}"));
        }
        if spec.abandon_first && at == 0 {
            let (all, proved) = abandon(day);
            went.said
                .push(format!("{at}:abandoned first {all}, {proved} proved"));
        }
        if !road.running && !road.over && (!spec.prove || at >= 15) && at >= spec.road_from {
            match spec.orders.get(road.next) {
                Some(order) => {
                    if spec.agents_back && road.next > 0 {
                        let records = day.records();
                        let mut moved = Vec::new();
                        for number in 1..=day.cell.fixture.hosts {
                            let runs = records.iter().any(|record| {
                                record.owner == host(number)
                                    && day.processes[&record.shard.get()].build == NEW
                            });
                            if runs && day.cell.fixture.digests[&number] != NEW {
                                day.cell.fixture.digests.insert(number, NEW);
                                moved.push(number);
                            }
                        }
                        went.said
                            .push(format!("{at}:agents back on the build {moved:?}"));
                    }
                    if went.ahead.is_none() {
                        went.ahead = Some((at, unserved(day), day.taken));
                    }
                    road.begin(day, *order, at)
                }
                None => road.over = true,
            }
        }
        if spec.kill == Some(at) {
            let now_us = day.cell.now_us;
            let hangs = |process: &Process| matches!(process.stage, Stage::Loading { until_us } if until_us > now_us + 1_000_000 * S);
            let hung = day.processes.iter().filter(|(_, process)| hangs(process));
            let hung: Vec<u32> = hung.map(|(number, _)| *number).collect();
            for number in &hung {
                day.start(*number, now_us);
            }
            went.said.push(format!(
                "{at}:by hand, the owner processes of {hung:?} end and start again"
            ));
        }
        let stuck = |day: &Day| -> Vec<u32> {
            let now_us = day.cell.now_us;
            let hangs = |process: &Process| matches!(process.stage, Stage::Loading { until_us } if until_us > now_us + 1_000_000 * S);
            let hung = day.processes.iter().filter(|(_, process)| hangs(process));
            hung.map(|(number, _)| *number).collect()
        };
        if spec.act == Some(at) {
            let now_us = day.cell.now_us;
            let mut hung = stuck(day);
            let exiting: Vec<u32> =
                EXITING.with(|exiting| exiting.borrow().keys().copied().collect());
            hung.extend(
                exiting
                    .iter()
                    .filter(|number| !hung.contains(number))
                    .copied()
                    .collect::<Vec<u32>>(),
            );
            EXITING.with(|exiting| exiting.borrow_mut().clear());
            let mut homes = BTreeSet::new();
            for number in &hung {
                let home = day.cell.shard(*number).owner.get();
                FILES.with(|files| files.borrow_mut().insert(home));
                homes.insert(home);
                day.start(*number, now_us);
            }
            went.said.push(format!(
                "{at}:by hand, the earlier owner file on {homes:?}, then the owner processes of {hung:?} end and start again"
            ));
        }
        if spec.lose_standby == Some(at) {
            let gate = day.cell.zone.gate();
            let rows: Vec<u32> = gate.map_or(Vec::new(), |gate| {
                gate.abandoned()
                    .map(|action| action.shard.0.get())
                    .collect()
            });
            let mut lost = Vec::new();
            for number in rows {
                let named = day.cell.shard(number).standby;
                if let Some(standby) = named.filter(|named| !day.lost.contains(&named.get())) {
                    day.lose(standby);
                    lost.push((number, standby.get()));
                }
            }
            went.said
                .push(format!("{at}:the standby hosts are lost {lost:?}"));
        }
        if spec.take == Some(at) {
            let gate = day.cell.zone.gate();
            let rows: Vec<u32> = gate.map_or(Vec::new(), |gate| {
                gate.abandoned()
                    .map(|action| action.shard.0.get())
                    .collect()
            });
            let took: Vec<(u32, bool)> = (rows.iter())
                .map(|number| (*number, force_take(day, *number)))
                .collect();
            went.said.push(format!("{at}:taken over {took:?}"));
        }
        if spec.lose_volume == Some(at) {
            let gate = day.cell.zone.gate();
            let rows: Vec<u32> = gate.map_or(Vec::new(), |gate| {
                gate.abandoned()
                    .map(|action| action.shard.0.get())
                    .collect()
            });
            for number in &rows {
                day.lose_volume(*number);
            }
            lost_volumes = rows.clone();
            went.said
                .push(format!("{at}:the active volumes of {rows:?} read in error"));
        }
        let beside_hung = |day: &Day| -> Vec<(u64, u32)> {
            let homes: BTreeSet<u64> = (stuck(day).iter())
                .map(|number| day.cell.shard(*number).owner.get())
                .collect();
            let records = day.records();
            let stands = |record: &&ShardRecord| {
                let on = record
                    .standby
                    .is_some_and(|named| homes.contains(&named.get()));
                on && !homes.contains(&record.owner.get())
            };
            (records.iter().filter(stands))
                .map(|record| (record.owner.get(), record.shard.get()))
                .collect()
        };
        let due = match spec.nominate {
            Some((when, _, _)) if when >= 0 => when as usize == at,
            Some(_) => {
                let flying = day.cell.zone.unreleased().unwrap_or_default();
                let beside = beside_hung(day);
                let named = NOMINATES.with(|held| !held.borrow().is_empty());
                let admitted = (flying.iter())
                    .any(|action| beside.iter().any(|row| row.0 == action.host.get()));
                !named && admitted
            }
            None => false,
        };
        if let Some((_, ticks, takes)) = spec.nominate.filter(|_| due) {
            let from_us = day.cell.now_us;
            let until_us = match ticks {
                usize::MAX => u64::MAX,
                ticks => from_us + ticks as u64 * 10 * S,
            };
            let named = beside_hung(day);
            for (owner, number) in &named {
                NOMINATES.with(|held| {
                    held.borrow_mut()
                        .insert(*number, (from_us, until_us, false, *owner))
                });
                let not_before_us = if takes { 0 } else { u64::MAX };
                NO_TAKE.with(|held| held.borrow_mut().insert(*number, not_before_us));
            }
            let flying: Vec<String> = (day.cell.zone.unreleased().unwrap_or_default().iter())
                .map(|action| format!("{}/{}", action.host.get(), action.shard.0.get()))
                .collect();
            went.said.push(format!(
                "{at}:the standbys on the hung owners' hosts nominate {named:?} for {ticks} ticks, takes: {takes}; unreleased {flying:?}"
            ));
        }
        if let Some((_, later)) = back.filter(|back| back.0 == at) {
            let hung = stuck(day);
            for number in &hung {
                day.unstall(*number, later);
            }
            went.back_at = Some(at);
            went.said.push(format!(
                "{at}:the owners of {hung:?} come back, at a later tenure: {later}"
            ));
        }
        let relative = back
            .zip(spec.lands_rel)
            .and_then(|((x, _), (offset, ahead))| {
                let due = usize::try_from(x as i64 + offset).ok()?;
                Some((due, ahead))
            });
        if let Some((_, ahead)) = spec.lands.or(relative).filter(|lands| lands.0 == at) {
            let held: BTreeSet<u32> = HELD_COPIES.with(|copies| {
                let copies = copies.borrow();
                copies
                    .iter()
                    .map(|(_, request)| request.shard.get())
                    .collect()
            });
            LANDS.with(|lands| {
                lands
                    .borrow_mut()
                    .extend(held.iter().map(|number| (*number, ahead)))
            });
            went.said.push(format!(
                "{at}:the copies of {held:?} arrive, ahead: {ahead}"
            ));
        }
        let before = reporting(day);
        if spec.by_hand == Some(at) {
            let records = day.records();
            let mut moved = Vec::new();
            for number in before.iter().copied() {
                let serves = records.iter().any(|record| {
                    let stage = day.processes[&record.shard.get()].stage;
                    record.owner == host(number) && matches!(stage, Stage::Serving { .. })
                });
                if !serves {
                    day.cell.fixture.digests.insert(number, OLD);
                    moved.push(number);
                }
            }
            went.said
                .push(format!("{at}:by hand, the earlier build on {moved:?}"));
        }
        if let Some((_, mute, watch)) = spec.mute.filter(|mute| mute.0 == at) {
            MUTE.with(|muted| muted.borrow_mut().insert(mute));
            went.said.push(format!("{at}:host {mute} reports no more"));
            went.changed_at = Some((at, mute, watch));
        }
        if let Some(what) = spec.ahead.filter(|_| at == 0) {
            let records = day.records();
            let first = before.first().copied().unwrap_or(0);
            let owned = records.iter().find(|record| record.owner == host(first));
            let number = owned.map_or(0, |record| record.shard.get());
            let said = change(day, what, first, number);
            went.said.push(format!("ahead:{said}"));
            went.changed_at = Some((at, first, number));
        }
        let read = step(day, marks);
        let beside = pairs(day, at, &mut went);
        for number in &lost_volumes {
            let state = ROWS.with(|rows| rows.borrow().get(number).copied());
            let record = day.cell.shard(*number);
            let told = format!(
                "row={state:?} generation={} owner={} standby={:?}",
                record.generation.get(),
                record.owner.get(),
                record.standby.map(Host::get)
            );
            if lost_rows.get(number) != Some(&told) {
                went.said.push(format!("{at}:shard {number} {told}"));
                lost_rows.insert(*number, told);
            }
        }
        let sends: Vec<String> = SENDS.with(|sends| std::mem::take(&mut *sends.borrow_mut()));
        let mut took: Vec<u32> = Vec::new();
        for said in LANDED.with(|landed| std::mem::take(&mut *landed.borrow_mut())) {
            if said.ends_with("accepted") {
                let number = said
                    .split(':')
                    .next()
                    .and_then(|number| number.parse::<u32>().ok());
                took.extend(number);
            }
            went.said.push(format!("{at}:the copy in transit, {said}"));
        }
        if beside && at >= spec.back_from {
            went.beside_first.get_or_insert(at);
        }
        if let Some((delay, later)) = spec
            .back_beside
            .filter(|_| back.is_none() && beside && at >= spec.back_from)
        {
            back = Some((at + delay, later));
        }
        let now_us = day.cell.now_us;
        let hangs = |process: &Process| matches!(process.stage, Stage::Loading { until_us } if until_us > now_us + 1_000_000 * S);
        let due = (spec.wakes && beside && at >= 5) || spec.wakes_at == Some(at);
        if due && woke.is_empty() {
            let hung = day.processes.iter().filter(|(_, process)| hangs(process));
            woke = hung.map(|(number, _)| *number).collect();
            for number in &woke {
                let process = day.processes.get_mut(number).unwrap();
                process.bumps = false;
                process.stage = Stage::Loading { until_us: now_us };
            }
            went.said.push(format!(
                "{at}:the hung owners of {woke:?} end their start at the tenure they left"
            ));
        } else if !woke.is_empty() && went.landed.is_empty() && spec.lands_by_hand {
            let serves =
                |number: &&u32| matches!(day.processes[*number].stage, Stage::Serving { .. });
            let back: Vec<u32> = woke.iter().filter(serves).copied().collect();
            for number in &back {
                let record = day.cell.shard(*number);
                day.leave(*number, record.owner);
                went.landed.insert(*number);
            }
            if !back.is_empty() {
                went.said.push(format!(
                    "{at}:the abandoned copies of {back:?} land on owners that serve"
                ));
            }
        }
        went.out.push(unserved(day));
        let raised = (day.cell.zone.deployed()).is_some_and(|outcome| outcome.hold_alarm);
        if raised {
            went.alarm_first.get_or_insert(at);
            went.alarm_ticks += 1;
        }
        if spec.f2 && filed {
            let records = day.records();
            for number in 1..=day.cell.fixture.hosts {
                let owned: Vec<u32> = (records.iter())
                    .filter(|record| record.owner == host(number))
                    .map(|record| record.shard.get())
                    .collect();
                let serves = (owned.iter())
                    .any(|at| matches!(day.processes[at].stage, Stage::Serving { .. }));
                if !serves && day.cell.fixture.digests[&number] == NEW {
                    day.cell.fixture.digests.insert(number, OLD);
                    went.sent_back.push((at, number));
                }
                let sent = went.sent_back.iter().any(|(_, back)| *back == number);
                let runs = owned.iter().any(|at| {
                    let process = &day.processes[at];
                    process.build == NEW && process.stage != Stage::Away
                });
                if sent && runs {
                    let pair = format!("{:?}/{:?}", read.state, read.reason);
                    let stood = went.early.entry(number).or_insert((at, 0, pair));
                    stood.1 += 1;
                }
            }
        }
        let outcome = day.cell.zone.deployed();
        let admitted: Vec<Action> = outcome.map_or(Vec::new(), |outcome| outcome.admitted.clone());
        let decided = outcome.and_then(|outcome| outcome.decisions.last().copied());
        let served: Vec<String> = {
            let gate = day.cell.zone.gate();
            let old: Vec<Action> =
                gate.map_or(Vec::new(), |gate| gate.abandoned().copied().collect());
            let serves = |action: &&Action| {
                let (shard, _, attempts) = action.shard;
                let record = day.cell.shard(shard.get());
                let stage = day.processes[&shard.get()].stage;
                let standing = record.owner == action.host && record.attempts == attempts;
                (standing && matches!(stage, Stage::Serving { .. })) || took.contains(&shard.get())
            };
            (old.iter().filter(serves))
                .map(|action| format!("{}/{}", action.host.get(), action.shard.0.get()))
                .collect()
        };
        let copies: Vec<&String> = (sends.iter())
            .filter(|send| send.contains(":restart:taken"))
            .collect();
        if !served.is_empty() && !copies.is_empty() {
            went.leaks
                .push(format!("t{at}:{copies:?} beside {served:?}"));
        }
        if spec.window.is_some() {
            let rows = |actions: &[Action]| -> Vec<String> {
                let told = actions.iter();
                told.map(|action| format!("{}/{}", action.host.get(), action.shard.0.get()))
                    .collect()
            };
            let gate = day.cell.zone.gate();
            let unreleased: Vec<Action> =
                gate.map_or(Vec::new(), |gate| gate.unreleased().copied().collect());
            let abandoned: Vec<Action> =
                gate.map_or(Vec::new(), |gate| gate.abandoned().copied().collect());
            let withheld = crate::failover::zone_loop::deploy::WITHHELD
                .with(|withheld| format!("{:?}", withheld.borrow()));
            went.ticks.push(format!(
                "t{at} {:?}/{:?} admitted={:?} sends={sends:?} unreleased={:?} abandoned={:?} served_at_the_admitted_tenure={served:?} withheld={withheld} out={}",
                read.state,
                read.reason,
                rows(&admitted),
                rows(&unreleased),
                rows(&abandoned),
                unserved(day),
            ));
        }
        for action in &admitted {
            let (number, shard) = (action.host.get(), action.shard.0.get());
            let left = before.contains(&number);
            let first = left && !went.hosts.contains(&number);
            if first {
                went.hosts.push(number);
            }
            went.admits.push(Admit {
                at,
                host: number,
                shard,
                left,
                sick_row: sick_rows(day, number) > 0,
                behind_loss: lost,
            });
            went.log.retain(|row| row.shard.0 != action.shard.0);
            went.log.push(*action);
            if first && went.hosts.len() == 1 && spec.fail == Fail::FirstHost {
                FAILS.set((0, number));
            }
        }
        let now: BTreeSet<u32> = GONE.with(|gone| gone.borrow().clone());
        for number in now.difference(&gone) {
            let owner = day.cell.shard(*number).owner.get();
            went.failed.push((at, owner, *number));
        }
        gone = now;
        crate::failover::zone_loop::deploy::WITHHELD.with(|withheld| {
            for (key, reason) in withheld.borrow().iter() {
                if *reason != Reason::Halted {
                    went.reasons.insert(*key, *reason);
                }
            }
        });
        if let Some((since, _, number)) = went.changed_at {
            let held = crate::failover::zone_loop::deploy::WITHHELD.with(|withheld| {
                withheld
                    .borrow()
                    .iter()
                    .find(|(key, _)| key.1 == number)
                    .map(|(_, reason)| *reason)
            });
            if let Some(reason) = held.filter(|_| at > since) {
                went.withheld.get_or_insert((at, reason));
                went.withheld_ticks += 1;
            }
        }
        if let Some((nth, kth, what)) = spec.change.filter(|_| !changed) {
            let target = went.hosts.get(nth - 1).copied();
            let of_host = |target: u64| {
                let mut rows = went.admits.iter().filter(move |row| row.host == target);
                rows.nth(kth - 1).copied()
            };
            if let Some(row) = target.and_then(of_host).filter(|row| row.at == at) {
                let said = change(day, what, row.host, row.shard);
                went.said.push(format!("{at}:{said}"));
                went.changed_at = Some((at, row.host, row.shard));
                changed = true;
            }
        }
        let losing = spec.lose.filter(|_| !lost);
        let aimed =
            losing.and_then(|(nth, when, how)| Some((*went.hosts.get(nth - 1)?, when, how)));
        if let Some((target, when, how)) = aimed {
            let unreleased = day.cell.zone.unreleased().unwrap_or_default();
            let held = |row: &&Admit| {
                unreleased
                    .iter()
                    .any(|held| held.shard.0.get() == row.shard)
            };
            let of_host = went.admits.iter().filter(|row| row.host == target);
            let all = of_host.clone().count();
            let released = all - of_host.filter(held).count();
            let due = match when {
                When::Admitted => all >= 1,
                When::Released(count) => released >= count,
            };
            if due {
                let said = lose_gate(day, how, &went.log, spec.case.cap);
                went.said.push(format!("{at}:lost, {said}"));
                went.lost_at = Some(at);
                let first = if how == Regain::Reopen { 2 } else { 1 };
                (lost, road.regain, road.waited) = (true, first, 0);
                continue;
            }
        }
        if road.regain == 1 {
            road.waited += 1;
            let presumed = (read.state, read.reason) == (State::Halted, Some(Reason::Halted));
            if presumed || road.waited == 4 {
                if presumed {
                    resume(day);
                }
                went.said.push(format!(
                    "{at}:behind the loss {:?}/{:?}, Resume sent: {presumed}",
                    read.state, read.reason
                ));
                road.regain = 2;
            }
            continue;
        }
        if road.regain == 2 {
            let holds = day
                .cell
                .zone
                .gate()
                .and_then(|gate| gate.installed())
                .is_some();
            went.said.push(format!(
                "{at}:behind the Resume {:?}/{:?} decided={decided:?} wave held: {holds}",
                read.state, read.reason
            ));
            road.regain = 0;
            if road.running && !spec.quiet_behind_loss {
                roll_back(day, road.id, &road.colors, road.color);
                (road.asked, road.again) = (true, 0);
                continue;
            }
        }
        let lapsed = (read.state, read.reason) == (State::Held, Some(Reason::Authorization));
        if lapsed && road.running && !road.asked && !spec.quiet_behind_loss {
            went.said.push(format!("{at}:renewal"));
            roll_back(day, road.id, &road.colors, road.color);
            (road.asked, road.again) = (true, 0);
            continue;
        }
        if road.asked {
            road.asked = false;
            went.said.push(format!("{at}:{decided:?}"));
            if spec.f && decided == Some(Decision::Accepted) && !filed {
                filed = true;
                let records = day.records();
                let mut laid = Vec::new();
                for number in 1..=day.cell.fixture.hosts {
                    let owned: Vec<u32> = (records.iter())
                        .filter(|record| record.owner == host(number))
                        .map(|record| record.shard.get())
                        .collect();
                    let runs = owned.iter().any(|at| day.processes[at].build == NEW);
                    if !runs && day.cell.fixture.digests[&number] != NEW {
                        continue;
                    }
                    FILES.with(|files| files.borrow_mut().insert(number));
                    for at in owned {
                        let process = day.processes.get_mut(&at).unwrap();
                        if process.stage == Stage::Away {
                            process.build = OLD;
                        }
                    }
                    laid.push(number);
                }
                went.said
                    .push(format!("{at}:the earlier files on {laid:?}"));
            }
            if decided != Some(Decision::Accepted) {
                if spec.plain_second && road.next >= 1 {
                    went.said.push(format!(
                        "{at}:the release of a new id stays refused, {decided:?}, and no Abandon follows"
                    ));
                    (road.running, road.over) = (false, true);
                    continue;
                }
                if road.again == 2 {
                    (road.running, road.over) = (false, true);
                    continue;
                }
                road.again += 1;
                let rows: Vec<String> = (day.cell.zone.unreleased().unwrap_or_default().iter())
                    .map(|action| {
                        let (number, _, attempts) = action.shard;
                        let record = day.cell.shard(number.get());
                        let stage = day.processes[&number.get()].stage;
                        let serves = matches!(stage, Stage::Serving { .. });
                        format!(
                            "{}/{} owner_now={} attempts={}->{} serves={serves}",
                            action.host.get(),
                            number.get(),
                            record.owner.get(),
                            attempts,
                            record.attempts,
                        )
                    })
                    .collect();
                let (all, proved) = abandon(day);
                went.said
                    .push(format!("{at}:abandoned {all}, {proved} proved: {rows:?}"));
                if spec.fix {
                    resume(day);
                    went.said.push(format!("{at}:Resume ahead of the Start"));
                }
                roll_back(day, road.id, &road.colors, road.color);
                road.asked = true;
                continue;
            }
        }
        let now_halted = (read.state == State::Halted).then(|| read.reason.unwrap());
        if let Some(reason) = now_halted {
            if halted != now_halted {
                went.halts.push((at, reason));
            }
            let resumes = match spec.person {
                Person::Waits => false,
                Person::Takeovers => reason == Reason::Takeover,
                Person::Ten => true,
            };
            if resumes && went.resumes < 10 && (!spec.prove || at >= 15) && at >= spec.road_from {
                went.resumes += 1;
                resume(day);
            }
        }
        halted = now_halted;
        if read.state == State::Done && road.running {
            went.colors_done += 1;
            match road.left.pop_front() {
                Some(next) => {
                    road.color = next;
                    roll_back(day, road.id, &road.colors, road.color);
                    road.asked = true;
                }
                None => {
                    went.done_at = Some(at);
                    road.running = false;
                    road.next += 1;
                }
            }
        }
    }
    let unreleased = day.cell.zone.unreleased().unwrap_or_default();
    crate::failover::zone_loop::deploy::WITHHELD.with(|withheld| {
        let withheld = withheld.borrow();
        for row in &unreleased {
            let key = (row.host.get(), row.shard.0.get());
            let reason = (withheld.get(&key), went.reasons.get(&key));
            went.withheld_end
                .push(format!("{}/{}:{reason:?}", key.0, key.1));
        }
    });
    went
}

fn set(spec: Spec) {
    ANY.set(spec.case.any);
    FROM.set(spec.case.from);
    BY_PROCESS.set(spec.play_b);
    AGENT_AHEAD.set(spec.play_b);
    RESUMES.set(false);
    ENDS_FAULT.set(spec.ends);
    HANGS.set(spec.hangs);
    STALLS.set(spec.stalls);
    EXIT_HANGS.set(spec.exit_hangs);
    FIX.set(spec.fix);
    FAILS.set(match spec.fail {
        Fail::Each(each) => (each, 0),
        Fail::Host(whole) => (0, whole),
        _ => (0, 0),
    });
    NTH.set(match spec.fail {
        Fail::Nth(nth) => nth,
        _ => 0,
    });
    BACKS.set(0);
    why_clear();
    crate::failover::rollout::gate::BUSY.with(|busy| busy.borrow_mut().clear());
    crate::failover::rollout::gate::FENCED.with(|fenced| fenced.borrow_mut().clear());
    NOMINATES.with(|held| held.borrow_mut().clear());
    NO_TAKE.with(|held| held.borrow_mut().clear());
    LINGERS.set(false);
    SAYS_SERVING.set(false);
    rule_h(spec.h);
    crate::failover::zone_loop::deploy::WITHHELD.with(|withheld| withheld.borrow_mut().clear());
    unset_marks();
}

fn unset_marks() {
    GONE.with(|gone| gone.borrow_mut().clear());
    MUTE.with(|mute| mute.borrow_mut().clear());
    SPOIL.with(|spoil| spoil.borrow_mut().clear());
    STATED.with(|stated| stated.borrow_mut().clear());
    NOT_BEFORE_US.set(0);
    KEPT_OUT.with(|kept| kept.borrow_mut().clear());
    FILES.with(|files| files.borrow_mut().clear());
    SPARED.with(|spared| spared.borrow_mut().clear());
    BY_GATE.with(|out| out.borrow_mut().clear());
    TRANSIT.with(|transit| transit.borrow_mut().clear());
    HELD_COPIES.with(|held| held.borrow_mut().clear());
    LANDS.with(|lands| lands.borrow_mut().clear());
    LANDED.with(|landed| landed.borrow_mut().clear());
    SENDS.with(|sends| sends.borrow_mut().clear());
    EXITING.with(|exiting| exiting.borrow_mut().clear());
}

fn unset() {
    ANY.set(false);
    FROM.set(every);
    BY_PROCESS.set(false);
    AGENT_AHEAD.set(false);
    ENDS_FAULT.set(false);
    HANGS.set(false);
    STALLS.set(false);
    EXIT_HANGS.set(0);
    DARK.set(0);
    FIX.set(false);
    rule_h(false);
    FAILS.set((0, 0));
    NTH.set(0);
    unset_marks();
}

fn ran(spec: Spec) -> (End, [usize; 4], Went, Day, Marks) {
    set(spec);
    let cell = standing_of(ZONE_HOSTS, 2);
    let mut day = opened(
        Day::over(cell, spec.case.bumps_dead, spec.case.fault),
        spec.case.cap,
    );
    day.late = (spec.case.late_us, spec.case.hold);
    if let Some(ticks) = spec.not_before {
        NOT_BEFORE_US.set(day.cell.now_us + ticks as u64 * 10 * S);
    }
    let mut marks = Marks::default();
    let end = forward(&mut day, &[1, 0], 360, &mut marks);
    let stop = [
        marks.ticks,
        on_the_build(&day),
        unserved(&day),
        day.restarts,
    ];
    (marks.out_most, marks.out_ticks, marks.shard_ticks) = (0, 0, 0);
    let went = rides(&mut day, spec, &mut marks);
    unset();
    (end, stop, went, day, marks)
}

fn told(name: &str, spec: Spec, nobody: Option<&[usize]>) -> Went {
    let (end, stop, went, day, marks) = ran(spec);
    let failed_at = went.failed.first().map(|failed| failed.0);
    let behind_fail = |at: &usize| failed_at.is_none_or(|failed| *at >= failed);
    let halt = went.halts.iter().find(|(at, reason)| {
        behind_fail(at) && (failed_at.is_none() || *reason == Reason::ProgressUnverified)
    });
    let halt = halt.copied();
    let stop_at = halt.map(|(at, _)| at);
    let begun: BTreeSet<u64> = (went.admits.iter())
        .filter(|row| failed_at.is_some_and(|failed| row.at <= failed))
        .map(|row| row.host)
        .collect();
    let between = went.admits.iter().filter(|row| {
        failed_at.is_some_and(|failed| row.at > failed) && stop_at.is_none_or(|stop| row.at <= stop)
    });
    let same = between
        .clone()
        .filter(|row| begun.contains(&row.host))
        .count();
    let further: BTreeSet<u64> = between
        .clone()
        .filter(|row| !begun.contains(&row.host))
        .map(|row| row.host)
        .collect();
    let between = between.count();
    let behind = (went.admits.iter()).filter(|row| stop_at.is_some_and(|stop| row.at > stop));
    let behind_hosts: BTreeSet<u64> = behind.clone().map(|row| row.host).collect();
    let behind = behind.count();
    let unreleased = day.cell.zone.unreleased().unwrap_or_default();
    let unreleased: Vec<String> = (unreleased.iter())
        .map(|row| format!("{}/{}", row.host.get(), row.shard.0.get()))
        .collect();
    let out_at_stop = stop_at.map(|at| went.out[at]);
    let nobody_at_stop = stop_at.and_then(|at| nobody.map(|out| out[at]));
    let nobody_at_end = nobody.and_then(|out| out.last().copied());
    let lost: Vec<String> = (went.admits.iter())
        .filter(|row| row.behind_loss)
        .map(|row| {
            format!(
                "{}:{}/{}{}{}",
                row.at,
                row.host,
                row.shard,
                if row.left { "" } else { ",on-target" },
                if row.sick_row { ",sick-row" } else { "" }
            )
        })
        .collect();
    let guesses = (went.admits.iter())
        .filter(|row| row.behind_loss && row.sick_row && !row.left)
        .count();
    let restarted: BTreeSet<u64> = went.admits.iter().map(|row| row.host).collect();
    let left: Vec<u64> = (1..=day.cell.fixture.hosts)
        .filter(|number| {
            let runs = day.records().iter().any(|record| {
                record.owner == host(*number) && day.processes[&record.shard.get()].build == NEW
            });
            runs || day.cell.fixture.digests[number] == NEW
        })
        .collect();
    let bare = left
        .iter()
        .filter(|number| {
            !day.records().iter().any(|record| {
                let stage = day.processes[&record.shard.get()].stage;
                record.owner == host(**number) && matches!(stage, Stage::Serving { .. })
            })
        })
        .count();
    println!(
        "SLEFT {name} play={} orders={:?} fail={:?} h={} f={} f2={} by_hand={:?} | end={:?} left={} runs={} reports={} no_serving_owner={bare} out={} \
         done_at={:?} resumes={} halts={:?} restarts_back={} shard_ticks={} sent_back={:?} early={:?} said={:?}",
        if spec.play_b { "B" } else { "A" },
        spec.orders,
        spec.fail,
        spec.h,
        spec.f,
        spec.f2,
        spec.by_hand,
        marks.pair,
        left.len(),
        runs_the_build(&day),
        on_the_build(&day),
        unserved(&day),
        went.done_at,
        went.resumes,
        &went.halts[..went.halts.len().min(6)],
        day.restarts - stop[3],
        marks.shard_ticks,
        &went.sent_back[..went.sent_back.len().min(12)],
        went.early,
        went.said,
    );
    let states = ROWS.with(|rows| rows.borrow().clone());
    let mut rows_out: BTreeMap<String, usize> = BTreeMap::new();
    for record in day.records() {
        let number = record.shard.get();
        if !matches!(day.processes[&number].stage, Stage::Serving { .. }) {
            let state = format!("{:?}", states.get(&number));
            *rows_out.entry(state).or_default() += 1;
        }
    }
    let sick = day.declared(&day.records());
    let records = day.records();
    let on = reporting(&day);
    let mut hosts: Vec<String> = Vec::new();
    for number in 1..=day.cell.fixture.hosts {
        let owned: Vec<&ShardRecord> = (records.iter())
            .filter(|record| record.owner == host(number))
            .collect();
        let runs = owned
            .iter()
            .filter(|record| day.processes[&record.shard.get()].build == NEW)
            .count();
        if !on.contains(&number) && runs == 0 {
            continue;
        }
        let serves = |record: &&&ShardRecord| {
            matches!(
                day.processes[&record.shard.get()].stage,
                Stage::Serving { .. }
            )
        };
        let serving = owned.iter().filter(serves).count();
        let standbys: BTreeSet<u64> = (owned.iter())
            .filter_map(|record| record.standby)
            .map(Host::get)
            .collect();
        hosts.push(format!(
            "{number}:reports={} runs={runs} owns={} serving={serving} sick={} standbys={standbys:?}",
            on.contains(&number),
            owned.len(),
            sick.contains(&number),
        ));
    }
    println!(
        "SHOSTS {name} play={} orders={:?} fail={:?} lose={:?} | {hosts:?}",
        if spec.play_b { "B" } else { "A" },
        spec.orders,
        spec.fail,
        spec.lose,
    );
    let held = day.cell.zone.unreleased().unwrap_or_default();
    let declared = day.declared(&day.records());
    let mut reads: Vec<String> = Vec::new();
    for (record, volume) in &day.cell.snapshot().shards {
        let number = record.shard.get();
        let state = format!("{:?}", states.get(&number));
        let flies = held.iter().any(|row| row.shard.0 == record.shard);
        if !state.contains("Enrolling") && !flies {
            continue;
        }
        let Some(standby) = record.standby else {
            reads.push(format!(
                "{number}@{}: {state} no standby",
                record.owner.get()
            ));
            continue;
        };
        let waits = day.wait_entry(record, volume, standby);
        reads.push(format!(
            "{number}@{}: {state} unreleased={flies} standby={} enrolled={} nominated={} sick={} wait=({:?}, {:?}, named {:?}, {:?})",
            record.owner.get(),
            standby.get(),
            volume.enrolled(standby).is_some(),
            day.nominated(record, &declared),
            declared.contains(&standby.get()),
            waits.phase,
            waits.role,
            waits.named,
            waits.readiness,
        ));
    }
    println!(
        "SENROLL {name} play={} orders={:?} f={} | {reads:?}",
        if spec.play_b { "B" } else { "A" },
        spec.orders,
        spec.f,
    );
    let why = why_told();
    println!(
        "SWHY {name} play={} orders={:?} fail={:?} lose={:?} | now=t{} {:?}",
        if spec.play_b { "B" } else { "A" },
        spec.orders,
        spec.fail,
        spec.lose,
        day.cell.now_us / 10_000_000,
        &why[..why.len().min(12)],
    );
    println!(
        "SSTATE {name} play={} orders={:?} fail={:?} person={:?} lose={:?} change={:?} ahead={:?} | \
         rows_out={rows_out:?} unhealthy={sick:?}",
        if spec.play_b { "B" } else { "A" },
        spec.orders,
        spec.fail,
        spec.person,
        spec.lose,
        spec.change,
        spec.ahead,
    );
    println!(
        "SROW {name} play={} orders={:?} fail={:?} person={:?} lose={:?} change={:?} ahead={:?} | forward={end:?}@{} \
         on_build={} out={} | first_halt={halt:?} failed={:?} unreleased={unreleased:?} out_at_stop={out_at_stop:?} \
         nobody_at_stop={nobody_at_stop:?} nobody_at_end={nobody_at_end:?} | admits={} hosts_admitted={} \
         between_fail_and_stop={between} on_begun_hosts={same} further_hosts={further:?} behind_stop={behind} \
         behind_stop_hosts={behind_hosts:?} | end={:?} reports_build={} runs_build={} out={} taken={} \
         restarts_back={} | done_at={:?} colors_done={} resumes={} halts={:?} | out_most={} shard_ticks={} | \
         lost_at={:?} changed_at={:?} withheld={:?} withheld_ticks={} withheld_end={:?} admits_behind_loss={} \
         guesses={guesses} {:?} | said={:?}",
        if spec.play_b { "B" } else { "A" },
        spec.orders,
        spec.fail,
        spec.person,
        spec.lose,
        spec.change,
        spec.ahead,
        stop[0],
        stop[1],
        stop[2],
        went.failed,
        went.admits.len(),
        restarted.len(),
        marks.pair,
        on_the_build(&day),
        runs_the_build(&day),
        unserved(&day),
        day.taken,
        day.restarts - stop[3],
        went.done_at,
        went.colors_done,
        went.resumes,
        &went.halts[..went.halts.len().min(8)],
        marks.out_most,
        marks.shard_ticks,
        went.lost_at,
        went.changed_at,
        went.withheld,
        went.withheld_ticks,
        went.withheld_end,
        lost.len(),
        &lost[..lost.len().min(24)],
        went.said,
    );
    println!(
        "STRACE {name} play={} orders={:?} | trace={:?} | admits={:?}",
        if spec.play_b { "B" } else { "A" },
        spec.orders,
        marks.trace,
        marks.admits,
    );
    println!(
        "SPAIR {name} play={} orders={:?} | both_in_the_wave={} first={:?} | beside_abandoned_out={} first={:?} | \
         beside_abandoned_serving={} first={:?} | abandoned_most={} | beside_a_landed_copy={} first={:?} | \
         both_out_by_the_gate={} first={:?} bare_shard_ticks={} bare_most={}",
        if spec.play_b { "B" } else { "A" },
        spec.orders,
        went.pairs[0],
        went.pairs_first[0],
        went.pairs[1],
        went.pairs_first[1],
        went.pairs[2],
        went.pairs_first[2],
        went.abandoned_most,
        went.pairs[3],
        went.pairs_first[3],
        went.pairs[4],
        went.pairs_first[4],
        went.bare_ticks,
        went.bare_most,
    );
    if let Some((ahead, behind)) = spec.window {
        let from = went.back_at.map_or(0, |at| at.saturating_sub(ahead));
        let to = went.back_at.map_or(behind, |at| at + behind);
        for line in went.ticks.iter().skip(from).take(to + 1 - from) {
            println!("STICK {name} | {line}");
        }
    }
    let busy: Vec<String> = crate::failover::rollout::gate::BUSY.with(|busy| {
        let busy = busy.borrow();
        let told = busy.iter();
        told.map(|(key, told)| format!("{}/{}: {told}", key.0, key.1))
            .collect()
    });
    let gate = day.cell.zone.gate();
    let old: Vec<String> = gate.map_or(Vec::new(), |gate| {
        gate.abandoned()
            .map(|action| {
                format!(
                    "{}/{} {:?}",
                    action.host.get(),
                    action.shard.0.get(),
                    action.id
                )
            })
            .collect()
    });
    let names = old.iter().any(|row| {
        let id = row.split(' ').skip(1).collect::<Vec<_>>().join(" ");
        busy.iter().any(|told| told.contains(&id))
    });
    let count = |digest: [u8; 32]| {
        let digests = day.cell.fixture.digests.values();
        digests.filter(|held| **held == digest).count()
    };
    println!(
        "SBUSY {name} play={} | wait_and_out_and_taken_ahead_of_the_rollback={:?} back_at={:?} beside_first={:?} copies_beside_an_unspent_row_whose_owner_serves={} {:?} hold_alarm_first={:?} hold_alarm_ticks={} digests old={} new={} third={} | abandoned={old:?} | \
         busy_names_an_abandoned_row={names} busy={:?}",
        if spec.play_b { "B" } else { "A" },
        went.ahead,
        went.back_at,
        went.beside_first,
        went.leaks.len(),
        &went.leaks[..went.leaks.len().min(4)],
        went.alarm_first,
        went.alarm_ticks,
        count(OLD),
        count(NEW),
        count(THIRD),
        &busy[busy.len().saturating_sub(6)..],
    );
    let fenced: Vec<String> = crate::failover::rollout::gate::FENCED.with(|fenced| {
        let fenced = fenced.borrow();
        let told = fenced.iter();
        told.map(|(key, row)| {
            let at = |tick: u64| tick as i64 - went.began_at as i64;
            format!(
                "{}/{}:+{}..+{}x{}/{}",
                key.0,
                key.1,
                at(row.0),
                at(row.1),
                row.2,
                row.3
            )
        })
        .collect()
    });
    let sums = crate::failover::rollout::gate::FENCED.with(|fenced| {
        let fenced = fenced.borrow();
        fenced.values().fold((0, 0), |sums: (u64, u64), row| {
            (sums.0 + row.2, sums.1 + row.3)
        })
    });
    println!(
        "SFENCE {name} play={} | forward_refusals_by_the_fencing_fact={} of_them_with_a_usable_own_entry={} | return_refusals={} of_them_with_a_usable_own_entry={} actions={} {:?}",
        if spec.play_b { "B" } else { "A" },
        went.fenced_forward.0,
        went.fenced_forward.1,
        sums.0,
        sums.1,
        fenced.len(),
        &fenced[..fenced.len().min(12)],
    );
    went
}

fn days() -> [(&'static str, Case); 4] {
    let late = more()[1];
    [
        ("300s-cap1", late),
        ("300s-cap3", Case { cap: 3, ..late }),
        ("l4-cap1", cases()[6]),
        ("l4-cap3", more()[2]),
    ]
}

fn part2(name: &str, case: Case) {
    for play_b in [false, true] {
        let plain = spec(case, play_b);
        let nobody = told(
            &format!("P2-{name}-nobody"),
            Spec {
                orders: NOBODY,
                ..plain
            },
            None,
        );
        let whole = told(
            &format!("P2-{name}-no-failure"),
            Spec {
                person: Person::Ten,
                ..plain
            },
            Some(&nobody.out),
        );
        let last = whole.hosts.last().copied().unwrap_or(0);
        let fails = [
            Fail::Nth(1),
            Fail::Nth(2),
            Fail::Nth(3),
            Fail::Nth(5),
            Fail::Nth(10),
            Fail::Each(10),
            Fail::FirstHost,
            Fail::Host(last),
        ];
        for fail in fails {
            for person in [Person::Takeovers, Person::Ten] {
                let row = Spec {
                    fail,
                    person,
                    ..plain
                };
                told(&format!("P2-{name}"), row, Some(&nobody.out));
            }
        }
    }
}

#[test]
fn ships_part2_the_fault_at_300_s_cap_1() {
    let (name, case) = days()[0];
    part2(name, case);
}

#[test]
fn ships_part2_the_fault_at_300_s_cap_3() {
    let (name, case) = days()[1];
    part2(name, case);
}

#[test]
fn ships_part2_l4_cap_1() {
    let (name, case) = days()[2];
    part2(name, case);
}

#[test]
fn ships_part2_l4_cap_3() {
    let (name, case) = days()[3];
    part2(name, case);
}

fn part3(name: &str, case: Case, person: Person) {
    let whens = [
        When::Admitted,
        When::Released(1),
        When::Released(2),
        When::Released(3),
    ];
    for play_b in [false, true] {
        for nth in [1, 3] {
            for when in whens {
                for how in [Regain::Reopen, Regain::Record, Regain::Log] {
                    let row = Spec {
                        lose: Some((nth, when, how)),
                        person,
                        ..spec(case, play_b)
                    };
                    told(&format!("P3-{name}"), row, None);
                }
            }
        }
    }
}

#[test]
fn ships_part3_the_fault_at_300_s() {
    let (name, case) = days()[0];
    part3(name, case, Person::Takeovers);
}

#[test]
fn ships_part3_l4_cap_1() {
    let (name, case) = days()[2];
    part3(name, case, Person::Takeovers);
}

#[test]
fn ships_p3ten_the_fault_at_300_s() {
    let (name, case) = days()[0];
    part3(name, case, Person::Ten);
}

#[test]
fn ships_p3ten_l4_cap_1() {
    let (name, case) = days()[2];
    part3(name, case, Person::Ten);
}

#[test]
fn ships_part4_between_the_admission_and_the_copy() {
    let (name, case) = days()[0];
    let changes = [
        Change::Stale,
        Change::Parked,
        Change::Blind,
        Change::Absent,
        Change::Unnamed,
        Change::TakenOwn,
        Change::TakenBeside,
        Change::OwnUnhealthy,
        Change::StandbyHealthy,
        Change::ReportsTarget,
        Change::ReportsThird,
        Change::CapBelow,
        Change::SlotPast,
        Change::CapBelowBeside,
    ];
    for play_b in [false, true] {
        for kth in [1, 3] {
            for what in changes {
                let row = Spec {
                    change: Some((1, kth, what)),
                    ..spec(case, play_b)
                };
                told(&format!("P4-{name}"), row, None);
            }
        }
    }
}

fn five_to_fourteen(number: u64) -> bool {
    (5..=14).contains(&number)
}

const ROADS: [(&str, &[[u16; 2]]); 5] = [
    ("nobody", NOBODY),
    ("forward", FORWARD),
    ("other", OTHER),
    ("forward-then-other", FORWARD_THEN_OTHER),
    ("other-then-forward", OTHER_THEN_FORWARD),
];

fn part5(name: &str, case: Case, not_before: Option<usize>) {
    for play_b in [false, true] {
        for (road, orders) in ROADS {
            let row = Spec {
                orders,
                person: Person::Ten,
                not_before,
                patience: 300,
                ticks: 900,
                ..spec(case, play_b)
            };
            told(&format!("P5-{name}-{road}"), row, None);
        }
    }
}

fn either(late_s: u64, cap: u32) -> Case {
    Case {
        name: "L-either-late",
        fault: Fault::Pairs,
        any: true,
        late_us: late_s * S,
        cap,
        ..cases()[0]
    }
}

#[test]
fn ships_part5_late_1300_s_cap_1() {
    part5("late-1300s-cap1", either(1_300, 1), None);
}

#[test]
fn ships_part5_late_1500_s_cap_1() {
    part5("late-1500s-cap1", either(1_500, 1), None);
}

#[test]
fn ships_part5_late_500_s_cap_3() {
    part5("late-500s-cap3", either(500, 3), None);
}

#[test]
fn ships_part5_late_700_s_cap_3() {
    part5("late-700s-cap3", either(700, 3), None);
}

#[test]
fn ships_part5_m1_cap_1() {
    let case = Case {
        from: five_to_fourteen,
        ..either(0, 1)
    };
    part5("m1-cap1", case, Some(45));
}

#[test]
fn ships_part5_m1_cap_3() {
    let case = Case {
        from: five_to_fourteen,
        ..either(0, 3)
    };
    part5("m1-cap3", case, Some(45));
}

#[test]
fn ships_part6_sound() {
    let sound = cases()[0];
    let days = [
        ("sound-cap1", sound),
        ("sound-cap3", Case { cap: 3, ..sound }),
        ("zone-hold-40", cases()[1]),
    ];
    for (name, case) in days {
        for (road, orders) in [("forward", FORWARD), ("other", OTHER)] {
            let row = Spec {
                orders,
                person: Person::Waits,
                ..spec(case, false)
            };
            told(&format!("P6-{name}-{road}"), row, None);
        }
    }
}

#[test]
fn ships_part4_a_record_that_no_host_can_complete_on() {
    for (name, case) in [days()[0], days()[3]] {
        for play_b in [false, true] {
            for ahead in [None, Some(Change::CapBelow), Some(Change::SlotPast)] {
                for person in [Person::Takeovers, Person::Ten] {
                    let row = Spec {
                        ahead,
                        person,
                        ..spec(case, play_b)
                    };
                    told(&format!("P4R-{name}"), row, None);
                }
            }
        }
    }
}

#[test]
fn ships_p3control_a_sound_rollback() {
    let sound = cases()[0];
    for nth in [1, 3] {
        for when in [When::Admitted, When::Released(2)] {
            for how in [Regain::Reopen, Regain::Record, Regain::Log] {
                let row = Spec {
                    lose: Some((nth, when, how)),
                    ..spec(sound, false)
                };
                told("P3-sound-cap1", row, None);
            }
        }
    }
}

#[test]
fn ships_fault_ends_on_the_six_plays() {
    for (name, case) in [days()[0], days()[2], days()[3]] {
        for play_b in [false, true] {
            for (road, orders) in [("forward", FORWARD), ("other", OTHER)] {
                for ends in [false, true] {
                    let row = Spec {
                        orders,
                        ends,
                        person: Person::Ten,
                        ..spec(case, play_b)
                    };
                    told(&format!("PE-{name}-{road}-ends-{ends}"), row, None);
                }
            }
        }
    }
}

#[test]
fn ships_fault_ends_on_the_controls() {
    for case in [cases()[0], cases()[4], cases()[2], cases()[5]] {
        for ends in [false, true] {
            let row = Spec {
                ends,
                person: Person::Ten,
                ..spec(case, false)
            };
            told(&format!("PE-control-{}-ends-{ends}", case.name), row, None);
        }
    }
}

const FORWARD_TWICE: &[[u16; 2]] = &[[1, 0], [1, 0]];

#[test]
fn ships_p3acts_a_new_id_behind_the_loss() {
    let (name, case) = days()[0];
    for play_b in [false, true] {
        for nth in [1, 3] {
            for when in [When::Admitted, When::Released(2)] {
                for how in [Regain::Reopen, Regain::Record, Regain::Log] {
                    for agents_back in [false, true] {
                        let row = Spec {
                            lose: Some((nth, when, how)),
                            orders: FORWARD_TWICE,
                            patience: 150,
                            ticks: 750,
                            agents_back,
                            ..spec(case, play_b)
                        };
                        told(&format!("P3N-{name}-agents-back-{agents_back}"), row, None);
                    }
                }
            }
        }
    }
}

#[test]
fn ships_p3acts_control_a_new_id_with_no_loss() {
    let (name, case) = days()[0];
    for play_b in [false, true] {
        for agents_back in [false, true] {
            let row = Spec {
                orders: FORWARD_TWICE,
                patience: 30,
                ticks: 750,
                agents_back,
                ..spec(case, play_b)
            };
            told(
                &format!("P3N-{name}-no-loss-agents-back-{agents_back}"),
                row,
                None,
            );
        }
    }
}

#[test]
fn ships_part4_a_standby_stale_at_the_copy() {
    let (name, case) = days()[0];
    for play_b in [false, true] {
        for tick in [5, 6, 7, 8] {
            let row = Spec {
                mute: Some((tick, 24, 72)),
                ..spec(case, play_b)
            };
            told(&format!("P4S-{name}-mute-at-{tick}"), row, None);
        }
    }
}

fn ended(spec: Spec) -> (usize, usize, Went) {
    let (_, _, went, day, _) = ran(spec);
    let on = on_the_build(&day).max(runs_the_build(&day));
    (on, unserved(&day), went)
}

fn lost(how: Regain) -> Spec {
    Spec {
        lose: Some((1, When::Released(2), how)),
        ..spec(days()[0].1, false)
    }
}

#[test]
fn a_rollback_goes_on_behind_a_reopen_of_its_gate_beside_owners_that_stay_out() {
    let (on, out, _) = ended(lost(Regain::Reopen));
    assert_eq!(
        (on, out),
        (0, 0),
        "hosts on the build and shards with no serving owner, 600 ticks behind the `Rollback`"
    );
}

#[test]
fn a_rollback_goes_on_behind_a_successor_that_took_the_gate_s_record_beside_owners_that_stay_out() {
    let (on, out, _) = ended(lost(Regain::Record));
    assert_eq!(
        (on, out),
        (0, 0),
        "hosts on the build and shards with no serving owner, 600 ticks behind the `Rollback`"
    );
}

#[test]
fn control_a_sound_rollback_goes_on_behind_each_way_a_gate_comes_back() {
    for how in [Regain::Reopen, Regain::Record, Regain::Log] {
        let sound = Spec {
            lose: Some((1, When::Released(2), how)),
            ..spec(cases()[0], false)
        };
        let (on, out, went) = ended(sound);
        assert_eq!((on, out, went.done_at.is_some()), (0, 0, true), "{how:?}");
    }
}

#[test]
fn control_a_rollback_of_a_new_id_returns_the_zone_behind_each_way_a_gate_comes_back() {
    for how in [Regain::Reopen, Regain::Record, Regain::Log] {
        let again = Spec {
            orders: FORWARD_TWICE,
            patience: 150,
            ticks: 750,
            ..lost(how)
        };
        let (on, out, went) = ended(again);
        assert_eq!((on, out, went.done_at.is_some()), (0, 0, true), "{how:?}");
    }
}

#[test]
fn a_rollback_and_a_second_with_the_other_color_first_return_a_zone_whose_two_colors_keep_owners_out()
 {
    let both = Spec {
        orders: FORWARD_THEN_OTHER,
        person: Person::Ten,
        patience: 300,
        ticks: 900,
        ..spec(either(1_300, 1), false)
    };
    let (on, out, _) = ended(both);
    assert_eq!(
        (on, out),
        (0, 0),
        "hosts on the build and shards with no serving owner, 600 ticks behind the second `Rollback`"
    );
}

#[test]
fn control_a_rollback_returns_a_zone_whose_first_color_alone_keeps_owners_out_on_either_build() {
    let one = Spec {
        person: Person::Ten,
        ..spec(either(500, 3), false)
    };
    let (on, out, went) = ended(one);
    assert_eq!((on, out, went.done_at.is_some()), (0, 0, true));
}

#[test]
fn the_wave_admits_no_restart_behind_the_bound_of_an_owner_that_did_not_come_back() {
    for (name, case) in days() {
        for play_b in [false, true] {
            let row = Spec {
                fail: Fail::Nth(2),
                person: Person::Ten,
                ..spec(case, play_b)
            };
            let (_, _, went) = ended(row);
            let unverified = |(_, reason): &&(usize, Reason)| *reason == Reason::ProgressUnverified;
            let stop = went.halts.iter().find(unverified).map(|(at, _)| *at);
            let behind = went
                .admits
                .iter()
                .filter(|row| stop.is_some_and(|stop| row.at > stop));
            assert_eq!(
                (stop.is_some(), behind.count()),
                (true, 0),
                "{name} {play_b}"
            );
        }
    }
}

#[test]
fn no_copy_leaves_on_a_tick_that_reads_the_standby_s_report_stale() {
    for play_b in [false, true] {
        let row = Spec {
            mute: Some((8, 24, 72)),
            ..spec(days()[0].1, play_b)
        };
        let (_, _, went) = ended(row);
        assert_eq!(went.withheld, Some((11, Reason::Stale)), "{play_b}");
    }
}

const TWO_COLORS: [(&str, u64, u32); 3] = [
    ("late-1300s-cap1", 1_300, 1),
    ("late-1500s-cap1", 1_500, 1),
    ("late-700s-cap3", 700, 3),
];

#[test]
fn ships_h_on_the_days_of_two_colors() {
    for (name, late, cap) in TWO_COLORS {
        for play_b in [false, true] {
            for (road, orders) in ROADS {
                for h in [false, true] {
                    let row = Spec {
                        orders,
                        h,
                        person: Person::Ten,
                        patience: 300,
                        ticks: 900,
                        ..spec(either(late, cap), play_b)
                    };
                    told(&format!("PH-{name}-{road}"), row, None);
                }
            }
        }
    }
}

#[test]
fn ships_h_on_the_control_of_one_color() {
    for play_b in [false, true] {
        for (road, orders) in ROADS {
            let row = Spec {
                orders,
                h: true,
                person: Person::Ten,
                patience: 300,
                ticks: 900,
                ..spec(either(500, 3), play_b)
            };
            told(&format!("PH-late-500s-cap3-{road}"), row, None);
        }
    }
}

#[test]
fn ships_h_on_the_six_plays_and_the_price() {
    for (name, case) in [days()[0], days()[2], days()[3]] {
        for play_b in [false, true] {
            for fail in [Fail::None, Fail::Each(10), Fail::FirstHost] {
                for h in [false, true] {
                    let row = Spec {
                        fail,
                        h,
                        person: Person::Ten,
                        ..spec(case, play_b)
                    };
                    told(&format!("PH-{name}"), row, None);
                }
            }
        }
    }
}

#[test]
fn ships_h_on_the_four_controls() {
    for case in [cases()[0], cases()[4], cases()[2], cases()[5]] {
        for play_b in [false, true] {
            for h in [false, true] {
                let row = Spec {
                    h,
                    person: Person::Ten,
                    ..spec(case, play_b)
                };
                told(&format!("PH-control-{}", case.name), row, None);
            }
        }
    }
}

#[test]
fn ships_h_and_the_earlier_build_by_hand_on_a_host_with_no_serving_owner() {
    for (name, late, cap) in TWO_COLORS {
        for play_b in [false, true] {
            for h in [false, true] {
                for orders in [FORWARD, FORWARD_THEN_OTHER] {
                    let row = Spec {
                        orders,
                        h,
                        by_hand: Some(150),
                        person: Person::Ten,
                        patience: 300,
                        ticks: 900,
                        ..spec(either(late, cap), play_b)
                    };
                    told(&format!("PHH-{name}"), row, None);
                }
            }
        }
    }
}

fn road_f(name: &str, late: u64, cap: u32) {
    for play_b in [false, true] {
        for (road, orders) in [
            ("forward", FORWARD),
            ("forward-then-other", FORWARD_THEN_OTHER),
        ] {
            for h in [false, true] {
                let row = Spec {
                    orders,
                    f: true,
                    h,
                    person: Person::Ten,
                    patience: 300,
                    ticks: 900,
                    ..spec(either(late, cap), play_b)
                };
                told(&format!("PF-{name}-{road}"), row, None);
            }
        }
    }
}

#[test]
fn ships_f_on_the_day_of_1300_s() {
    let (name, late, cap) = TWO_COLORS[0];
    road_f(name, late, cap);
}

#[test]
fn ships_f_on_the_day_of_1500_s() {
    let (name, late, cap) = TWO_COLORS[1];
    road_f(name, late, cap);
}

#[test]
fn ships_f_on_the_day_of_700_s_at_a_cap_of_3() {
    let (name, late, cap) = TWO_COLORS[2];
    road_f(name, late, cap);
}

#[test]
fn ships_f_on_the_control_of_one_color() {
    for play_b in [false, true] {
        for (road, orders) in ROADS {
            for f in [false, true] {
                let row = Spec {
                    orders,
                    f,
                    person: Person::Ten,
                    patience: 300,
                    ticks: 900,
                    ..spec(either(500, 3), play_b)
                };
                told(&format!("PF-late-500s-cap3-{road}"), row, None);
            }
        }
    }
}

#[test]
fn ships_f_on_the_six_plays_and_the_price() {
    for (name, case) in [days()[0], days()[2], days()[3]] {
        for play_b in [false, true] {
            for fail in [Fail::None, Fail::Each(10)] {
                for f in [false, true] {
                    let row = Spec {
                        fail,
                        f,
                        person: Person::Ten,
                        ..spec(case, play_b)
                    };
                    told(&format!("PF-{name}"), row, None);
                }
            }
        }
    }
}

#[test]
fn ships_f_on_the_four_controls() {
    for case in [cases()[0], cases()[4], cases()[2], cases()[5]] {
        for play_b in [false, true] {
            for f in [false, true] {
                let row = Spec {
                    f,
                    person: Person::Ten,
                    ..spec(case, play_b)
                };
                told(&format!("PF-control-{}", case.name), row, None);
            }
        }
    }
}

#[test]
fn ships_read_of_the_canary_that_stays() {
    for f in [false, true] {
        let row = Spec {
            orders: FORWARD_THEN_OTHER,
            f,
            person: Person::Ten,
            patience: 300,
            ticks: 900,
            ..spec(either(1_300, 1), false)
        };
        told("PC-late-1300s-cap1", row, None);
    }
}

fn road_f2(name: &str, late: u64, cap: u32) {
    for play_b in [false, true] {
        for (road, orders) in [
            ("forward", FORWARD),
            ("forward-then-other", FORWARD_THEN_OTHER),
        ] {
            let row = Spec {
                orders,
                f: true,
                f2: true,
                person: Person::Ten,
                patience: 300,
                ticks: 900,
                ..spec(either(late, cap), play_b)
            };
            told(&format!("PF2-{name}-{road}"), row, None);
        }
    }
}

#[test]
fn ships_f2_on_the_day_of_1300_s() {
    let (name, late, cap) = TWO_COLORS[0];
    road_f2(name, late, cap);
}

#[test]
fn ships_f2_on_the_day_of_1500_s() {
    let (name, late, cap) = TWO_COLORS[1];
    road_f2(name, late, cap);
}

#[test]
fn ships_f2_on_the_day_of_700_s_at_a_cap_of_3() {
    let (name, late, cap) = TWO_COLORS[2];
    road_f2(name, late, cap);
    for play_b in [false, true] {
        for prove in [false, true] {
            let row = Spec {
                f: true,
                f2: true,
                prove,
                person: Person::Ten,
                ticks: 900,
                ..spec(either(late, cap), play_b)
            };
            told(&format!("PF2P-{name}-proven-{prove}"), row, None);
        }
    }
}

#[test]
fn ships_f2_on_the_control_of_one_color() {
    for play_b in [false, true] {
        for (road, orders) in ROADS {
            for f2 in [false, true] {
                let row = Spec {
                    orders,
                    f: true,
                    f2,
                    person: Person::Ten,
                    patience: 300,
                    ticks: 900,
                    ..spec(either(500, 3), play_b)
                };
                told(&format!("PF2-late-500s-cap3-{road}"), row, None);
            }
        }
    }
}

#[test]
fn ships_f2_on_the_six_plays_the_controls_and_the_price() {
    for (name, case) in [days()[0], days()[2], days()[3]] {
        for play_b in [false, true] {
            for fail in [Fail::None, Fail::Each(10)] {
                for f2 in [false, true] {
                    let row = Spec {
                        fail,
                        f: true,
                        f2,
                        person: Person::Ten,
                        ..spec(case, play_b)
                    };
                    told(&format!("PF2-{name}"), row, None);
                }
            }
        }
    }
    for case in [cases()[0], cases()[4], cases()[2], cases()[5]] {
        for play_b in [false, true] {
            for f2 in [false, true] {
                let row = Spec {
                    f: true,
                    f2,
                    person: Person::Ten,
                    ..spec(case, play_b)
                };
                told(&format!("PF2-control-{}", case.name), row, None);
            }
        }
    }
}

#[test]
fn ships_f2_on_the_day_of_700_s_past_the_authorization_s_end() {
    let (name, late, cap) = TWO_COLORS[2];
    for play_b in [false, true] {
        let row = Spec {
            f: true,
            f2: true,
            person: Person::Ten,
            ticks: 1_700,
            ..spec(either(late, cap), play_b)
        };
        told(&format!("PF2L-{name}"), row, None);
    }
}

#[test]
fn ships_p3_a_log_of_the_unreleased_restarts_alone() {
    let whens = [
        When::Admitted,
        When::Released(1),
        When::Released(2),
        When::Released(3),
    ];
    for (name, case) in [days()[0], days()[2]] {
        for play_b in [false, true] {
            for nth in [1, 3] {
                for when in whens {
                    let row = Spec {
                        lose: Some((nth, when, Regain::Unreleased)),
                        ..spec(case, play_b)
                    };
                    told(&format!("P3U-{name}"), row, None);
                }
            }
        }
    }
}

fn never_back(cap: u32, both: bool, bumps_dead: bool) -> Case {
    Case {
        name: "L-own",
        fault: Fault::Own,
        bumps_dead,
        from: if both { even } else { every },
        cap,
        ..cases()[0]
    }
}

fn p3b(cap: u32) {
    for both in [false, true] {
        for bumps_dead in [true, false] {
            for play_b in [false, true] {
                for (road, f, f2) in [
                    ("f2", true, true),
                    ("f", true, false),
                    ("no-act", false, false),
                ] {
                    let row = Spec {
                        f,
                        f2,
                        person: Person::Ten,
                        ticks: 900,
                        ..spec(never_back(cap, both, bumps_dead), play_b)
                    };
                    let colors = if both { "both-colors" } else { "one-color" };
                    let ends = if bumps_dead {
                        "at-each-start"
                    } else {
                        "ahead-of-each-bump"
                    };
                    told(
                        &format!("P3B-cap{cap}-{colors}-ends-{ends}-{road}"),
                        row,
                        None,
                    );
                }
            }
        }
    }
}

#[test]
fn ships_p3b_a_forward_wave_whose_restarted_owners_never_come_back_cap_1() {
    p3b(1);
}

#[test]
fn ships_p3b_a_forward_wave_whose_restarted_owners_never_come_back_cap_3() {
    p3b(3);
}

fn p3c(cap: u32) {
    for both in [false, true] {
        for play_b in [false, true] {
            for (road, f, f2, kill) in [
                ("f2", true, true, None),
                ("f", true, false, None),
                ("no-act", false, false, None),
                ("f2-and-the-owner-ended-by-hand", true, true, Some(30)),
                ("the-owner-ended-by-hand-alone", false, false, Some(30)),
            ] {
                let case = Case {
                    name: "L-hangs",
                    from: if both { even } else { every },
                    cap,
                    ..cases()[0]
                };
                let row = Spec {
                    f,
                    f2,
                    kill,
                    hangs: true,
                    person: Person::Ten,
                    ticks: 900,
                    ..spec(case, play_b)
                };
                let colors = if both { "both-colors" } else { "one-color" };
                told(&format!("P3C-cap{cap}-{colors}-hangs-{road}"), row, None);
            }
        }
    }
}

#[test]
fn ships_p3c_a_forward_wave_whose_restarted_owners_hang_at_their_start_cap_1() {
    p3c(1);
}

#[test]
fn ships_p3c_a_forward_wave_whose_restarted_owners_hang_at_their_start_cap_3() {
    p3c(3);
}

#[test]
fn ships_p5_a_hung_owner_serves_again_at_the_tenure_it_left_and_the_abandoned_copy_lands() {
    for cap in [1, 3] {
        for play_b in [false, true] {
            let case = Case {
                name: "L-hangs",
                from: even,
                cap,
                ..cases()[0]
            };
            let row = Spec {
                f: true,
                f2: true,
                hangs: true,
                wakes: true,
                person: Person::Ten,
                ticks: 900,
                ..spec(case, play_b)
            };
            told(
                &format!("P5W-cap{cap}-both-colors-hangs-wakes-f2"),
                row,
                None,
            );
            for at in [if cap == 1 { 16 } else { 10 }, 60] {
                let fixed = Spec {
                    wakes: false,
                    wakes_at: Some(at),
                    ..row
                };
                told(
                    &format!("P5W-cap{cap}-both-colors-hangs-wakes-at-{at}-f2"),
                    fixed,
                    None,
                );
            }
        }
    }
}

fn hang_case(cap: u32, both: bool) -> Case {
    Case {
        name: "L-hangs",
        from: if both { even } else { every },
        cap,
        ..cases()[0]
    }
}

fn tick_of(name: &str, default: usize) -> usize {
    let read = std::env::var(name).ok();
    read.and_then(|value| value.parse().ok()).unwrap_or(default)
}

#[test]
fn ships_b12_p3_a_host_on_the_target_already_and_a_shard_taken_over() {
    for cap in [1, 3] {
        for (road, f) in [("f2", true), ("no-act", false)] {
            let on_target = Spec {
                f,
                f2: f,
                stalls: true,
                person: Person::Ten,
                ticks: 900,
                ..spec(hang_case(cap, true), false)
            };
            told(
                &format!("B12P3-cap{cap}-on-the-target-already-{road}"),
                on_target,
                None,
            );
            for (fixture, hangs) in [("hangs", true), ("stalls", false)] {
                let taken = Spec {
                    hangs,
                    stalls: !hangs,
                    take: Some(5),
                    ..on_target
                };
                told(
                    &format!("B12P3-cap{cap}-{fixture}-taken-over-at-5-{road}"),
                    taken,
                    None,
                );
            }
        }
    }
}

#[test]
fn ships_b12_p4_the_act_on_the_owner_that_hangs() {
    for cap in [1, 3] {
        for both in [false, true] {
            let colors = if both { "both-colors" } else { "one-color" };
            let plain = Spec {
                hangs: true,
                person: Person::Ten,
                ticks: 900,
                ..spec(hang_case(cap, both), false)
            };
            for (road, row) in [
                ("no-act", plain),
                (
                    "the-act-ahead-of-the-abandon",
                    Spec {
                        act: Some(0),
                        road_from: 10,
                        ..plain
                    },
                ),
                (
                    "the-abandon-then-the-act-then-the-rollback",
                    Spec {
                        abandon_first: true,
                        act: Some(3),
                        road_from: 10,
                        ..plain
                    },
                ),
                (
                    "the-act-behind-the-rollback",
                    Spec {
                        act: Some(30),
                        ..plain
                    },
                ),
                (
                    "f2-and-the-act-behind-the-rollback",
                    Spec {
                        f: true,
                        f2: true,
                        act: Some(30),
                        ..plain
                    },
                ),
            ] {
                told(&format!("B12P4-cap{cap}-{colors}-{road}"), row, None);
            }
        }
    }
}

#[test]
fn ships_b12_p4_a_start_of_a_fix_behind_one_hung_owner() {
    for cap in [1, 3] {
        for both in [false, true] {
            let colors = if both { "both-colors" } else { "one-color" };
            let plain = Spec {
                hangs: true,
                fix: true,
                person: Person::Ten,
                ticks: 900,
                ..spec(hang_case(cap, both), false)
            };
            for (road, row) in [
                ("no-act", plain),
                (
                    "the-act-ahead-of-the-abandon",
                    Spec {
                        act: Some(0),
                        road_from: 10,
                        ..plain
                    },
                ),
                (
                    "the-abandon-then-the-act-then-the-start",
                    Spec {
                        abandon_first: true,
                        act: Some(3),
                        road_from: 10,
                        ..plain
                    },
                ),
                (
                    "the-act-behind-the-start",
                    Spec {
                        act: Some(30),
                        ..plain
                    },
                ),
                (
                    "the-owner-ended-alone-behind-the-start",
                    Spec {
                        kill: Some(30),
                        ..plain
                    },
                ),
            ] {
                told(&format!("B12FIX-cap{cap}-{colors}-{road}"), row, None);
            }
        }
    }
}

#[test]
fn ships_b12_p1_explore_the_tick_of_the_first_restart_beside_a_copy_in_transit() {
    for cap in [1, 3] {
        for dark_s in [0, 25] {
            let row = Spec {
                f: true,
                f2: true,
                stalls: true,
                dark_s,
                back_beside: Some((1, false)),
                person: Person::Ten,
                ticks: 900,
                window: Some((4, 12)),
                ..spec(hang_case(cap, true), false)
            };
            told(&format!("B12X-cap{cap}-dark{dark_s}-stalls-f2"), row, None);
        }
    }
}

fn copy_in_transit(cap: u32, dark_s: u64) {
    let beside = tick_of(
        &format!("B12_TB{cap}_D{dark_s}"),
        if cap == 1 { 15 } else { 2 },
    );
    for later in [true, false] {
        for delay in [1, 2, 3] {
            for (offset, ahead) in [(-1, true), (0, true), (0, false), (1, true), (1, false)] {
                let x = beside + delay;
                let row = Spec {
                    f: true,
                    f2: true,
                    stalls: true,
                    dark_s,
                    back: Some((x, later)),
                    lands_rel: Some((offset, ahead)),
                    person: Person::Ten,
                    ticks: 900,
                    window: Some((3, 6)),
                    ..spec(hang_case(cap, true), false)
                };
                let tenure = if later { "later" } else { "admitted" };
                let order = if ahead { "ahead" } else { "behind" };
                told(
                    &format!(
                        "B12P1-cap{cap}-dark{dark_s}-{tenure}-back{delay:+}-copy{offset:+}-{order}"
                    ),
                    row,
                    None,
                );
            }
        }
    }
}

#[test]
fn ships_b12_p1_a_copy_in_transit_cap_1_dark_5_s() {
    copy_in_transit(1, 0);
}

#[test]
fn ships_b12_p1_a_copy_in_transit_cap_3_dark_5_s() {
    copy_in_transit(3, 0);
}

#[test]
fn ships_b12_p1_a_copy_in_transit_cap_1_dark_25_s() {
    copy_in_transit(1, 25);
}

#[test]
fn ships_b12_p1_a_copy_in_transit_cap_3_dark_25_s() {
    copy_in_transit(3, 25);
}

fn back_at_the_delivery(cap: u32, dark_s: u64) {
    for (fixture, hangs) in [("hangs", true), ("stalls", false)] {
        let plain = Spec {
            f: true,
            f2: true,
            hangs,
            stalls: !hangs,
            dark_s,
            back_from: if cap == 1 { 2 } else { 5 },
            person: Person::Ten,
            ticks: 900,
            window: Some((3, 8)),
            ..spec(hang_case(cap, true), false)
        };
        for delay in [1, 2, 3, 4] {
            let row = Spec {
                back_beside: Some((delay, false)),
                ..plain
            };
            told(
                &format!("B12P2-cap{cap}-dark{dark_s}-{fixture}-back{delay:+}"),
                row,
                None,
            );
        }
        let name = format!("B12_TA_{fixture}_{cap}_{dark_s}");
        if let Ok(admitted) = std::env::var(&name) {
            let admitted: usize = admitted.parse().unwrap();
            let row = Spec {
                back: Some((admitted, false)),
                ..plain
            };
            told(
                &format!("B12P2-cap{cap}-dark{dark_s}-{fixture}-back+0"),
                row,
                None,
            );
        }
    }
}

#[test]
fn ships_b12_p2_an_owner_back_at_its_admitted_tenure_cap_1_dark_5_s() {
    back_at_the_delivery(1, 0);
}

#[test]
fn ships_b12_p2_an_owner_back_at_its_admitted_tenure_cap_3_dark_5_s() {
    back_at_the_delivery(3, 0);
}

#[test]
fn ships_b12_p2_an_owner_back_at_its_admitted_tenure_cap_1_dark_25_s() {
    back_at_the_delivery(1, 25);
}

#[test]
fn ships_b12_p2_an_owner_back_at_its_admitted_tenure_cap_3_dark_25_s() {
    back_at_the_delivery(3, 25);
}

#[test]
fn ships_b12_p3_the_standby_of_an_abandoned_restart_s_shard_is_replaced() {
    for cap in [1, 3] {
        for (fixture, hangs) in [("hangs", true), ("stalls", false)] {
            let row = Spec {
                f: true,
                f2: true,
                hangs,
                stalls: !hangs,
                lose_standby: Some(5),
                person: Person::Ten,
                ticks: 900,
                window: Some((0, 60)),
                ..spec(hang_case(cap, true), false)
            };
            told(
                &format!("B12P3-cap{cap}-{fixture}-the-standby-host-lost-at-5-f2"),
                row,
                None,
            );
        }
    }
}

fn only_two(number: u64) -> bool {
    number == 2
}

#[test]
fn ships_b12_p2_one_abandoned_restart_under_a_cap_with_room() {
    for cap in [3, 5] {
        for dark_s in [0, 25] {
            for (fixture, hangs) in [("hangs", true), ("stalls", false)] {
                for delay in [1, 2, 3] {
                    let case = Case {
                        name: "L-hangs",
                        from: only_two,
                        cap,
                        ..cases()[0]
                    };
                    let row = Spec {
                        f: true,
                        f2: true,
                        hangs,
                        stalls: !hangs,
                        dark_s,
                        back_beside: Some((delay, false)),
                        person: Person::Ten,
                        ticks: 900,
                        window: Some((3, 8)),
                        ..spec(case, false)
                    };
                    told(
                        &format!("B12P2R-cap{cap}-dark{dark_s}-{fixture}-back{delay:+}"),
                        row,
                        None,
                    );
                }
            }
        }
    }
}

fn waits(name: &str, case: Case) {
    for (road, f2, person) in [
        ("plain", false, Person::Takeovers),
        ("f2", true, Person::Ten),
    ] {
        for play_b in [false, true] {
            for wait in [0, 60, 120, 300] {
                let row = Spec {
                    f: f2,
                    f2,
                    person,
                    road_from: wait,
                    ticks: 900 + wait,
                    ..spec(case, play_b)
                };
                told(&format!("B12W-{name}-{road}-wait{wait}"), row, None);
            }
        }
    }
}

#[test]
fn ships_b12_waits_on_the_fault_at_300_s_cap_1() {
    waits("300s-cap1", more()[1]);
}

#[test]
fn ships_b12_waits_on_l4_cap_1() {
    waits("l4-cap1", cases()[6]);
}

#[test]
fn ships_b12_waits_on_l4_cap_3() {
    waits("l4-cap3", more()[2]);
}

#[test]
fn ships_b12_waits_on_the_day_of_700_s_cap_3() {
    waits("700s-cap3", either(700, 3));
}

#[test]
fn ships_b12_waits_on_the_ends_at_a_cap_of_3_in_both_colors() {
    waits("ends-cap3-both", never_back(3, true, true));
}

fn fix_behind(act: Option<usize>) -> (Option<State>, usize) {
    let row = Spec {
        hangs: true,
        fix: true,
        act,
        person: Person::Ten,
        ticks: 900,
        ..spec(hang_case(1, true), false)
    };
    let (_, _, _, day, marks) = ran(row);
    let digests = day.cell.fixture.digests.values();
    let on_the_fix = digests.filter(|digest| **digest == THIRD).count();
    (marks.pair.map(|pair| pair.0), on_the_fix)
}

#[test]
fn a_start_of_a_fix_behind_an_abandoned_restart_whose_owner_hangs_reaches_every_host() {
    let read = fix_behind(None);
    assert_eq!(
        read,
        (Some(State::Done), 24),
        "the gate's state and the hosts on the fix, 900 ticks behind the `Start` at a host cap of 1"
    );
}

#[test]
fn control_a_start_of_a_fix_reaches_every_host_once_the_hung_owner_is_ended_on_the_earlier_file() {
    let read = fix_behind(Some(30));
    assert_eq!(read, (Some(State::Done), 24));
}

#[test]
fn ships_b12_p5_a_gate_that_comes_back_inside_the_return_on_the_day_of_700_s() {
    for play_b in [false, true] {
        for (regain, how, log_forward) in [
            ("record", Regain::Record, false),
            ("reopen", Regain::Reopen, false),
            ("log-with-the-forward-rows", Regain::Log, true),
            ("log-of-the-return-alone", Regain::Log, false),
        ] {
            for (place, when) in [
                ("first-admission", When::Admitted),
                ("second-release", When::Released(2)),
            ] {
                let row = Spec {
                    f: true,
                    f2: true,
                    lose: Some((1, when, how)),
                    log_forward,
                    person: Person::Ten,
                    ticks: 900,
                    ..spec(either(700, 3), play_b)
                };
                told(&format!("B12P5-700s-cap3-{regain}-at-{place}"), row, None);
            }
        }
    }
}

#[test]
fn ships_b12_p1_an_owner_that_took_the_copy_and_hangs_in_its_exit() {
    for (status, exit_hangs) in [("draining", 1), ("withdrawn", 2)] {
        for both in [false, true] {
            for play_b in [false, true] {
                for (road, f2) in [("f2", true), ("no-act", false)] {
                    let row = Spec {
                        f: f2,
                        f2,
                        exit_hangs,
                        person: Person::Ten,
                        ticks: 900,
                        ..spec(hang_case(1, both), play_b)
                    };
                    let colors = if both { "both-colors" } else { "one-color" };
                    told(
                        &format!("B12E-cap1-{colors}-hangs-in-its-exit-{status}-{road}"),
                        row,
                        None,
                    );
                }
            }
        }
    }
}

#[test]
fn ships_b12_p1_the_act_on_an_owner_that_hangs_in_its_exit() {
    for (status, exit_hangs) in [("draining", 1), ("withdrawn", 2)] {
        for both in [false, true] {
            let colors = if both { "both-colors" } else { "one-color" };
            let plain = Spec {
                exit_hangs,
                person: Person::Ten,
                ticks: 900,
                ..spec(hang_case(1, both), false)
            };
            for (road, row) in [
                (
                    "the-act-ahead-of-the-abandon",
                    Spec {
                        act: Some(0),
                        road_from: 10,
                        ..plain
                    },
                ),
                (
                    "the-abandon-then-the-act-then-the-rollback",
                    Spec {
                        abandon_first: true,
                        act: Some(3),
                        road_from: 10,
                        ..plain
                    },
                ),
                (
                    "the-act-behind-the-rollback",
                    Spec {
                        act: Some(30),
                        ..plain
                    },
                ),
            ] {
                told(
                    &format!("B12EA-cap1-{colors}-hangs-in-its-exit-{status}-{road}"),
                    row,
                    None,
                );
            }
        }
    }
}

#[test]
fn ships_b12_p5_a_rollback_of_a_new_id_behind_a_gate_over_its_log_on_the_day_of_700_s() {
    for play_b in [false, true] {
        for (regain, log_forward) in [
            ("log-with-the-forward-rows", true),
            ("log-of-the-return-alone", false),
        ] {
            for (place, when) in [
                ("first-admission", When::Admitted),
                ("second-release", When::Released(2)),
            ] {
                for (wait, patience) in [("past-the-authorization", 1_450), ("at-60", 60)] {
                    let row = Spec {
                        f: true,
                        f2: true,
                        orders: FORWARD_TWICE,
                        patience,
                        lose: Some((1, when, Regain::Log)),
                        log_forward,
                        quiet_behind_loss: true,
                        person: Person::Ten,
                        ticks: patience + 700,
                        ..spec(either(700, 3), play_b)
                    };
                    told(
                        &format!("B12P5N-700s-cap3-{regain}-at-{place}-a-new-id-{wait}"),
                        row,
                        None,
                    );
                }
            }
        }
    }
}

fn falsely(cap: u32) {
    let good = usize::MAX;
    for play_b in [false, true] {
        for (road, f, f2) in [("f2", true, true), ("no-act", false, false)] {
            for (label, nominate) in [
                ("no-nomination", None),
                (
                    "at-the-first-admission-1-tick-no-takeover",
                    Some((-1, 1, false)),
                ),
                (
                    "at-the-first-admission-5-ticks-no-takeover",
                    Some((-1, 5, false)),
                ),
                (
                    "at-the-first-admission-30-ticks-no-takeover",
                    Some((-1, 30, false)),
                ),
                (
                    "at-the-first-admission-for-good-no-takeover",
                    Some((-1, good, false)),
                ),
                ("at-the-first-admission-5-ticks-taken", Some((-1, 5, true))),
                (
                    "at-the-first-admission-for-good-taken",
                    Some((-1, good, true)),
                ),
                ("at-tick-2-5-ticks-no-takeover", Some((2, 5, false))),
                ("at-tick-2-for-good-no-takeover", Some((2, good, false))),
            ] {
                let row = Spec {
                    f,
                    f2,
                    hangs: true,
                    person: Person::Ten,
                    ticks: 900,
                    nominate,
                    window: Some((0, 45)),
                    ..spec(hang_case(cap, true), play_b)
                };
                told(
                    &format!("B13P4-cap{cap}-both-colors-hangs-{road}-{label}"),
                    row,
                    None,
                );
            }
        }
    }
}

#[test]
fn ships_b13_p4_a_false_nomination_beside_an_abandoned_restart_cap_1() {
    falsely(1);
}

#[test]
fn ships_b13_p4_a_false_nomination_beside_an_abandoned_restart_cap_3() {
    falsely(3);
}

fn replaced(cap: u32) {
    for both in [false, true] {
        for (label, lose_volume) in [
            ("no-loss", None),
            ("the-volume-reads-in-error-at-5", Some(5)),
            ("the-volume-reads-in-error-at-40", Some(40)),
        ] {
            let row = Spec {
                f: true,
                f2: true,
                hangs: true,
                person: Person::Ten,
                ticks: 900,
                lose_volume,
                ..spec(hang_case(cap, both), false)
            };
            let colors = if both { "both-colors" } else { "one-color" };
            let name = format!("B13P5-cap{cap}-{colors}-hangs-f2-{label}");
            let went = told(&name, row, None);
            println!("SSAID {name} | {:?}", went.said);
        }
    }
}

#[test]
fn ships_b13_p5_the_abandoned_row_s_volume_reads_in_error_cap_1() {
    replaced(1);
}

#[test]
fn ships_b13_p5_the_abandoned_row_s_volume_reads_in_error_cap_3() {
    replaced(3);
}

fn new_id_behind_the_halt(cap: u32, patience: usize) {
    let good = usize::MAX;
    for play_b in [false, true] {
        for (road, f, f2) in [("f2", true, true), ("no-act", false, false)] {
            for (label, nominate) in [
                ("5-ticks-no-takeover", Some((-1, 5, false))),
                ("for-good-no-takeover", Some((-1, good, false))),
                ("5-ticks-taken", Some((-1, 5, true))),
                ("no-nomination", None),
            ] {
                let row = Spec {
                    f,
                    f2,
                    hangs: true,
                    person: Person::Ten,
                    ticks: 900,
                    nominate,
                    orders: FORWARD_TWICE,
                    patience,
                    plain_second: true,
                    ..spec(hang_case(cap, true), play_b)
                };
                let name = format!(
                    "B13P4N-cap{cap}-both-colors-hangs-{road}-{label}-new-id-at-{patience}"
                );
                let went = told(&name, row, None);
                println!("SSAID {name} | {:?}", went.said);
            }
        }
    }
}

#[test]
fn ships_b13_p4_a_rollback_of_a_new_id_behind_the_first_halt_cap_1() {
    new_id_behind_the_halt(1, 112);
}

#[test]
fn ships_b13_p4_a_rollback_of_a_new_id_behind_the_first_halt_cap_3() {
    new_id_behind_the_halt(3, 107);
}
