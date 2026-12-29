use super::*;

const ZONE_HOSTS: u64 = 24;
const WAIT: usize = 400;
const BACK: usize = 600;

#[derive(Debug, Default)]
struct Marks {
    ticks: usize,
    out_most: usize,
    out_ticks: usize,
    shard_ticks: usize,
    pair: Option<(State, Option<Reason>)>,
    taken: usize,
    trace: Vec<String>,
    admits: Vec<String>,
}

fn on_the_build(day: &Day) -> usize {
    let digests = day.cell.fixture.digests.values();
    digests.filter(|&&digest| digest == NEW).count()
}

fn step(day: &mut Day, marks: &mut Marks) -> Read {
    let read = day.tick();
    let back = (day.installed.as_ref()).is_some_and(|(release, _)| release.target == OLD);
    let mut moved = Vec::new();
    if let Some(outcome) = day.cell.zone.deployed() {
        for action in &outcome.admitted {
            let (host, at) = (action.host.get(), action.shard.0.get());
            let line = format!("t{}:admit {host}/{at}", marks.ticks + 1);
            marks.admits.push(line);
            moved.push(host);
        }
    }
    if back && AGENT_AHEAD.get() {
        for host in moved {
            day.cell.fixture.digests.insert(host, OLD);
        }
    }
    marks.ticks += 1;
    let out = unserved(day);
    marks.out_most = marks.out_most.max(out);
    marks.out_ticks += usize::from(out > 0);
    marks.shard_ticks += out;
    let pair = (read.state, read.reason);
    if marks.pair != Some(pair) {
        let line = format!("t{}:{:?}/{:?}", marks.ticks, read.state, read.reason);
        marks.trace.push(line);
        marks.pair = Some(pair);
    }
    if marks.taken != day.taken {
        let line = format!("t{}:taken={},out={out}", marks.ticks, day.taken);
        marks.trace.push(line);
        marks.taken = day.taken;
    }
    read
}

fn forward(day: &mut Day, colors: &[u16], stands: usize, marks: &mut Marks) -> End {
    day.plan(colors);
    let (mut ticks, mut last) = (0, 0);
    loop {
        let restarts = day.restarts;
        let read = step(day, marks);
        let lapsed = (read.state, read.reason) == (State::Held, Some(Reason::Authorization));
        if read.admitted > 0 || restarts != day.restarts || lapsed {
            last = ticks;
        }
        ticks += 1;
        match read.state {
            State::Halted => return End::Halted(read.reason.unwrap()),
            State::Done if !day.next_color() => return End::Done,
            State::Held if lapsed => day.renew(),
            _ => {}
        }
        if ticks - last > stands {
            return End::Stands(read.state, read.reason);
        }
    }
}

fn send_back(day: &mut Day, id: u64, colors: &[u16], color: u16) {
    let release = Release {
        id,
        target: OLD,
        ..release(colors)
    };
    let until_us = day.cell.now_us.saturating_add(LIFE_US);
    let color = Color(color);
    day.pending = Some((release.clone(), color));
    let authorization = Authorization {
        wave: Wave { zone: ZONE, color },
        target: OLD,
        until_us,
    };
    let order = Order::of(PHASE_S, 0);
    let command = Command::Rollback {
        release,
        authorization,
        order,
    };
    let command = at(day.order(), command);
    day.cell.zone.command(command).unwrap();
}

fn abandon(day: &mut Day) -> (usize, usize) {
    let unreleased = day.cell.zone.unreleased().unwrap_or_default();
    let mut proved = 0;
    for action in &unreleased {
        let (at, _, attempts) = action.shard;
        let record = day.cell.shard(at.get());
        let serves = matches!(day.processes[&at.get()].stage, Stage::Serving { .. });
        let moved = record.owner != action.host;
        let later = record.attempts > attempts && serves;
        proved += usize::from(moved || later);
        let command = Command::Abandon { id: action.id };
        day.cell.zone.command(command).unwrap();
    }
    (unreleased.len(), proved)
}

#[derive(Debug, Default)]
struct Back {
    said: Vec<String>,
    abandoned: (usize, usize),
    colors_done: usize,
    done_at: Option<usize>,
    halted: Option<(usize, Reason)>,
    resumes: usize,
}

fn back(day: &mut Day, id: u64, colors: &[u16], marks: &mut Marks) -> Back {
    let mut told = Back::default();
    let mut left: VecDeque<u16> = colors.iter().copied().collect();
    let mut color = left.pop_front().unwrap();
    send_back(day, id, colors, color);
    let (mut asked, mut again) = (true, 0);
    for at in 0..BACK {
        let read = step(day, marks);
        let outcome = day.cell.zone.deployed();
        let decided = outcome.and_then(|outcome| outcome.decisions.last().copied());
        if asked {
            asked = false;
            told.said.push(format!("{at}:{decided:?}"));
            if decided != Some(Decision::Accepted) {
                if again == 2 {
                    break;
                }
                again += 1;
                let (all, proved) = abandon(day);
                told.abandoned.0 += all;
                told.abandoned.1 += proved;
                send_back(day, id, colors, color);
                asked = true;
                continue;
            }
        }
        match read.state {
            State::Halted => {
                told.halted = Some((at, read.reason.unwrap()));
                if !RESUMES.get() || told.resumes == 10 {
                    break;
                }
                told.resumes += 1;
                let order = day.order();
                day.cell.zone.command(Command::Resume { order }).unwrap();
            }
            State::Done => {
                told.colors_done += 1;
                let Some(next) = left.pop_front() else {
                    told.done_at = Some(at);
                    break;
                };
                color = next;
                send_back(day, id, colors, color);
                asked = true;
            }
            _ => {}
        }
    }
    told
}

#[derive(Debug, Clone, Copy)]
struct Case {
    name: &'static str,
    fault: Fault,
    bumps_dead: bool,
    any: bool,
    from: fn(u64) -> bool,
    late_us: u64,
    hold: usize,
    cap: u32,
}

fn even(number: u64) -> bool {
    number.is_multiple_of(2)
}

fn told(case: Case, road: &str, orders: &[&[u16]]) {
    ANY.set(case.any);
    FROM.set(case.from);
    let cell = standing_of(ZONE_HOSTS, 2);
    let mut day = opened(Day::over(cell, case.bumps_dead, case.fault), case.cap);
    day.late = (case.late_us, case.hold);
    let mut marks = Marks::default();
    let end = forward(&mut day, &[1, 0], 360, &mut marks);
    let stop = (
        marks.ticks,
        on_the_build(&day),
        unserved(&day),
        day.taken,
        day.restarts,
    );
    let ahead = (marks.out_most, marks.out_ticks, marks.shard_ticks);
    (marks.out_most, marks.out_ticks, marks.shard_ticks) = (0, 0, 0);
    if orders.is_empty() {
        for _ in 0..WAIT {
            step(&mut day, &mut marks);
        }
    }
    let mut backs = Vec::new();
    for (at, order) in orders.iter().enumerate() {
        backs.push(back(&mut day, 2 + at as u64, order, &mut marks));
        for _ in 0..60 {
            step(&mut day, &mut marks);
        }
    }
    println!(
        "LROW {} road={road} | forward={end:?}@{} on_build={} out={} taken={} restarts={} ahead={ahead:?} | \
         end={:?}+{} on_build={} out={} unstood={} taken={} restarts={} | out_most={} out_ticks={} \
         shard_ticks={} | backs={backs:?} | trace={:?}",
        case.name,
        stop.0,
        stop.1,
        stop.2,
        stop.3,
        stop.4,
        marks.pair,
        marks.ticks - stop.0,
        on_the_build(&day),
        unserved(&day),
        unstood(&day.cell),
        day.taken,
        day.restarts,
        marks.out_most,
        marks.out_ticks,
        marks.shard_ticks,
        &marks.trace[marks.trace.len().saturating_sub(24)..],
    );
    let on: Vec<u64> = (day.cell.fixture.digests.iter())
        .filter(|(_, digest)| **digest == NEW)
        .map(|(number, _)| *number)
        .collect();
    let sick: Vec<u64> = (day.cell.fixture.health.iter())
        .filter(|(_, health)| matches!(health, Health::Unhealthy))
        .map(|(number, _)| *number)
        .collect();
    let records = day.records();
    let pairs = |number: u64| {
        let owned = records.iter().filter(|record| record.owner == host(number));
        let standbys: BTreeSet<u64> = owned
            .filter_map(|record| record.standby)
            .map(Host::get)
            .collect();
        let stood = (records.iter()).filter(|record| record.standby == Some(host(number)));
        let owners: BTreeSet<u64> = stood.map(|record| record.owner.get()).collect();
        (number, standbys, owners)
    };
    let built: Vec<_> = on.iter().map(|number| pairs(*number)).collect();
    let directory = Ok(day.cell.fixture.directory());
    let now_us = day.cell.now_us;
    let world = &mut day.cell.fixture.world;
    let survey = day.cell.zone.survey(directory, world, now_us);
    let owned: Vec<String> = (survey.plan().shards.iter())
        .filter(|row| {
            let owner = records.iter().find(|record| record.shard == row.shard);
            owner.is_some_and(|record| on.contains(&record.owner.get()))
        })
        .map(|row| format!("{}:{:?}/{:?}", row.shard.get(), row.state, row.blocker))
        .collect();
    let tail = marks.admits.len().saturating_sub(40);
    println!(
        "LMORE {} road={road} | on_build={on:?} unhealthy={sick:?} | host, its standbys, the owners it stands by \
         for: {built:?} | rows of the shards that hosts on the build own: {owned:?} | admits={:?}",
        case.name,
        &marks.admits[tail..],
    );
    ANY.set(false);
    FROM.set(every);
}

fn cases() -> Vec<Case> {
    let sound = Case {
        name: "L-sound",
        fault: Fault::Sound,
        bumps_dead: false,
        any: false,
        from: every,
        late_us: 0,
        hold: 0,
        cap: 1,
    };
    let own = Case {
        fault: Fault::Own,
        ..sound
    };
    let pairs = Case {
        fault: Fault::Pairs,
        ..sound
    };
    [
        sound,
        Case {
            name: "L-s3-zone-hold-40-ticks",
            hold: 40,
            ..sound
        },
        Case {
            name: "L-h1a-ends-at-each-start",
            bumps_dead: true,
            ..own
        },
        Case {
            name: "L-h1a-ends-ahead-of-each-bump",
            ..own
        },
        Case {
            name: "L-h1d-takes-beside",
            ..pairs
        },
        Case {
            name: "L-l1-takes-beside-from-the-second-color",
            any: true,
            from: even,
            ..pairs
        },
        Case {
            name: "L-l4-takes-beside-400s-late",
            any: true,
            late_us: 400 * S,
            ..pairs
        },
    ]
    .to_vec()
}

#[test]
fn person_on_the_loop_waits() {
    for case in cases() {
        told(case, "wait", &[]);
    }
}

#[test]
fn person_on_the_loop_returns() {
    for case in cases() {
        told(case, "back-forward-order", &[&[1, 0]]);
        told(case, "back-other-order", &[&[0, 1]]);
        told(case, "back-forward-then-other", &[&[1, 0], &[0, 1]]);
    }
}

fn opened(mut day: Day, cap: u32) -> Day {
    for _ in 0..100 {
        day.tick();
    }
    let bounds = Bounds::new(cap, 1, WINDOW_US, PROGRESS_US, 300 * S, 30 * S, 0, LIFE_US);
    let deadline = NonZeroU32::new(20_000_000).unwrap();
    let gate = StandbyGate::qualified();
    let opened = (day.cell.zone).open_served(&gate, bounds.unwrap(), deadline, PHASE_S);
    assert_eq!(opened, Ok(()));
    let now_us = day.cell.now_us;
    let rebuilt = (day.cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    for _ in 0..6 {
        day.tick();
    }
    day
}

fn more() -> Vec<Case> {
    let pairs = Case {
        fault: Fault::Pairs,
        ..cases()[0]
    };
    [
        Case {
            name: "L-l1-cap-3",
            any: true,
            from: even,
            cap: 3,
            ..pairs
        },
        Case {
            name: "L-late-300s-old-rule",
            late_us: 300 * S,
            ..pairs
        },
        Case {
            name: "L-l4-cap-3",
            any: true,
            late_us: 400 * S,
            cap: 3,
            ..pairs
        },
    ]
    .to_vec()
}

#[test]
fn person_on_the_loop_more() {
    for case in more() {
        told(case, "wait", &[]);
        told(case, "back-forward-order", &[&[1, 0]]);
        told(case, "back-other-order", &[&[0, 1]]);
        told(case, "back-forward-then-other", &[&[1, 0], &[0, 1]]);
    }
}

fn returned(case: Case) -> (End, (usize, usize), (usize, usize)) {
    ANY.set(case.any);
    FROM.set(case.from);
    let cell = standing_of(ZONE_HOSTS, 2);
    let mut day = opened(Day::over(cell, case.bumps_dead, case.fault), case.cap);
    day.late = (case.late_us, case.hold);
    let mut marks = Marks::default();
    let end = forward(&mut day, &[1, 0], 360, &mut marks);
    let stood = (on_the_build(&day), unserved(&day));
    back(&mut day, 2, &[1, 0], &mut marks);
    ANY.set(false);
    FROM.set(every);
    (end, stood, (on_the_build(&day), unserved(&day)))
}

#[test]
fn control_the_loop_s_rollback_returns_every_host_of_a_build_that_ends_no_owner() {
    let (end, stood, left) = returned(cases()[0]);
    assert_eq!((end, stood, left), (End::Done, (24, 0), (0, 0)));
}

#[test]
fn the_loop_s_rollback_takes_the_hosts_off_a_build_whose_fault_showed_at_300_s_on_four_hosts() {
    let (end, stood, left) = returned(more()[1]);
    let held = End::Stands(State::Held, Some(Reason::OwnerNotServing));
    assert_eq!((end, stood), (held, (4, 16)));
    assert_eq!(
        left,
        (0, 0),
        "hosts on the build and shards with no serving owner, 600 ticks behind the `Rollback`"
    );
}

thread_local! {
    static AGENT_AHEAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static RESUMES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Debug, Clone, Copy)]
struct Play {
    rules: (bool, bool, bool),
    agent_ahead: bool,
    fails: (usize, u64),
}

fn runs_the_build(day: &Day) -> usize {
    let records = day.records();
    let hosts = 1..=day.cell.fixture.hosts;
    let runs = |number: &u64| {
        let mut owned = records
            .iter()
            .filter(|record| record.owner == host(*number));
        owned.any(|record| day.processes[&record.shard.get()].build == NEW)
    };
    hosts.filter(runs).count()
}

fn serving(day: &Day) -> BTreeSet<u32> {
    let serves = |(_, process): &(&u32, &Process)| matches!(process.stage, Stage::Serving { .. });
    (day.processes.iter())
        .filter(serves)
        .map(|(number, _)| *number)
        .collect()
}

fn ruled(case: Case, play: Play, order: [u16; 2]) {
    use crate::failover::rollout::gate::proto;
    let (v, h, l) = play.rules;
    proto::set(v, h, l);
    ANY.set(case.any);
    FROM.set(case.from);
    BY_PROCESS.set(play.agent_ahead);
    AGENT_AHEAD.set(play.agent_ahead);
    RESUMES.set(true);
    FAILS.set(play.fails);
    BACKS.set(0);
    GONE.with(|gone| gone.borrow_mut().clear());
    let cell = standing_of(ZONE_HOSTS, 2);
    let mut day = opened(Day::over(cell, case.bumps_dead, case.fault), case.cap);
    day.late = (case.late_us, case.hold);
    let mut marks = Marks::default();
    let end = forward(&mut day, &[1, 0], 360, &mut marks);
    let stop = (
        marks.ticks,
        on_the_build(&day),
        unserved(&day),
        day.restarts,
    );
    let served = serving(&day);
    (marks.out_most, marks.out_ticks, marks.shard_ticks) = (0, 0, 0);
    let told = back(&mut day, 2, &order, &mut marks);
    while marks.ticks < stop.0 + BACK {
        step(&mut day, &mut marks);
    }
    let still = serving(&day);
    let lost = served.difference(&still).count();
    let gone = GONE.with(|gone| gone.borrow().len());
    println!(
        "RROW {} rules={:?} agent_ahead={} fails={:?} order={order:?} | forward={end:?}@{} on_build={} out={} | \
         end={:?} reports_build={} runs_build={} out={} lost_of_served={lost} gone={gone} taken={} \
         restarts_back={} | done_at={:?} colors_done={} resumes={} halted={:?} said={:?} | out_most={} \
         shard_ticks={}",
        case.name,
        play.rules,
        play.agent_ahead,
        play.fails,
        stop.0,
        stop.1,
        stop.2,
        marks.pair,
        on_the_build(&day),
        runs_the_build(&day),
        unserved(&day),
        day.taken,
        day.restarts - stop.3,
        told.done_at,
        told.colors_done,
        told.resumes,
        told.halted,
        told.said,
        marks.out_most,
        marks.shard_ticks,
    );
    proto::set(false, false, false);
    ANY.set(false);
    FROM.set(every);
    BY_PROCESS.set(false);
    AGENT_AHEAD.set(false);
    RESUMES.set(false);
    FAILS.set((0, 0));
    GONE.with(|gone| gone.borrow_mut().clear());
}

const SETS: [(bool, bool, bool); 4] = [
    (false, false, false),
    (true, false, false),
    (true, true, false),
    (true, true, true),
];

fn ruled_rows(case: Case) {
    for rules in SETS {
        for order in [[1, 0], [0, 1]] {
            for agent_ahead in [false, true] {
                for fails in [(0, 0), (10, 0), (0, 1)] {
                    let play = Play {
                        rules,
                        agent_ahead,
                        fails,
                    };
                    ruled(case, play, order);
                }
            }
        }
    }
}

#[test]
fn rules_on_the_fault_at_300_s() {
    ruled_rows(more()[1]);
}

#[test]
fn rules_on_l4_at_a_cap_of_1() {
    ruled_rows(cases()[6]);
}

#[test]
fn rules_on_l4_at_a_cap_of_3() {
    ruled_rows(more()[2]);
}

#[test]
fn rules_on_the_controls() {
    for case in [cases()[0], cases()[4], cases()[2], cases()[5]] {
        for rules in SETS {
            for agent_ahead in [false, true] {
                let play = Play {
                    rules,
                    agent_ahead,
                    fails: (0, 0),
                };
                ruled(case, play, [1, 0]);
            }
        }
    }
}

#[test]
fn rules_without_h() {
    for case in [more()[1], cases()[6], more()[2]] {
        for agent_ahead in [false, true] {
            let play = Play {
                rules: (true, false, true),
                agent_ahead,
                fails: (0, 0),
            };
            ruled(case, play, [1, 0]);
        }
    }
}

#[test]
fn rules_read_of_the_restart_that_stays() {
    use crate::failover::rollout::gate::proto;
    proto::debugs(true);
    let play = Play {
        rules: (true, true, true),
        agent_ahead: false,
        fails: (0, 0),
    };
    ruled(cases()[6], play, [1, 0]);
    proto::debugs(false);
}

#[test]
fn rules_v_and_l_for_a_host_that_left() {
    use crate::failover::rollout::gate::proto;
    proto::widen(true);
    for case in [more()[1], cases()[6], more()[2]] {
        for agent_ahead in [false, true] {
            for fails in [(0, 0), (10, 0), (0, 1)] {
                let play = Play {
                    rules: (true, false, true),
                    agent_ahead,
                    fails,
                };
                ruled(case, play, [1, 0]);
            }
        }
    }
    for case in [cases()[0], cases()[4], cases()[2], cases()[5]] {
        let play = Play {
            rules: (true, false, true),
            agent_ahead: false,
            fails: (0, 0),
        };
        ruled(case, play, [1, 0]);
    }
    proto::widen(false);
}
