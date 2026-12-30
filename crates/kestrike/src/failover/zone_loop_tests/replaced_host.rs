//! Hosts are lost and replaced one at a time, at the loop's default rates. The shards of a lost host stay with the
//! standbys that took them over, so its replacement owns none and holds standby roles alone.

use crate::failover::sim::host;
use crate::failover::zone_loop::config::ZoneConfig;
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{Instance, InstanceState, StatusCheck};

use super::actuate::Cell;
use super::config::config_of;
use super::directory::{entry, instance};
use super::spread::{Spread, left, live, lose, settle, wait};

/// The replacements are numbered from here on.
const FRESH: u64 = 101;

/// `old` reads retired and `fresh`, an empty host in its partition and color, joins the zone.
fn replace(cell: &mut Cell, old: u64, fresh: u64) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    let gone = (listing.hosts.iter_mut()).find(|row| row.host == host(old));
    let gone = gone.unwrap();
    gone.state = DirectoryState::Retired;
    let mut joined = entry(fresh, 0);
    joined.placement = gone.placement;
    listing.hosts.push(joined);
    cell.fixture.listing = Some(listing);
    cell.fixture.world.instances.push(Instance {
        instance: instance(fresh),
        state: InstanceState::Running,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    });
    // The fixture publishes a report for each number up to `hosts` that is not silent.
    let unlisted = cell.fixture.hosts + 1..fresh;
    cell.silent.extend(unlisted);
    cell.fixture.hosts = fresh;
    let build = cell.fixture.digests[&old];
    cell.fixture.digests.insert(fresh, build);
    cell.fixture.reboot(fresh);
}

/// The zone behind the loss and the replacement of each host of `lost` in turn, and the shards that each replacement
/// leaves with no standby. The zone holds one host a color above the fewest whose roles hold its shards.
fn replaced(hosts: u64, lost: &[u64], change: impl Fn(&mut ZoneConfig)) -> (Cell, Vec<usize>) {
    let (partitions, colors) = (4, 2);
    let shards = 10 * (hosts / colors - 1) as u32;
    let zone = Spread {
        hosts,
        partitions,
        colors,
    };
    let mut cell = zone.settled(shards, &change);
    let mut config = config_of(shards as usize);
    change(&mut config);
    cell.bounds = config.validate().unwrap();
    cell.restart();
    wait(&mut cell, 100);
    let mut counts = Vec::new();
    for (&old, fresh) in lost.iter().zip(FRESH..) {
        lose(&mut cell, &[old]);
        replace(&mut cell, old, fresh);
        wait(&mut cell, 6);
        settle(&mut cell);
        counts.push(left(&cell));
    }
    (cell, counts)
}

const IN_TURN: [u64; 5] = [1, 2, 3, 4, 5];

#[test]
fn each_shard_keeps_a_standby_while_hosts_that_own_none_replace_others() {
    let (_, left) = replaced(12, &IN_TURN, |_| {});
    assert_eq!(left, [0; 5]);
}

/// A limit of 6 of a host's 10 roles leaves 4 of each replacement's empty, the control of the case above.
#[test]
fn a_standby_limit_below_the_roles_of_a_host_leaves_shards_with_no_standby_there() {
    let (_, left) = replaced(12, &IN_TURN, |config| config.standbys_per_host_max = 6);
    assert_eq!(left, [0, 0, 0, 0, 2]);
}

/// Behind these six replacements a limit of 6 leaves shard 33 as its owner's one shard with no standby and no host a
/// place for it, so the owner's loss leaves the shard with no owner for as long as the other hosts run.
#[test]
fn each_shard_of_a_host_lost_behind_six_replacements_gets_an_owner_again() {
    let (mut cell, _) = replaced(24, &[5, 12, 8, 1, 22, 10], |_| {});
    let lost = cell.shard(33).owner;
    let shards = 1..=cell.fixture.shards;
    let owned: Vec<u32> = shards.filter(|&n| cell.shard(n).owner == lost).collect();
    lose(&mut cell, &[lost.get()]);
    wait(&mut cell, 200);
    let down = |&n: &u32| !live(&cell, cell.shard(n).owner);
    let unowned: Vec<u32> = owned.into_iter().filter(down).collect();
    assert_eq!(unowned, Vec::<u32>::new());
}
