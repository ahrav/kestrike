use super::*;

const HOSTS: u64 = 12;

type Starts = Vec<(usize, u32)>;

fn zone(shards: u32, per_window: u32) -> Cell {
    let mut config = config_of(shards as usize);
    config.attach_starts_per_window = per_window;
    let mut cell = Cell::with(HOSTS, shards, true, config.validate().unwrap());
    cell.fixture.waiting = true;
    cell.run_until(400, Cell::designated);
    for _ in 0..70 {
        cell.tick();
    }
    cell
}

fn stop_every_wait(cell: &mut Cell, shards: u32) {
    for shard in 1..=shards {
        for number in 1..=HOSTS {
            cell.fixture.stopped.insert((number, shard));
        }
    }
}

fn starts(cell: &mut Cell, ticks: usize) -> Starts {
    let mut seen = Vec::new();
    for at in 0..ticks {
        let (survey, _) = cell.tick();
        let started = survey.plan().starts.iter();
        seen.extend(started.map(|&(shard, ..)| (at, shard.get())));
    }
    seen
}

fn at_tick(at: usize, shards: std::ops::RangeInclusive<u32>) -> Starts {
    shards.map(|shard| (at, shard)).collect()
}

#[test]
fn a_lone_silent_shard_takes_its_turns_inside_the_share() {
    let mut cell = zone(1, 16);
    stop_every_wait(&mut cell, 1);
    let turns: Vec<usize> = (starts(&mut cell, 200).iter()).map(|&(at, _)| at).collect();
    assert_eq!(turns, [9, 23, 37]);
}

fn lost_standby_s_start(silent: u32) -> (Starts, Option<(usize, u32)>) {
    let mut cell = zone(10, 8);
    stop_every_wait(&mut cell, silent);
    let before = starts(&mut cell, 50);
    let lost = cell.shard(7).standby.unwrap();
    let named = |cell: &Cell, number: u32| cell.shard(number).standby == Some(lost);
    let needs: Vec<u32> = (1..=10).filter(|&number| named(&cell, number)).collect();
    assert_eq!(needs, [7]);
    cell.lose(lost.get());
    (before, starts(&mut cell, 30).first().copied())
}

#[test]
fn a_lost_host_s_need_gets_its_start_beside_four_silent_shards_as_with_none() {
    let (before, beside) = lost_standby_s_start(4);
    assert_eq!(before, at_tick(9, 1..=4), "half of the window of eight");
    let (none, alone) = lost_standby_s_start(0);
    assert_eq!((none, alone), (Vec::new(), Some((6, 7))));
    assert_eq!(beside, alone);
}

#[test]
fn a_zone_whose_standbys_all_stop_keeps_the_whole_window_while_its_successors_wait() {
    let mut cell = zone(10, 8);
    let stopped: Vec<Host> = (1..=10)
        .map(|shard| cell.shard(shard).standby.unwrap())
        .collect();
    for (shard, standby) in (1..=10).zip(&stopped) {
        cell.fixture.stopped.insert((standby.get(), shard));
    }
    let wave = [at_tick(9, 1..=4), at_tick(13, 5..=8)].concat();
    assert_eq!(starts(&mut cell, 60), wave);
    let succeeded = |shard: u32| cell.shard(shard).standby != Some(stopped[shard as usize - 1]);
    let moved: Vec<u32> = (1..=10).filter(|&shard| succeeded(shard)).collect();
    assert_eq!(moved, [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn at_a_window_of_one_each_silent_shard_takes_its_turn_ahead_of_a_second_turn() {
    let mut cell = zone(3, 1);
    stop_every_wait(&mut cell, 3);
    let turns: Vec<u32> = (starts(&mut cell, 200).iter())
        .map(|&(_, shard)| shard)
        .collect();
    assert_eq!(turns[..3], [1, 2, 3], "{turns:?}");
}

fn stalled_standby_s_start(silent: u32) -> Option<usize> {
    let mut cell = zone(10, 8);
    stop_every_wait(&mut cell, silent);
    starts(&mut cell, 12);
    let owner = cell.shard(7).owner;
    cell.lose(owner.get());
    let seen = starts(&mut cell, 40);
    let own = seen.iter().find(|&&(_, shard)| shard == 7);
    own.map(|&(at, _)| at)
}

#[test]
fn a_lost_owner_s_stalled_standby_takes_its_start_from_the_share_the_silent_shards_hold() {
    assert_eq!(stalled_standby_s_start(0), Some(22));
    assert_eq!(stalled_standby_s_start(4), None);
}
