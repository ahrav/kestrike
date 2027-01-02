use super::*;

const HALTED: Read = (State::Halted, Some(Reason::ProgressUnverified));

/// The restarts of the running wave past host `lands`, none of whose owners came back when the wave halted.
fn lost(run: &mut Return, lands: u64) -> Vec<Action> {
    let mut lost = Vec::new();
    loop {
        let landing = std::mem::take(&mut run.landing).into_iter();
        let (back, gone): (Vec<_>, Vec<_>) = landing.partition(|action| action.host.get() <= lands);
        for action in &gone {
            Shape::Starting.leaves(&mut run.world, action.shard.0);
        }
        run.landing = back;
        lost.extend(gone);
        if run.last.0 == State::Halted {
            assert_eq!(run.last, HALTED);
            return lost;
        }
        run.tick(Vec::new());
    }
}

fn gives_up(run: &mut Return, rows: &[Action]) {
    let abandon = |action: &Action| Command::Abandon { id: action.id };
    run.tick(rows.iter().map(abandon).collect());
}

/// Release 1 took host 1, and host 1 + `hosts` / 2 beside it runs the build as well. The restart is abandoned.
fn given_up(hosts: u64, cap: u32) -> (Return, Action) {
    let mut run = Return::new(hosts, cap, 1);
    run.world
        .hosts
        .get_mut(&host(1 + hosts / 2))
        .unwrap()
        .digest = Some(NEW);
    run.tick(vec![start(A, release(1, NEW))]);
    let rows = lost(&mut run, 0);
    gives_up(&mut run, &rows);
    assert_eq!((rows.len(), rows[0].host), (1, host(1)));
    (run, rows[0])
}

fn back(id: u64, colors: [Color; 2]) -> Command {
    let release = Release {
        colors: colors.to_vec(),
        ..release(id, OLD)
    };
    rollback(colors[0], release)
}

fn charged(run: &mut Return, number: u64) -> bool {
    let flight = run.gate.flight(&run.world.observation());
    flight.hosts.contains(&host(number)) && !flight.rolls.contains(&host(number))
}

fn serves_at_the_admitted_tenure(run: &mut Return, action: &Action) {
    let record = run.world.records[&action.shard.0];
    assert_eq!(
        (record.generation, record.attempts),
        (action.shard.1, action.shard.2)
    );
    run.world
        .entries
        .insert(record.shard, serving_entry(&record));
}

#[test]
fn an_abandoned_restart_holds_its_host_in_the_flight_until_its_owner_has_stayed_out_for_the_bound()
{
    for (cap, out) in [(1, true), (2, true), (1, false), (2, false)] {
        let name = format!("cap {cap}, the owner is out: {out}");
        let (mut run, action) = given_up(8, cap);
        run.tick(Vec::new());
        serves_at_the_admitted_tenure(&mut run, &action);
        run.tick(vec![back(2, [B, A])]);
        let begun = run.ticks;
        if out {
            Shape::Starting.leaves(&mut run.world, shard(1));
        }
        run.until(begun + BOUND_TICKS);
        assert!(charged(&mut run, 1), "{name}, inside the bound");
        let took = |run: &Return| run.admitted[1..].iter().any(|(_, number)| *number == 5);
        assert!(!took(&run), "{name}: {:?}", run.admitted);
        assert!(
            cap == 2 || run.admitted.len() == 1,
            "{name}: {:?}",
            run.admitted
        );
        run.tick(Vec::new());
        assert_eq!((took(&run), charged(&mut run, 1)), (out, !out), "{name}");
        run.until(begun + 3 * BOUND_TICKS);
        assert_eq!((took(&run), charged(&mut run, 1)), (out, !out), "{name}");
        assert!(
            cap == 2 || out || run.admitted.len() == 1,
            "{name}: {:?}",
            run.admitted
        );
        if out {
            Shape::Silent.leaves(&mut run.world, shard(1));
            assert!(charged(&mut run, 1), "{name}, and then the host is silent");
        }
    }
}

#[test]
fn an_abandoned_restart_keeps_its_place_where_its_owner_is_out_and_another_reading_speaks_for_it() {
    let busy = (State::Verifying, Some(Reason::Busy));
    let rows: [(Arrange, Read); 5] = [
        (
            ("no standby named", |world| {
                world.records.get_mut(&shard(1)).unwrap().standby = None;
            }),
            busy,
        ),
        (
            ("an exit in progress", |world| {
                let operation = ExitOperation::new([7; 16]).unwrap();
                world.entry(1).exit = exit(operation, ExitStatus::Draining);
            }),
            OWNERLESS,
        ),
        (
            ("a flip asked for", |world| world.entry(1).flip = true),
            busy,
        ),
        (
            ("a replacement under way", |world| {
                let phase = crate::failover::loss::Phase::Issued;
                let row = (ShardState::Replacing { phase }, None);
                world.states.insert(shard(1), row);
            }),
            busy,
        ),
        (
            ("a held replacement", |world| {
                world
                    .states
                    .insert(shard(1), (ShardState::ReplacementHeld, None));
            }),
            (State::Halted, Some(Reason::ReplacementHeld)),
        ),
    ];
    for ((name, arrange), read) in rows {
        let (mut run, _) = given_up(8, 1);
        arrange(&mut run.world);
        run.tick(vec![back(2, [A, B])]);
        run.until(run.ticks + 3 * BOUND_TICKS);
        assert!(charged(&mut run, 1), "{name}");
        assert_eq!((run.last, run.admitted.len()), (read, 1), "{name}");
    }
}

#[test]
fn a_copy_beside_an_abandoned_restart_waits_where_the_owner_that_was_out_serves_at_its_tenure() {
    for (cap, refused) in [(1, Reason::HostCap), (2, Reason::OwnerInFlight)] {
        let (mut run, action) = given_up(8, cap);
        run.tick(vec![back(2, [B, A])]);
        while run.landing.iter().all(|action| action.host != host(5)) {
            assert!(run.ticks < 8 * BOUND_TICKS, "cap {cap}: {:?}", run.last);
            run.tick(Vec::new());
        }
        let copies = std::mem::take(&mut run.landing);
        let copy = copies
            .iter()
            .find(|action| action.host == host(5))
            .unwrap()
            .id;
        let read = |run: &mut Return| run.gate.deliverable(copy, &run.world.observation());
        assert_eq!(read(&mut run), Ok(()), "cap {cap}, the owner is out");
        serves_at_the_admitted_tenure(&mut run, &action);
        assert_eq!(
            read(&mut run),
            Err(refused),
            "cap {cap}, on the tick it serves"
        );
        run.tick(Vec::new());
        assert_eq!(read(&mut run), Err(refused), "cap {cap}, one tick behind");
        Shape::Starting.leaves(&mut run.world, shard(1));
        run.tick(Vec::new());
        assert_eq!(
            read(&mut run),
            Err(refused),
            "cap {cap}, out again inside the bound"
        );
    }
}

#[test]
fn a_host_whose_standby_waits_on_the_host_of_an_abandoned_restart_keeps_each_refusal_of_its_own() {
    let rows: [(Arrange, bool); 5] = [
        (
            ("a standby that waits on an unhealthy host", |world| {
                standby::sickens(world, 1)
            }),
            true,
        ),
        (
            ("no wait entry", |world| world.unlisted.push(shard(5))),
            false,
        ),
        (
            ("no enrolled attach", |world| {
                world.unenrolled.push(shard(5))
            }),
            false,
        ),
        (
            ("a silent standby", |world| {
                let row = (ShardState::StandbySilent, Some(Blocker::StandbySilent));
                world.states.insert(shard(5), row);
            }),
            false,
        ),
        (
            ("a record that no host can complete on", |world| {
                world.completable.insert(shard(5), Some(false));
            }),
            false,
        ),
    ];
    for ((name, arrange), goes) in rows {
        let (mut run, _) = given_up(8, 2);
        arrange(&mut run.world);
        run.tick(vec![back(2, [B, A])]);
        run.until(run.ticks + 3 * BOUND_TICKS);
        assert!(!charged(&mut run, 1), "{name}");
        let took = run.admitted.iter().any(|(_, number)| *number == 5);
        assert_eq!(took, goes, "{name}: {:?}, {:?}", run.admitted, run.last);
    }
}

#[test]
fn stacked_rollbacks_let_no_more_hosts_out_of_the_flight_than_one_wave_s_cap() {
    for cap in [1, 3] {
        let mut run = Return::new(16, cap, 1);
        run.tick(vec![start(A, release(1, NEW))]);
        let forward = lost(&mut run, 1);
        gives_up(&mut run, &forward);
        run.tick(vec![back(2, [A, B])]);
        let returned = lost(&mut run, 1);
        gives_up(&mut run, &returned);
        let mut rows: Vec<u64> = forward
            .iter()
            .chain(&returned)
            .map(|row| row.host.get())
            .collect();
        rows.sort_unstable();
        rows.dedup();
        assert_eq!(rows.len(), 2 * cap as usize, "cap {cap}: {rows:?}");
        run.tick(vec![back(3, [A, B])]);
        let mut most = 0;
        for _ in 0..4 * BOUND_TICKS {
            run.tick(Vec::new());
            let free = rows
                .iter()
                .filter(|number| !charged(&mut run, **number))
                .count();
            most = most.max(free);
        }
        assert_eq!(most, cap as usize, "cap {cap}");
        assert_eq!(run.last, OWNERLESS, "cap {cap}");
    }
}

#[test]
fn a_gate_that_took_the_record_counts_an_abandoned_restart_for_a_bound_of_its_own_and_one_over_the_log_for_good()
 {
    for record in [true, false] {
        let (mut run, action) = given_up(8, 2);
        run.tick(vec![back(2, [B, A])]);
        run.until(run.ticks + BOUND_TICKS + 1);
        assert!(!charged(&mut run, 1), "ahead of the loss");
        run.landing.clear();
        run.succeed_by(record, run.world.now_us + TICK_US);
        if !record {
            let standing: Vec<Action> = run.gate.unreleased().copied().collect();
            assert!(standing.iter().any(|row| row.id == action.id));
            run.tick(Vec::new());
            gives_up(&mut run, &standing);
        }
        let id = 2 + u64::from(!record);
        run.tick(vec![back(id, [B, A])]);
        let taken = run.ticks;
        run.until(taken + BOUND_TICKS - 1);
        assert!(
            charged(&mut run, 1),
            "record {record}, inside its own bound"
        );
        run.until(taken + BOUND_TICKS);
        assert_eq!(charged(&mut run, 1), !record, "record {record}, at its end");
        run.until(taken + 2 * BOUND_TICKS);
        assert_eq!(
            charged(&mut run, 1),
            !record,
            "record {record}: {:?}",
            run.last
        );
    }
}

#[test]
fn a_wave_that_only_the_host_of_an_abandoned_restart_keeps_from_its_end_holds_and_names_it() {
    for cap in [1, 2] {
        let (mut run, action) = given_up(8, cap);
        run.tick(vec![back(2, [A, B])]);
        let end = run.ticks + BOUND_TICKS + 12 * WINDOW_TICKS;
        while run.ticks < end {
            run.tick(Vec::new());
            let going = run.gate.unreleased().next().is_some();
            assert!(
                !going || run.last != OWNERLESS,
                "cap {cap}: {:?}",
                run.admitted
            );
        }
        assert_eq!(run.last, OWNERLESS, "cap {cap}: {:?}", run.admitted);
        let named: Vec<Host> = run.gate.abandoned().map(|row| row.host).collect();
        assert_eq!(
            (named, run.admitted.len()),
            (vec![action.host], 4),
            "cap {cap}"
        );
        Shape::Starting.returns(&mut run.world, shard(1));
        run.until(run.ticks + 8 * WINDOW_TICKS);
        assert_eq!(run.last, (State::Done, None), "cap {cap}");
    }
}
