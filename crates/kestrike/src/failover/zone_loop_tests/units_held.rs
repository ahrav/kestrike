use crate::failover::records::Host;

use super::actuate::{Cell, fence, relist, shard};
use super::config::config_of;
use super::directory::shard_entry;

const HOSTS: u64 = 12;
const SERVED: u32 = 6;

/// Six shards whose owners fenced their generation hold their standbys, and `stuck` more, whose owners never
/// fenced theirs, have joined the directory behind them.
fn settled(stuck: u32) -> Cell {
    let bounds = config_of(16).validate().unwrap();
    let mut cell = Cell::with(HOSTS, SERVED + stuck, false, bounds);
    for number in 1..=SERVED {
        fence(cell.store(), number);
    }
    relist(&mut cell, |shards| {
        shards.retain(|entry| (1..=SERVED).any(|number| entry.shard == shard(number)));
    });
    cell.run_until(300, |cell| {
        (1..=SERVED).all(|number| cell.shard(number).standby.is_some())
    });
    relist(&mut cell, |shards| {
        shards.extend((SERVED + 1..=SERVED + stuck).map(shard_entry));
    });
    for _ in 0..12 {
        cell.tick();
    }
    cell
}

/// The tick on which each shard that named the lost standby's host names another host, in 200 ticks.
fn replaced(stuck: u32) -> Vec<Option<usize>> {
    let mut cell = settled(stuck);
    let lost: Host = cell.shard(1).standby.unwrap();
    let exposed: Vec<u32> = (1..=SERVED)
        .filter(|number| cell.shard(*number).standby == Some(lost))
        .collect();
    cell.lose(lost.get());
    let mut named = vec![None; exposed.len()];
    for tick in 1..=200 {
        cell.tick();
        for (slot, number) in named.iter_mut().zip(&exposed) {
            let standby = cell.shard(*number).standby;
            if slot.is_none() && standby.is_some_and(|host| host != lost) {
                *slot = Some(tick);
            }
        }
    }
    named
}

#[test]
fn a_shard_whose_standby_s_host_ends_gets_another_beside_four_shards_whose_owner_never_fences() {
    let three = replaced(3);
    assert!(three.iter().all(Option::is_some), "{three:?}");
    assert_eq!(replaced(4), three);
}
