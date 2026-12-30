use super::handed::rollback;
use super::owner_ends::{FAULT, starts_again};
use super::pairs::zone;
use super::pairs_onset::{Layout, Shape};
use super::*;

mod standby;

const TICK_US: u64 = 20;
const WINDOW_TICKS: usize = 3;
const BOUND_TICKS: usize = 20;
const ALARM_TICKS: usize = 50;

type Read = (State, Option<Reason>);
type Arrange = (&'static str, fn(&mut World));

const OWNERLESS: Read = (State::Held, Some(Reason::OwnerNotServing));

struct Return {
    world: World,
    bounds: Bounds,
    gate: Gate,
    ticks: usize,
    landing: Vec<Action>,
    /// The controller's log: each restart of the wave, a verified one included.
    log: Vec<Action>,
    admitted: Vec<(usize, u64)>,
    last: Read,
}

impl Return {
    fn new(hosts: u64, cap: u32, built: u64) -> Self {
        let mut world = zone(hosts);
        for number in 1..=built {
            world.hosts.get_mut(&host(number)).unwrap().digest = Some(NEW);
        }
        let ticks = |count: usize| count as u64 * TICK_US;
        let bounds = Bounds::new(
            cap,
            1,
            ticks(WINDOW_TICKS),
            ticks(BOUND_TICKS),
            ticks(ALARM_TICKS),
            100,
            0,
            u64::MAX,
        );
        let bounds = bounds.unwrap();
        let mut gate = Gate::new(bounds);
        gate.rebuild([], [], None, 0).unwrap();
        Self {
            bounds,
            world,
            gate,
            ticks: 0,
            landing: Vec::new(),
            log: Vec::new(),
            admitted: Vec::new(),
            last: (State::Idle, None),
        }
    }

    fn tick(&mut self, commands: Vec<Command>) -> TickOutcome {
        self.ticks += 1;
        self.world.later(TICK_US);
        for action in std::mem::take(&mut self.landing) {
            let ActionKind::Restart { digest, .. } = action.kind else {
                unreachable!("a wave admits restarts alone");
            };
            self.world.complete(&action);
            self.world.hosts.get_mut(&action.host).unwrap().digest = Some(digest);
        }
        let asked = commands.len();
        let outcome = tick(&mut self.gate, &mut self.world, commands);
        assert_eq!(outcome.decisions, vec![Decision::Accepted; asked]);
        let hosts = outcome.admitted.iter().map(|action| action.host.get());
        self.admitted
            .extend(hosts.map(|number| (self.ticks, number)));
        self.landing.extend(&outcome.admitted);
        self.log.extend(&outcome.admitted);
        self.last = (outcome.state, outcome.reason);
        outcome
    }

    fn until(&mut self, ticks: usize) {
        while self.ticks < ticks {
            self.tick(Vec::new());
        }
    }

    fn back(&mut self) {
        self.tick(vec![rollback(A, release(2, OLD))]);
    }

    fn succeed(&mut self) {
        self.succeed_by(true, self.world.now_us + TICK_US);
    }

    fn succeed_by(&mut self, record: bool, now_us: u64) {
        let mut heir = Gate::new(self.bounds);
        let (log, handed) = match record {
            true => (self.gate.logged(), Some(self.gate.handover())),
            false => (self.log.clone(), None),
        };
        heir.rebuild(log, [], handed, now_us).unwrap();
        self.gate = heir;
    }

    fn on_the_build(&self) -> usize {
        let built = |hosted: &&Hosted| hosted.digest == Some(NEW);
        self.world.hosts.values().filter(built).count()
    }
}

fn beside(hosts: u64, cap: u32, built: u64, shape: Shape) -> Return {
    let mut run = Return::new(hosts, cap, built);
    for number in 1..=built {
        shape.leaves(&mut run.world, shard((number + hosts / 2) as u32));
    }
    run.back();
    run
}

#[test]
fn a_rollback_takes_each_host_off_the_build_one_progress_bound_behind_the_outage_and_the_others_behind_them()
 {
    for hosts in [8, 96] {
        for (cap, built) in [(1, 1), (1, 3), (3, 4)] {
            for shape in [Shape::Starting, Shape::Unreported, Shape::Retiring] {
                let mut run = beside(hosts, cap, built, shape);
                let name = format!("{hosts} hosts, cap {cap}, {built} on the build, {shape:?}");
                run.until(BOUND_TICKS);
                assert_eq!(
                    (&run.admitted[..], run.last),
                    (&[][..], OWNERLESS),
                    "{name}"
                );
                run.tick(Vec::new());
                assert_eq!(run.admitted, [(1 + BOUND_TICKS, 1)], "{name}");
                run.until(BOUND_TICKS + hosts as usize * WINDOW_TICKS);
                let order: Vec<u64> = run.admitted.iter().map(|(_, number)| *number).collect();
                assert_eq!(order, (1..=hosts / 2).collect::<Vec<u64>>(), "{name}");
                assert_eq!(run.on_the_build(), 0, "{name}");
                assert_eq!(
                    (run.last, run.gate.halt()),
                    ((State::Done, None), None),
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn owners_that_a_fault_kept_out_come_back_behind_each_host_s_restart_and_halt_nothing() {
    for (hosts, cap, built) in [(8, 1, 4), (96, 1, 8), (96, 3, 8)] {
        let mut run = beside(hosts, cap, built, Shape::Starting);
        let mut landed = 0;
        let last = BOUND_TICKS + hosts as usize * WINDOW_TICKS;
        while run.ticks < last {
            run.tick(Vec::new());
            for number in 1..=built {
                let hosted = &run.world.hosts[&host(number)];
                let at = (number + hosts / 2) as u32;
                let out = run.world.entries[&shard(at)].ended != FAULT;
                if hosted.digest == Some(OLD) && out {
                    starts_again(&mut run.world, at, FAULT);
                    landed += 1;
                }
            }
        }
        let name = format!("{hosts} hosts, cap {cap}");
        assert_eq!((landed, run.on_the_build()), (built, 0), "{name}");
        assert_eq!(run.last, (State::Done, None), "{name}");
    }
}

#[test]
fn an_owner_out_ahead_of_the_rollback_counts_its_time_from_its_own_outage() {
    let mut run = Return::new(8, 1, 1);
    Shape::Starting.leaves(&mut run.world, shard(5));
    run.until(BOUND_TICKS + 4);
    run.back();
    assert_eq!(run.admitted, [(BOUND_TICKS + 5, 1)]);
}

#[test]
fn an_attempt_that_never_serves_leaves_the_owner_s_time_running() {
    let mut run = beside(8, 1, 1, Shape::Starting);
    while run.ticks < BOUND_TICKS {
        run.world.records.get_mut(&shard(5)).unwrap().attempts += 1;
        run.tick(Vec::new());
    }
    assert_eq!(run.admitted, []);
    run.tick(Vec::new());
    assert_eq!(run.admitted, [(1 + BOUND_TICKS, 1)]);
}

#[test]
fn one_tick_of_service_starts_the_owner_s_time_again_and_admits_the_host_by_the_ordinary_rule() {
    for busy in [false, true] {
        let mut run = beside(8, 1, 1, Shape::Starting);
        run.until(BOUND_TICKS - 1);
        Shape::Starting.returns(&mut run.world, shard(5));
        run.world.inputs.operator = busy;
        run.tick(Vec::new());
        run.world.inputs.operator = false;
        if !busy {
            assert_eq!(run.admitted, [(BOUND_TICKS, 1)]);
            continue;
        }
        Shape::Starting.leaves(&mut run.world, shard(5));
        run.until(2 * BOUND_TICKS);
        assert_eq!(run.admitted, []);
        run.tick(Vec::new());
        assert_eq!(run.admitted, [(1 + 2 * BOUND_TICKS, 1)]);
    }
}

#[test]
fn a_stale_report_of_the_owner_pauses_its_time_and_refuses_the_host_past_the_bound() {
    let mut run = beside(8, 1, 1, Shape::Starting);
    run.until(BOUND_TICKS);
    run.world.hosts.get_mut(&host(5)).unwrap().fresh = false;
    run.until(3 * BOUND_TICKS);
    assert_eq!(
        (&run.admitted[..], run.last),
        (&[][..], (State::Held, Some(Reason::Stale)))
    );
    run.world.hosts.get_mut(&host(5)).unwrap().fresh = true;
    run.tick(Vec::new());
    assert_eq!(run.admitted, [], "the first fresh report adds no time");
    run.tick(Vec::new());
    assert_eq!(run.admitted, [(3 * BOUND_TICKS + 2, 1)]);
}

#[test]
fn a_tick_with_no_view_of_the_zone_pauses_the_owner_s_time() {
    let mut run = beside(8, 1, 1, Shape::Starting);
    run.until(BOUND_TICKS);
    run.ticks += 1;
    run.world.later(TICK_US);
    run.gate.unobserved(run.world.now_us);
    run.tick(Vec::new());
    assert_eq!(run.admitted, []);
    run.tick(Vec::new());
    assert_eq!(run.admitted, [(BOUND_TICKS + 3, 1)]);
}

#[test]
fn a_record_that_a_failed_store_read_leaves_out_pauses_the_owner_s_time_and_an_absent_one_ends_it()
{
    for (before, store, hold, admitted) in [
        (5, false, false, 3 + BOUND_TICKS),
        (2 + BOUND_TICKS, false, false, 1 + BOUND_TICKS),
        (5, true, true, 7 + BOUND_TICKS),
    ] {
        let mut run = beside(8, 1, 1, Shape::Starting);
        run.until(before);
        run.world.unread.push(shard(5));
        run.world.inputs.store = store;
        run.world.inputs.operator = hold;
        run.tick(Vec::new());
        run.world.unread.clear();
        run.world.inputs.store = true;
        run.world.inputs.operator = false;
        run.until(4 * BOUND_TICKS);
        assert_eq!(
            (run.admitted[0], run.last, run.on_the_build()),
            ((admitted, 1), (State::Done, None), 0),
            "no record behind tick {before}, store {store}, operator hold {hold}"
        );
    }
}

#[test]
fn an_owner_that_goes_out_behind_the_admission_keeps_the_restart_unreleased_and_holds_the_wave() {
    for behind in [1, 2] {
        let mut run = Return::new(8, 1, 2);
        run.back();
        assert_eq!(run.admitted, [(1, 1)]);
        run.until(behind);
        Shape::Starting.leaves(&mut run.world, shard(5));
        run.until(behind + WINDOW_TICKS + 2);
        assert_eq!((run.admitted.len(), run.last), (1, OWNERLESS), "{behind}");
        run.until(2 * BOUND_TICKS);
        assert_eq!(
            (run.admitted.len(), run.last, run.on_the_build()),
            (1, (State::Halted, Some(Reason::ProgressUnverified)), 1),
            "{behind}"
        );
    }
}

#[test]
fn an_owner_that_goes_out_behind_the_release_holds_the_wave_until_it_serves() {
    let mut run = Return::new(8, 1, 1);
    run.back();
    run.until(1 + WINDOW_TICKS);
    assert_eq!(run.gate.unreleased().count(), 1, "the next host's restart");
    Shape::Starting.leaves(&mut run.world, shard(5));
    run.until(4 * BOUND_TICKS);
    assert_eq!(run.last, OWNERLESS);
    let held = run.admitted.len();
    assert!(
        held <= 3,
        "{held}: two restarts in the window behind the outage"
    );
    Shape::Starting.returns(&mut run.world, shard(5));
    run.until(4 * BOUND_TICKS + 4 * WINDOW_TICKS);
    assert_eq!(run.last, (State::Done, None));
}

#[test]
fn a_standby_named_on_a_host_that_the_rollback_restarted_already_holds_the_wave_for_no_owner_that_was_out_ahead()
 {
    let mut run = beside(8, 1, 3, Shape::Starting);
    run.until(1 + BOUND_TICKS + WINDOW_TICKS);
    assert_eq!(run.admitted[0], (1 + BOUND_TICKS, 1));
    for number in [6, 7] {
        let record = run.world.records.get_mut(&shard(number)).unwrap();
        record.standby = Some(host(1));
    }
    run.until(BOUND_TICKS + 8 * WINDOW_TICKS);
    assert_eq!((run.last, run.on_the_build()), ((State::Done, None), 0));
}

#[test]
fn a_withdrawal_label_halts_the_rollback_past_the_bound_as_ahead_of_it() {
    let mut run = beside(8, 1, 1, Shape::Label);
    let halted = (State::Halted, Some(Reason::Withdrawal));
    assert_eq!(run.last, halted);
    run.until(2 * BOUND_TICKS);
    assert_eq!((run.last, run.admitted.len()), (halted, 0));
}

#[test]
fn a_flip_that_is_asked_for_or_under_way_keeps_the_host_on_the_build() {
    let shapes: [Arrange; 2] = [
        ("asked for", |world| world.entry(5).flip = true),
        ("under way", |world| {
            let phase = crate::failover::loss::Phase::Issued;
            let row = (ShardState::Replacing { phase }, None);
            world.states.insert(shard(5), row);
        }),
    ];
    for (name, shape) in shapes {
        let mut run = Return::new(8, 1, 1);
        Shape::Starting.leaves(&mut run.world, shard(5));
        shape(&mut run.world);
        run.back();
        run.until(3 * BOUND_TICKS);
        assert_eq!((run.admitted.len(), run.last), (0, OWNERLESS), "{name}");
    }
}

#[test]
fn a_start_and_a_host_on_the_target_keep_the_refusal_past_the_bound() {
    let mut forward = Return::new(8, 1, 0);
    let mut target = Return::new(8, 1, 0);
    for run in [&mut forward, &mut target] {
        for number in 5..=8 {
            Shape::Starting.leaves(&mut run.world, shard(number));
        }
    }
    forward.tick(vec![start(A, release(1, NEW))]);
    target.back();
    for run in [&mut forward, &mut target] {
        run.until(3 * BOUND_TICKS);
        assert_eq!((run.admitted.len(), run.last), (0, OWNERLESS));
    }
}

#[test]
fn a_host_of_the_build_that_waits_for_its_pair_goes_ahead_of_each_host_on_the_target() {
    let mut run = Return::new(8, 1, 0);
    run.world.hosts.get_mut(&host(3)).unwrap().digest = Some(NEW);
    Shape::Starting.leaves(&mut run.world, shard(7));
    run.back();
    run.until(BOUND_TICKS);
    assert_eq!((&run.admitted[..], run.last), (&[][..], OWNERLESS));
    run.until(BOUND_TICKS + 1 + 4 * WINDOW_TICKS);
    let order: Vec<u64> = run.admitted.iter().map(|(_, number)| *number).collect();
    assert_eq!(order, [3, 1, 2, 4]);
}

#[test]
fn a_host_of_the_build_refused_for_another_cause_lets_the_others_go() {
    let shapes: [Arrange; 2] = [
        ("unhealthy", |world| world.unhealthy.push(host(3))),
        ("its own owner is out", |world| {
            Shape::Starting.leaves(world, shard(3));
        }),
    ];
    for (name, shape) in shapes {
        let mut run = Return::new(8, 1, 0);
        run.world.hosts.get_mut(&host(3)).unwrap().digest = Some(NEW);
        shape(&mut run.world);
        run.back();
        run.until(1 + 4 * WINDOW_TICKS);
        let order: Vec<u64> = run.admitted.iter().map(|(_, number)| *number).collect();
        assert_eq!(order, [1, 2, 4], "{name}");
    }
}

#[test]
fn a_standby_that_takes_the_shard_over_inside_the_bound_frees_its_host_by_the_ordinary_rule() {
    let mut run = beside(8, 1, 1, Shape::Starting);
    run.until(5);
    let mut taken = run.world.records[&shard(5)];
    (taken.owner, taken.standby) = (host(1), Some(host(5)));
    taken.attempts += 1;
    run.world.put(taken);
    run.tick(Vec::new());
    assert_eq!(run.last, (State::Halted, Some(Reason::Takeover)));
    run.tick(vec![resumption()]);
    assert_eq!(run.admitted, [(7, 1)]);
}

#[test]
fn a_successor_counts_each_pair_of_a_restart_that_another_gate_admitted() {
    let mut run = Return::new(8, 1, 1);
    run.back();
    assert_eq!(run.admitted, [(1, 1)]);
    run.tick(Vec::new());
    Shape::Starting.leaves(&mut run.world, shard(5));
    run.succeed();
    let renewed = run.tick(vec![rollback(A, release(2, OLD))]);
    assert_eq!(renewed.now_us, run.world.now_us);
    run.until(3 + 2 * WINDOW_TICKS);
    assert_eq!((run.admitted.len(), run.last), (1, OWNERLESS));
    assert_eq!(run.gate.unreleased().count(), 1);
}

#[test]
fn a_successor_goes_on_beside_the_owners_that_the_record_shows_out_ahead_and_one_over_the_log_holds()
 {
    for lost in [1, 2, WINDOW_TICKS + 1, WINDOW_TICKS + 2] {
        for (record, ahead) in [(true, true), (false, false)] {
            let mut run = beside(8, 1, 3, Shape::Starting);
            run.until(1 + BOUND_TICKS + lost);
            let name = format!("{lost} ticks behind the first admission, record {record}");
            assert!(run.on_the_build() > 0 && !run.admitted.is_empty(), "{name}");
            let begun = run.admitted.len();
            run.succeed_by(record, run.world.now_us + TICK_US);
            run.tick(vec![rollback(A, release(2, OLD))]);
            run.until(3 * BOUND_TICKS + 8 * WINDOW_TICKS);
            assert_eq!(run.admitted.len() > begun, ahead, "{name}: {:?}", run.last);
            assert_eq!(run.on_the_build() == 0, ahead, "{name}");
            assert_eq!(run.last == (State::Done, None), ahead, "{name}");
        }
    }
}

#[test]
fn control_a_sound_rollback_reads_done_on_the_tick_on_which_a_start_over_the_same_zone_does() {
    for hosts in [8, 24, 40, 96] {
        for layout in [Layout::Paired, Layout::BareCanary, Layout::Pool] {
            for cap in [1, 3] {
                let ended = |command: Command, built: u64| {
                    let mut run = Return::new(hosts, cap, built);
                    let world = layout.zone(hosts);
                    (run.world.records, run.world.entries) = (world.records, world.entries);
                    run.tick(vec![command]);
                    while run.last.0 != State::Done && run.ticks < 4 * hosts as usize {
                        assert_eq!(run.gate.halt(), None);
                        run.tick(Vec::new());
                    }
                    (run.last, run.ticks, run.admitted.len())
                };
                let forward = ended(start(A, release(2, NEW)), 0);
                assert_eq!(
                    (forward.0, forward.2),
                    ((State::Done, None), hosts as usize / 2)
                );
                for built in [hosts / 2, hosts / 4] {
                    let name =
                        format!("{hosts} hosts, {layout:?}, cap {cap}, {built} on the build");
                    assert_eq!(
                        ended(rollback(A, release(2, OLD)), built),
                        forward,
                        "{name}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_pair_that_was_out_ahead_asks_for_the_restarted_host_s_wait_entry_once_its_owner_serves() {
    let mut run = beside(8, 1, 1, Shape::Starting);
    Shape::Unlisted.leaves(&mut run.world, shard(5));
    run.until(2 + BOUND_TICKS + WINDOW_TICKS);
    assert_eq!(
        run.gate
            .unreleased()
            .map(|action| action.host)
            .collect::<Vec<_>>(),
        [host(2)]
    );
    Shape::Starting.returns(&mut run.world, shard(5));
    run.until(3 * BOUND_TICKS);
    assert_eq!(run.last, (State::Held, Some(Reason::Enrolling)));
    Shape::Unlisted.returns(&mut run.world, shard(5));
    run.until(4 * BOUND_TICKS);
    assert_eq!(run.last, (State::Done, None));
}

#[test]
fn behind_a_gate_that_halts_over_the_controller_s_log_a_rollback_of_another_release_id_goes_on() {
    for unreleased in [false, true] {
        let mut run = beside(8, 1, 3, Shape::Starting);
        run.until(BOUND_TICKS + WINDOW_TICKS);
        run.world.inputs.operator = !unreleased;
        run.tick(Vec::new());
        run.world.inputs.operator = false;
        assert_eq!(run.gate.unreleased().count(), usize::from(unreleased));
        run.succeed_by(false, run.world.now_us + TICK_US);
        run.tick(vec![rollback(A, release(2, OLD))]);
        run.until(run.ticks + 2 * BOUND_TICKS);
        let halted = (State::Halted, Some(Reason::ProgressUnverified));
        let restarts = 1 + usize::from(unreleased);
        assert_eq!((run.admitted.len(), run.last), (restarts, halted));
        let another = || vec![rollback(A, release(3, OLD))];
        let early = tick(&mut run.gate.clone(), &mut run.world, another());
        assert_eq!(early.decisions, [Decision::Refused(Reason::Busy)]);
        let standing: Vec<ExitOperation> = run.gate.unreleased().map(|action| action.id).collect();
        let abandon = |id| Command::Abandon { id };
        run.tick(standing.into_iter().map(abandon).collect());
        run.tick(another());
        run.until(run.ticks + 8 * WINDOW_TICKS);
        assert_eq!((run.last, run.on_the_build()), (OWNERLESS, 0));
        for number in 5..=7 {
            Shape::Starting.returns(&mut run.world, shard(number));
        }
        run.until(run.ticks + 12 * WINDOW_TICKS);
        assert_eq!(run.last, (State::Done, None));
    }
}

#[test]
fn an_abandoned_restart_holds_its_host_in_the_flight_until_its_owner_has_stayed_out_for_the_bound()
{
    let rows: [Arrange; 3] = [
        ("the owner serves at the admitted tenure", |_| {}),
        ("the host is silent", |world| {
            Shape::Silent.leaves(world, shard(1));
        }),
        ("the owner is out", |world| {
            world.hosts.get_mut(&host(1)).unwrap().digest = Some(NEW);
            Shape::Starting.leaves(world, shard(1));
        }),
    ];
    for (cap, (name, leaves)) in [1, 2]
        .into_iter()
        .flat_map(|cap| rows.map(|row| (cap, row)))
    {
        let name = format!("cap {cap}, {name}");
        let mut run = Return::new(8, cap, 0);
        run.world.hosts.get_mut(&host(5)).unwrap().digest = Some(NEW);
        run.tick(vec![start(A, release(1, NEW))]);
        let action = run.landing.remove(0);
        assert_eq!((action.host, run.admitted.len()), (host(1), 1));
        run.until(2 * BOUND_TICKS);
        let halted = (State::Halted, Some(Reason::ProgressUnverified));
        assert_eq!((run.admitted.len(), run.last), (1, halted), "{name}");
        run.tick(vec![Command::Abandon { id: action.id }]);
        let back = Release {
            colors: vec![B, A],
            ..release(2, OLD)
        };
        leaves(&mut run.world);
        run.tick(vec![rollback(B, back.clone())]);
        let took = |run: &Return| -> Vec<u64> {
            run.admitted[1..]
                .iter()
                .map(|(_, number)| *number)
                .collect()
        };
        let charged = |run: &mut Return| {
            let flight = run.gate.flight(&run.world.observation());
            flight.hosts.contains(&host(1)) && !flight.rolls.contains(&host(1))
        };
        run.until(3 * BOUND_TICKS);
        assert!(charged(&mut run), "{name}, inside the bound");
        let inside = took(&run);
        assert!(!inside.contains(&5), "{name}: {inside:?}");
        assert!(cap == 2 || inside.is_empty(), "{name}: {inside:?}");
        run.until(5 * BOUND_TICKS);
        let read = took(&run);
        if name.ends_with("the owner is out") {
            assert!(read.contains(&5), "{name}: {read:?}, {:?}", run.last);
            assert!(!charged(&mut run), "{name}");
            Shape::Silent.leaves(&mut run.world, shard(1));
            assert!(charged(&mut run), "{name}, and then the host is silent");
            Shape::Silent.returns(&mut run.world, shard(1));
            Shape::Starting.returns(&mut run.world, shard(1));
            run.until(6 * BOUND_TICKS);
            assert_eq!(run.last, (State::Done, None), "{name}");
            run.tick(vec![rollback(A, back)]);
            run.until(7 * BOUND_TICKS + 8 * WINDOW_TICKS);
            assert_eq!((run.last, run.on_the_build()), ((State::Done, None), 0));
        } else {
            assert!(!read.contains(&5), "{name}: {read:?}");
            assert!(cap == 2 || read.is_empty(), "{name}: {read:?}");
        }
    }
}

#[test]
fn a_rollback_held_for_an_owner_of_its_own_color_ends_behind_one_with_the_other_color_first() {
    for held in [BOUND_TICKS - 5, 4 * BOUND_TICKS] {
        let mut run = Return::new(8, 1, 5);
        Shape::Starting.leaves(&mut run.world, shard(1));
        run.back();
        run.until(held);
        assert_eq!((run.last, run.on_the_build()), (OWNERLESS, 2));
        let other = Release {
            colors: vec![B, A],
            ..release(3, OLD)
        };
        run.tick(vec![rollback(B, other.clone())]);
        let freed = run.ticks.max(1 + BOUND_TICKS);
        run.until(freed);
        assert_eq!(run.admitted.last(), Some(&(freed, 5)));
        run.tick(Vec::new());
        Shape::Starting.returns(&mut run.world, shard(1));
        run.until(freed + 5 * WINDOW_TICKS);
        assert_eq!((run.last, run.on_the_build()), ((State::Done, None), 1));
        run.tick(vec![rollback(A, other)]);
        run.until(freed + 10 * WINDOW_TICKS);
        assert_eq!((run.last, run.on_the_build()), ((State::Done, None), 0));
    }
}
