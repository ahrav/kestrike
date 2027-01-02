use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::tests::{Wire, attachment, endpoint, inline, warm_volume_wide, warm_volume_with};
use super::{Handover, Unbrought, bring_up, progress_until};
use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::host::WatchBounds;
use crate::failover::report::{Ended, Phase, RecoveryStatus};
use crate::failover::restart::tests::{host as a_host, shard_now, volume_id};
use crate::failover::sim::host;
use crate::failover::takeover::tests::{c_host, holder_of};
use crate::host::agent::tests::{boot_of, directory, keys, reporting};
use crate::host::agent::{Agent, Inputs, PROGRESS_US, RESTART_GRACE_US, Synced};
use crate::host::duties::STATUS_US;
use crate::host::fallback::{Held, Verdict};
use crate::host::fencer_tests::commands;
use crate::host::link::tests::run;
use crate::host::link::{Link, Status};
use crate::host::recover::Role;
use crate::host::recover_tests::{own_holds, recovered_on, role_pair, tenure};
use crate::host::serve::tests::host_over;
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate};
use crate::storage::device::DeviceStatus;
use crate::storage::device::sim::{Captured, Fault, Media, SimControl};
use crate::storage::gate_fixture::{Ticking, arena_with};
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::shard;
use crate::storage::warm_sim::{layout, storage};
use crate::storage::{EngineBudget, IO_UNIT, Operation, ServingClock};

const STEP_US: u64 = 5_000_000;
const WINDOW_US: u64 = 1_000_000;
/// The NVMe status Unrecovered Read Error: status code type 2, status code 0x81.
const UNREADABLE: DeviceStatus = DeviceStatus::Nvme((2 << 9) | (0x81 << 1));

struct Turn {
    at: u64,
    taken: Option<Status>,
    healthy: bool,
    reads: usize,
    unreadable: usize,
    cell: Option<Phase>,
    reports: usize,
}

struct Risen {
    live: bool,
    exit: Option<Exit>,
    verdict: Option<Verdict>,
    started: Option<u64>,
    turns: Vec<Turn>,
    last: Option<Status>,
}

struct Following(Rc<Cell<u64>>);

impl ServingClock for Following {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

fn agent() -> Agent {
    let bounds = WatchBounds {
        detect: DetectBounds {
            h: WINDOW_US,
            d: 3,
            tau: 0,
            jitter: WINDOW_US / 2,
            peer_grace: 2 * WINDOW_US,
            exit_windows: 2,
            dwell: 3 * WINDOW_US,
            hosts: 12,
        },
        arbiter: ArbiterBounds {
            h: WINDOW_US,
            holder_grace: WINDOW_US / 2,
            k: 2,
            rounds: 3,
            clock_age: u64::MAX / 2,
            dwell: 2 * WINDOW_US,
            hosts: 8,
        },
        shards: 16,
        per_tick: 4,
        self_suspect: 3,
        sync: None,
    };
    Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (a_host(), boot_of(a_host()), 1_000),
        bounds,
        keys(a_host()),
        reporting(a_host(), 3 * WINDOW_US),
    )
    .unwrap()
}

#[derive(Clone, Copy)]
struct Turns {
    behind: u64,
    step: u64,
    holds: Option<u64>,
}

const PLAIN: Turns = Turns {
    behind: 0,
    step: STEP_US,
    holds: None,
};

fn risen(
    shape: (Option<Ended>, bool, bool),
    device: impl FnMut(u64, &SimControl),
    stop_at: Option<u64>,
) -> Risen {
    risen_in(PLAIN, shape, device, stop_at)
}

fn risen_in(
    clocked: Turns,
    (label, damaged, taking): (Option<Ended>, bool, bool),
    device: impl FnMut(u64, &SimControl),
    stop_at: Option<u64>,
) -> Risen {
    let (store, media, _) = warm_volume_with(damaged);
    risen_over(
        (store, media, false),
        clocked,
        (label, taking),
        device,
        stop_at,
    )
}

fn ended_unreadable(control: &SimControl) -> usize {
    let events = control.capture().events;
    let unreadable = |event: &&Captured| matches!(event, Captured::Delivered { status, .. } if *status == UNREADABLE);
    events.iter().filter(unreadable).count()
}

fn risen_over(
    (store, media, captures): (Shared, Media, bool),
    clocked: Turns,
    (label, taking): (Option<Ended>, bool),
    mut device: impl FnMut(u64, &SimControl),
    stop_at: Option<u64>,
) -> Risen {
    let registry = own_holds();
    let placement = [
        (a_host(), Partition(1)),
        (c_host(), Partition(9)),
        (host(21), Partition(2)),
        (host(22), Partition(3)),
    ];
    let listed = directory(1, &placement);
    let mut agent = agent();
    let link = Link::default();
    let time = Rc::new(Cell::new(0_u64));
    let turns: RefCell<Vec<Turn>> = RefCell::new(Vec::new());
    let mut turned = |now: u64, synced: bool, control: Option<&SimControl>| {
        let taken = taking.then(|| link.status.take()).flatten();
        let statuses: Vec<Status> = taken.into_iter().collect();
        let records = [shard_now(&store)];
        let sync = synced.then_some(Synced {
            records: &records,
            directory: &listed,
        });
        let inputs = Inputs {
            statuses: &statuses,
            sync,
            clock: Clock::Trusted { sampled_at: now },
            ..Inputs::NONE
        };
        let out = agent.turn(now, inputs);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        let reports = commands(&registry);
        turns.borrow_mut().push(Turn {
            at: now,
            taken,
            healthy: agent.healthy(now),
            reads: control.map_or(0, |control| control.delivered(Operation::Read)),
            unreadable: control.map_or(0, ended_unreadable),
            cell: link.status.hold().map(|status| status.phase),
            reports: reports.iter().filter(|name| **name == "report").count(),
        });
    };
    turned(0, true, None);
    let starting = Status {
        ended: label,
        ..Status::idle(shard(), volume_id(), run(2), Phase::Starting)
    };
    assert!(link.status.publish(starting), "the Starting status");
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let own = role_pair(Role::Restart, &store);
    let (disk, control) = host_over(&registry, &media, own);
    let served = Rc::new(Cell::new(0_u64));
    let serving = Box::new(Following(Rc::clone(&served)));
    let marks = (&mut attempts, 0);
    let mut acquired = tenure(recovered_on(
        Role::Restart,
        &store,
        disk,
        &arena,
        &clock,
        serving,
        marks,
    ));
    acquired.capturing(progress_until(attempts.started_us()).filter(|_| captures));
    turned(WINDOW_US, true, Some(&control));
    time.set(WINDOW_US + clocked.behind);
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let turn = Cell::new(0_u64);
    let cell_held = RefCell::new(None);
    let now_us = || {
        drop(cell_held.borrow_mut().take());
        turn.set(turn.get() + 1);
        assert!(turn.get() < 400, "the bring-up never ended");
        device(turn.get(), &control);
        control.tick(64);
        time.set(time.get() + clocked.step);
        served.set(served.get() + 100);
        if stop_at == Some(turn.get()) {
            volume_storage.withdraw();
        } else if stop_at.is_none_or(|stop| turn.get() < stop) {
            turned(time.get(), false, Some(&control));
        }
        if clocked.holds == Some(turn.get()) {
            *cell_held.borrow_mut() = Some(link.status.hold());
        }
        time.get()
    };
    let held = Handover {
        holder: holder_of(a_host()),
        shard: shard(),
        run: run(2),
        ended: label,
        status: &link.status,
        recovery: attempts,
        tries: 8,
        sink: &mut std::io::sink(),
    };
    let brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            now_us,
            held,
        )
    });
    drop(cell_held.borrow_mut().take());
    let last = *link.status.hold();
    for held in control.held() {
        control.release(held.token);
    }
    let (live, exit, verdict) = match brought {
        Ok(owner) => {
            drop(super::tests::release(
                super::Custody::Owner(Box::new(owner)),
                &control,
            ));
            (true, None, None)
        }
        Err(unbrought) => {
            let verdict = unbrought.verdict();
            let Unbrought { exit, custody, .. } = *unbrought;
            drop(super::tests::release(custody, &control));
            (false, Some(exit), verdict)
        }
    };
    Risen {
        live,
        exit,
        verdict,
        started: attempts.started_us(),
        turns: turns.into_inner(),
        last,
    }
}

fn pace(every: u64) -> impl FnMut(u64, &SimControl) {
    move |turn, control| {
        for held in control.held() {
            if held.operation == Operation::Read && !held.posted {
                let _ = control.try_hold(held.token);
            }
        }
        if turn.is_multiple_of(every)
            && let Some(held) = control.held().into_iter().find(|held| !held.posted)
        {
            control.release(held.token);
        }
    }
}

fn stalled_from(stall: u64) -> impl FnMut(u64, &SimControl) {
    let mut paced = pace(4);
    move |turn, control| {
        let paced_turn = if turn < stall { turn } else { 1 };
        paced(paced_turn, control);
    }
}

fn progress(risen: &Risen) -> Vec<(u64, Status)> {
    (risen.turns.iter())
        .filter_map(|turn| Some((turn.at, turn.taken?)))
        .filter(|(_, status)| status.phase == Phase::Recovering)
        .collect()
}

fn first_unhealthy(risen: &Risen) -> Option<u64> {
    (risen.turns.iter())
        .find(|turn| !turn.healthy)
        .map(|turn| turn.at)
}

#[test]
fn a_load_that_completes_commands_past_the_restart_grace_keeps_its_host_healthy() {
    let risen = risen((None, false, true), pace(4), None);
    assert!(risen.live, "{:?}", risen.exit);
    let end = risen.turns.last().expect("the last turn").at;
    assert!(
        end > WINDOW_US + 2 * RESTART_GRACE_US,
        "the load took {end}"
    );
    assert_eq!(first_unhealthy(&risen), None);
    let published = progress(&risen);
    assert!(published.len() >= 4, "{}", published.len());
    let bare = Status::idle(shard(), volume_id(), run(2), Phase::Recovering);
    for (at, status) in &published {
        assert_eq!(*status, bare, "{at}");
    }
    let gaps = published.windows(2).map(|pair| pair[1].0 - pair[0].0);
    assert!(gaps.clone().all(|gap| gap >= STATUS_US), "{gaps:?}");
}

#[test]
fn a_device_that_stops_in_the_middle_of_a_load_reads_unhealthy_one_grace_behind_its_last_completion()
 {
    let risen = risen((None, false, true), stalled_from(12), Some(40));
    assert!(!risen.live);
    let completed = |turn: &Turn| turn.reads;
    let last_read = (risen.turns.windows(2))
        .filter(|pair| completed(&pair[1]) > completed(&pair[0]))
        .map(|pair| pair[1].at)
        .next_back()
        .expect("a read completed ahead of the stall");
    let published = progress(&risen);
    let (last_status, _) = *published.last().expect("a progress status");
    assert!(
        last_status >= last_read && last_status - last_read <= STEP_US,
        "the last completion at {last_read} and its status at {last_status}"
    );
    let end = risen.turns.last().expect("the last turn").at;
    assert!(end > last_status + RESTART_GRACE_US + STEP_US, "{end}");
    let unhealthy = first_unhealthy(&risen).expect("the stalled load");
    assert!(
        unhealthy > last_status + RESTART_GRACE_US
            && unhealthy <= last_status + RESTART_GRACE_US + STEP_US,
        "the last status at {last_status} and the bit false at {unhealthy}"
    );
}

#[test]
fn slot_reads_that_end_unreadable_past_the_restart_grace_keep_their_host_healthy_until_the_start_holds()
 {
    let (store, media) = warm_volume_wide();
    let named = shard_now(&store).checkpoint.expect("a named checkpoint");
    assert_eq!(named.units, 3, "premise: unit 0 and two data units");
    let first = layout()
        .prefix_unit(named.slot, 0)
        .expect("the slot's unit 0");
    let slot = first * IO_UNIT as u64..(first + 3) * IO_UNIT as u64;
    let alone = Cell::new(true);
    let mut paced = pace(10);
    let unreadable = |turn: u64, control: &SimControl| {
        for event in &control.capture().events {
            if let Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } = *event
                && slot.contains(&device.start())
            {
                alone.set(alone.get() && device.byte_len() as usize == IO_UNIT);
                let _ = control.try_fault(token, Fault::Status(UNREADABLE));
            }
        }
        paced(turn, control);
    };
    let volume = (store, media, true);
    let half = Turns {
        step: STEP_US / 2,
        ..PLAIN
    };
    let risen = risen_over(volume, half, (None, true), unreadable, None);
    assert!(
        matches!(risen.exit, Some(Exit::Held { .. })),
        "{:?}",
        risen.exit
    );
    let returned = |turn: &Turn| turn.reads - turn.unreadable;
    let (mut longest, mut from) = ((0, 0), &risen.turns[0]);
    for turn in &risen.turns {
        if returned(turn) > returned(from) {
            from = turn;
        }
        longest = longest.max((turn.at - from.at, turn.unreadable - from.unreadable));
    }
    let last = risen.turns.last().expect("the last turn");
    assert_eq!(
        (last.unreadable, longest.1, alone.get()),
        (3, 3, true),
        "premise: one read of each of the slot's three units ended unreadable in a row"
    );
    assert!(
        longest.0 > RESTART_GRACE_US + STEP_US,
        "premise: the device returned no read for {} us",
        longest.0
    );
    assert_eq!(first_unhealthy(&risen), None);
}

#[test]
fn reads_of_units_alone_past_ten_minutes_of_their_start_end_and_the_start_holds_ahead_of_its_host_s_grace()
 {
    use crate::storage::volume_fixture::{MAINTENANCE_COUNT, MAINTENANCE_LEN, RECOVERY_ROOM};
    struct Lengths(u32, usize, u32);
    impl Drop for Lengths {
        fn drop(&mut self) {
            MAINTENANCE_LEN.set(self.0);
            RECOVERY_ROOM.set(self.1);
            MAINTENANCE_COUNT.set(self.2);
        }
    }
    let _one_read_of_four_units_at_a_time = Lengths(
        MAINTENANCE_LEN.replace(4 * IO_UNIT as u32),
        RECOVERY_ROOM.replace(16),
        MAINTENANCE_COUNT.replace(1),
    );
    let run = |behind: u64| {
        let (store, media) = warm_volume_wide();
        let named = shard_now(&store).checkpoint.expect("a named checkpoint");
        assert_eq!(named.units, 3, "premise: unit 0 and two data units");
        let first = layout()
            .prefix_unit(named.slot, 0)
            .expect("the slot's unit 0");
        let slot = first * IO_UNIT as u64;
        let mut paced = pace(3);
        let slow = move |turn: u64, control: &SimControl| {
            for event in &control.capture().events {
                if let Captured::Submitted {
                    token,
                    operation: Operation::Read,
                    device,
                    ..
                } = *event
                    && device.start() == slot
                    && device.byte_len() as usize > IO_UNIT
                {
                    let _ = control.try_fault(token, Fault::Status(UNREADABLE));
                }
            }
            paced(turn, control);
        };
        let records = store.clone();
        let turns = Turns { behind, ..PLAIN };
        let risen = risen_over((store, media, true), turns, (None, true), slow, None);
        assert_eq!(shard_now(&records).checkpoint, Some(named));
        risen
    };
    // The ends of the first three reads behind the failed command of the slot's one window.
    let ends = |risen: &Risen| {
        let turns = risen.turns.windows(2);
        let behind = turns.skip_while(|pair| pair[1].unreadable == 0).skip(1);
        let ended = behind.filter(|pair| pair[1].reads > pair[0].reads);
        ended.map(|pair| pair[1].at).take(3).collect::<Vec<_>>()
    };
    let control = run(0);
    assert!(control.live, "{:?}", control.exit);
    let read = ends(&control);
    assert_eq!(read.len(), 3, "premise: one read of each unit alone");
    assert!(
        read.windows(2).all(|pair| pair[1] - pair[0] == 3 * STEP_US),
        "premise: each read of a unit alone takes 15 s: {read:?}"
    );
    let until = control.started.expect("the attempt's start") + PROGRESS_US;
    let behind = until - read[1] - STEP_US;
    let late = run(behind);
    assert_eq!(
        ends(&late),
        [read[0] + behind, read[1] + behind, read[2] + behind],
        "the read under way at the deadline is drained"
    );
    assert!(read[1] + behind < until && until < read[2] + behind);
    assert!(
        matches!(late.exit, Some(Exit::Held { .. })),
        "{:?}",
        late.exit
    );
    assert_eq!(late.verdict, Some(Verdict::Hold(Held::Cause)));
    let last = late.last.expect("the final status");
    assert_eq!((last.phase, last.ended), (Phase::Held, Some(Ended::Held)));
    let end = late.turns.last().expect("the last turn").at;
    assert!(
        end <= until + RESTART_GRACE_US,
        "the start holds at {end}, and its bound is {until}"
    );
    let earlier = run(behind - 5 * STEP_US);
    assert!(
        earlier.live,
        "a start whose reads alone end ahead of the bound opens: {:?}",
        earlier.exit
    );
}

#[test]
fn a_load_whose_reservation_reports_alone_complete_publishes_no_progress_status() {
    let risen = risen((None, false, true), pace(u64::MAX), Some(20));
    assert!(!risen.live);
    let (first, last) = (&risen.turns[2], risen.turns.last().expect("the last turn"));
    assert_eq!((first.reads, last.reads), (0, 0), "no read completed");
    assert!(
        last.reports >= first.reports + 10,
        "the Reports of the stall: {} then {}",
        first.reports,
        last.reports
    );
    assert_eq!(progress(&risen).len(), 0);
    let unhealthy = first_unhealthy(&risen).expect("the stalled load");
    assert!(
        unhealthy > WINDOW_US + RESTART_GRACE_US
            && unhealthy <= WINDOW_US + RESTART_GRACE_US + STEP_US,
        "{unhealthy}"
    );
}

#[test]
fn a_restart_behind_a_held_end_reads_held_while_its_load_completes_commands() {
    let risen = risen((Some(Ended::Held), false, true), pace(4), None);
    assert!(risen.live, "{:?}", risen.exit);
    let published = progress(&risen);
    assert!(published.len() >= 4, "{}", published.len());
    for (at, status) in &published {
        assert_eq!(status.ended, Some(Ended::Held), "{at}");
    }
    for turn in &risen.turns[1..] {
        assert!(!turn.healthy, "{}", turn.at);
    }
}

#[test]
fn a_held_end_replaces_a_progress_status_that_waits_in_the_cell() {
    use crate::storage::IO_UNIT;
    use crate::storage::device::DeviceStatus;
    use crate::storage::device::sim::{Captured, Fault};
    use crate::storage::warm_sim::{block_unit, region};
    let block_at = u64::from(block_unit(region())) * IO_UNIT as u64;
    let mut paced = pace(4);
    let unreadable = |turn: u64, control: &SimControl| {
        for event in &control.capture().events {
            if let Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } = *event
                && device.start() == block_at
            {
                let failed = Fault::Status(DeviceStatus::Kernel(-5));
                let _ = control.try_fault(token, failed);
            }
        }
        paced(turn, control);
    };
    let risen = risen((None, false, false), unreadable, None);
    assert!(
        matches!(risen.exit, Some(Exit::Held { .. })),
        "{:?}",
        risen.exit
    );
    let waited = (risen.turns.iter()).filter(|turn| turn.cell == Some(Phase::Recovering));
    assert!(waited.count() >= 4, "a progress status waited in the cell");
    let last = risen.last.expect("the final status");
    assert_eq!((last.phase, last.ended), (Phase::Held, Some(Ended::Held)));
    assert!(last.entry.is_some_and(|entry| entry.held_load()));
}

#[test]
fn a_failed_command_publishes_no_progress_status() {
    use crate::storage::device::DeviceStatus;
    use crate::storage::device::sim::Fault;
    let failing = |_: u64, control: &SimControl| {
        for held in control.held() {
            if held.operation == Operation::Read && !held.posted {
                let failed = Fault::Status(DeviceStatus::Kernel(-5));
                let _ = control.try_fault(held.token, failed);
            }
        }
    };
    let risen = risen((None, false, true), failing, None);
    assert!(
        matches!(risen.exit, Some(Exit::Held { .. })),
        "{:?}",
        risen.exit
    );
    let last = risen.turns.last().expect("the last turn");
    assert!(
        last.reads >= 1 && last.at > WINDOW_US + STATUS_US,
        "{}",
        last.reads
    );
    assert_eq!(progress(&risen).len(), 0);
}

#[test]
fn a_load_publishes_a_progress_status_at_599_s_behind_its_start_and_none_at_601_s() {
    const SECOND_US: u64 = 1_000_000;
    assert_eq!(PROGRESS_US, 600 * SECOND_US);
    let turn_at = |risen: &Risen, at: u64| {
        let turn = risen.turns.iter().position(|turn| turn.at == at);
        turn.unwrap_or_else(|| panic!("no turn at {at}"))
    };
    let healthy_at = |risen: &Risen, at: u64| risen.turns[turn_at(risen, at)].healthy;
    let reads_at = |risen: &Risen, at: u64| risen.turns[turn_at(risen, at)].reads;
    for (behind, published) in [(578 * SECOND_US, true), (580 * SECOND_US, false)] {
        let risen = risen_in(
            Turns { behind, ..PLAIN },
            (None, false, true),
            pace(4),
            None,
        );
        assert!(risen.live, "{:?}", risen.exit);
        let first_read = WINDOW_US + behind + 4 * STEP_US;
        let expected = if published { 599 } else { 601 };
        assert_eq!(first_read, expected * SECOND_US);
        let seen = (risen.turns.iter()).find(|turn| turn.reads > 0);
        assert_eq!(seen.map(|turn| turn.at), Some(first_read + STEP_US));
        let last = risen.turns.last().expect("the last turn");
        assert!(last.reads >= 4, "{} reads completed", last.reads);
        let taken = first_read + STEP_US;
        let statuses: Vec<u64> = progress(&risen).into_iter().map(|(at, _)| at).collect();
        if published {
            assert_eq!(statuses, [taken]);
            assert!(!healthy_at(&risen, first_read));
            assert!(healthy_at(&risen, taken));
            assert!(healthy_at(&risen, taken + RESTART_GRACE_US));
            let behind_the_bound = reads_at(&risen, taken + RESTART_GRACE_US);
            assert!(behind_the_bound > reads_at(&risen, taken));
            assert!(!healthy_at(&risen, taken + RESTART_GRACE_US + STEP_US));
        } else {
            assert_eq!(statuses, [0_u64; 0]);
            assert!(!healthy_at(&risen, taken));
            assert!(risen.turns[2..].iter().all(|turn| !turn.healthy));
        }
    }
}

#[test]
fn a_progress_status_the_held_cell_refused_is_published_at_the_next_turn() {
    let turns = Turns {
        holds: Some(8),
        ..PLAIN
    };
    let risen = risen_in(turns, (None, false, true), pace(8), None);
    assert!(risen.live, "{:?}", risen.exit);
    let first_read = WINDOW_US + 8 * STEP_US;
    let seen = (risen.turns.iter()).find(|turn| turn.reads > 0);
    assert_eq!(seen.map(|turn| turn.at), Some(first_read + STEP_US));
    let (first_status, _) = *progress(&risen).first().expect("a progress status");
    assert_eq!(first_status, first_read + 2 * STEP_US);
    let second_read = WINDOW_US + 16 * STEP_US;
    assert!(first_status < second_read);
}

#[test]
fn a_load_that_completes_a_command_each_quarter_second_publishes_once_a_status_period() {
    let turns = Turns {
        step: STATUS_US / 4,
        ..PLAIN
    };
    let risen = risen_in(turns, (None, false, true), pace(1), None);
    assert!(risen.live, "{:?}", risen.exit);
    let last = risen.turns.last().expect("the last turn");
    let published: Vec<u64> = progress(&risen).into_iter().map(|(at, _)| at).collect();
    assert!(published.len() >= 2, "{published:?}");
    assert!(last.reads > published.len(), "{published:?}");
    let gaps = published.windows(2).map(|pair| pair[1] - pair[0]);
    assert!(gaps.clone().all(|gap| gap >= STATUS_US), "{published:?}");
}
