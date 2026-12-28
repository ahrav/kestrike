//! Counts, over the zone loop's own double, the shards that a zone leaves with no standby once hosts have been lost and
//! replaced one at a time, by the zone's hosts. A replacement host owns no shard, so `standbys_per_host_max` bounds
//! its roles below `host_roles_max`.

use std::collections::BTreeMap;

use crate::failover::arbiter::Partition;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{Instance, InstanceState, StatusCheck};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Key;

use super::actuate::{Cell, census_of, owner, shard};
use super::config::config_of;
use super::directory::{entry, instance};
use super::outside_zone_size::across;
use super::spread::{Spread, left, live, lose, records, settle, wait};

/// The hosts that replace others are numbered from here on.
const FRESH: u64 = 101;

/// [`join`], and the loop then places standbys until it places no more.
pub(super) fn replace(cell: &mut Cell, old: u64, fresh: u64) {
    join(cell, old, fresh);
    // The loop reads a joined host live from its second report on, and the settling counts no change before.
    (0..6).for_each(|_| drop(cell.tick()));
    settle(cell);
}

/// `old` reads retired and `fresh`, an empty host in its partition and color, joins the zone.
pub(super) fn join(cell: &mut Cell, old: u64, fresh: u64) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    let at = listing.hosts.iter().position(|row| row.host == host(old));
    let at = at.unwrap();
    let mut row = entry(fresh, 0);
    row.placement = listing.hosts[at].placement;
    listing.hosts[at].state = DirectoryState::Retired;
    listing.hosts.push(row);
    cell.fixture.listing = Some(listing);
    cell.fixture.world.instances.push(Instance {
        instance: instance(fresh),
        state: InstanceState::Running,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    });
    for number in cell.fixture.hosts + 1..fresh {
        if !cell.silent.contains(&number) {
            cell.silent.push(number);
        }
    }
    let build = cell.fixture.digests[&1];
    cell.fixture.digests.insert(fresh, build);
    cell.fixture.reboot(fresh);
    cell.fixture.hosts = fresh;
    cell.silent.retain(|&number| number != fresh);
}

/// The roles of each live host: the shards it owns, and those it stands by for.
fn roles(cell: &Cell) -> BTreeMap<Host, (usize, usize)> {
    let mut roles = BTreeMap::new();
    let listing = cell.fixture.listing.as_ref().unwrap();
    for row in listing.hosts.iter().filter(|row| live(cell, row.host)) {
        roles.insert(row.host, (0, 0));
    }
    for (_, record) in records(cell) {
        if let Some(held) = roles.get_mut(&record.owner) {
            held.0 += 1;
        }
        if let Some(held) = record.standby.and_then(|named| roles.get_mut(&named)) {
            held.1 += 1;
        }
    }
    roles
}

#[derive(Debug, Clone, Copy)]
struct Life {
    zone: Spread,
    shards: u32,
    /// `standbys_per_host_max`.
    cap: u32,
    rounds: u64,
    /// Draws the host that each round loses, or 0 for the zone's first hosts in turn.
    seed: u64,
    /// Whether the loop runs the rounds at its default rates and not at the raised ones of the first placement.
    shipped: bool,
    /// The shards handed to each replacement host once it stands by for them.
    handed: usize,
}

/// What a zone reads behind each round: the shards with no standby, the live hosts' free roles in all, the hosts
/// that own no shard, and the most shards of the lost host that one host took over.
#[derive(Debug, Clone, Copy)]
struct Read {
    left: usize,
    free: usize,
    empty: usize,
    taken: usize,
}

fn read(cell: &Cell, taken: usize) -> Read {
    let roles = roles(cell);
    Read {
        left: left(cell),
        free: roles
            .values()
            .map(|(owned, named)| 10 - owned - named)
            .sum(),
        empty: roles.values().filter(|(owned, _)| *owned == 0).count(),
        taken,
    }
}

/// The most shards of `owner` that one host stands by for.
fn most_taken(cell: &Cell, owner: Host) -> usize {
    let mut by = BTreeMap::new();
    for (_, record) in records(cell).filter(|(_, record)| record.owner == owner) {
        *by.entry(record.standby).or_insert(0) += 1;
    }
    by.into_values().max().unwrap_or(0)
}

/// Moves up to `count` shards to `fresh`, their standby, each from the live host that holds the most roles, and lets
/// the loop take the old owners' attaches back and place standbys.
fn hand_to(cell: &mut Cell, fresh: Host, count: usize) {
    for _ in 0..count {
        let held = roles(cell);
        let of = |host: &Host| held.get(host).map_or(0, |(owned, named)| owned + named);
        let ready = records(cell).filter(|(number, record)| {
            let enrolled = cell.volume(*number).enrolled(fresh).is_some();
            record.standby == Some(fresh) && live(cell, record.owner) && enrolled
        });
        let Some((number, record)) = ready.max_by_key(|(_, record)| of(&record.owner)) else {
            return;
        };
        let mut client = owner(cell.store());
        let read = client
            .read::<ShardRecord>(Key::Shard(shard(number)))
            .unwrap();
        client.take_over(&read, Target::of(&record), fresh).unwrap();
        for _ in 0..80 {
            cell.tick();
            if left(cell) == 0 {
                break;
            }
        }
    }
}

fn lived(life: &Life) -> (Cell, Vec<Read>) {
    let mut cell = life.zone.settled(life.shards, |config| {
        config.standbys_per_host_max = life.cap;
    });
    if life.shipped {
        let mut config = config_of(life.shards as usize);
        config.standbys_per_host_max = life.cap;
        cell.bounds = config.validate().unwrap();
        cell.restart();
        wait(&mut cell, 100);
    }
    let mut reads = vec![read(&cell, 0)];
    let mut draws = SplitMix64::new(life.seed);
    for round in 0..life.rounds {
        let hosts: Vec<Host> = roles(&cell).into_keys().collect();
        let old = match life.seed {
            0 => host(round + 1),
            _ => hosts[draws.below(hosts.len() as u64) as usize],
        };
        let taken = most_taken(&cell, old);
        lose(&mut cell, &[old.get()]);
        replace(&mut cell, old.get(), FRESH + round);
        hand_to(&mut cell, host(FRESH + round), life.handed);
        reads.push(read(&cell, taken));
    }
    (cell, reads)
}

/// Loses the owner of a shard that has no standby and returns the ticks to a live owner of each of its shards, those
/// with no standby first; a shard that has none in `ticks` ticks reads 0.
fn next_loss(cell: &mut Cell, ticks: usize) -> Option<(Vec<usize>, Vec<usize>)> {
    let bare = |record: &ShardRecord| record.standby.is_none();
    let lost = records(cell).find(|(_, record)| bare(record))?.1.owner;
    let of = records(cell).filter(|(_, record)| record.owner == lost);
    let shards: Vec<(u32, bool)> = of.map(|(number, record)| (number, bare(&record))).collect();
    let mut taken: BTreeMap<u32, usize> = BTreeMap::new();
    cell.lose(lost.get());
    for tick in 1..=ticks {
        wait(cell, 1);
        for (number, _) in &shards {
            if live(cell, cell.shard(*number).owner) {
                taken.entry(*number).or_insert(tick);
            }
        }
    }
    let read = |wanted: bool| {
        let of = shards.iter().filter(|(_, bare)| *bare == wanted);
        of.map(|(number, _)| taken.get(number).copied().unwrap_or(0))
            .collect()
    };
    Some((read(true), read(false)))
}

fn line(life: &Life) -> String {
    let begun = std::time::Instant::now();
    let (mut cell, reads) = lived(life);
    let first = reads.iter().position(|read| read.left > 0);
    let bad = reads.iter().filter(|read| read.left > 0).count();
    let most = reads.iter().map(|read| read.left).max().unwrap();
    let all = |of: fn(&Read) -> usize| reads.iter().map(of).collect::<Vec<usize>>();
    let taken = reads.iter().map(|read| read.taken).max().unwrap();
    // The shards with no standby once 200 more ticks lose no host.
    wait(&mut cell, 200);
    let kept = left(&cell);
    let next = next_loss(&mut cell, 270);
    format!(
        "LIFE\thosts {}\tpartitions {}\tcolors {}\tshards {}\tcap {}\thanded {}\tseed {}\tfirst {first:?}\trounds with some {bad} of {}\tmost {most}\tone host took {taken}\tleft {:?}\tfree roles {:?}\thosts that own none {:?}\t200 ticks later {kept}\tticks to an owner behind the next loss, no standby and standby: {next:?}\t{} ms",
        life.zone.hosts,
        life.zone.partitions,
        life.zone.colors,
        life.shards,
        life.cap,
        life.handed,
        life.seed,
        reads.len() - 1,
        all(|read| read.left),
        all(|read| read.free),
        all(|read| read.empty),
        begun.elapsed().as_millis(),
    )
}

/// The rows of the file that `OZS_LIVES` names: `hosts partitions colors shards cap handed rounds seeds`, where
/// `seeds` 0 replaces the hosts in turn.
fn named_lives() -> Vec<Life> {
    let path = std::env::var("OZS_LIVES").expect("OZS_LIVES names the rows");
    let text = std::fs::read_to_string(path).unwrap();
    let mut lives = Vec::new();
    for row in text
        .lines()
        .filter(|row| !row.is_empty() && !row.starts_with('#'))
    {
        let words: Vec<u64> = row
            .split_whitespace()
            .map(|word| word.parse().unwrap())
            .collect();
        let [
            hosts,
            partitions,
            colors,
            shards,
            cap,
            handed,
            rounds,
            seeds,
        ] = words[..]
        else {
            panic!("a row of eight numbers: {row}");
        };
        for seed in seeds.min(1)..=seeds {
            lives.push(Life {
                zone: Spread {
                    hosts,
                    partitions,
                    colors,
                },
                shards: shards as u32,
                cap: cap as u32,
                shipped: std::env::var_os("OZS_SHIPPED").is_some(),
                handed: handed as usize,
                rounds,
                seed,
            });
        }
    }
    lives
}

#[test]
fn outside_replaced_hosts_of_the_rows() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    across(&named_lives(), line);
}

/// The sizing page's zone, 111 shards on 26 hosts of two colors, with its hosts replaced in turn.
fn page_s_zone(cap: u32) -> Life {
    Life {
        zone: Spread {
            hosts: 26,
            partitions: 4,
            colors: 2,
        },
        shards: 111,
        cap,
        rounds: 26,
        seed: 0,
        shipped: true,
        handed: 0,
    }
}

#[test]
fn outside_each_shard_keeps_a_standby_while_the_hosts_of_the_page_s_zone_are_replaced_in_turn() {
    let (_, reads) = lived(&page_s_zone(6));
    let left: Vec<usize> = reads.iter().map(|read| read.left).collect();
    assert_eq!(left, vec![0; 27], "{reads:?}");
}

/// The same hosts under a standby limit of the host's whole role limit: the control of the case above.
#[test]
fn outside_each_shard_keeps_a_standby_where_a_host_may_stand_by_for_as_many_shards_as_it_has_roles()
{
    let (_, reads) = lived(&page_s_zone(10));
    let left: Vec<usize> = reads.iter().map(|read| read.left).collect();
    assert_eq!(left, vec![0; 27], "{reads:?}");
}

/// 110 shards on 24 hosts, one host a color above the fewest that hold them, six of which were lost and replaced one
/// at a time. The owner of a shard with no standby goes down, and each other host runs.
#[test]
fn outside_each_shard_of_a_host_lost_behind_six_replacements_gets_an_owner_again() {
    let life = Life {
        zone: Spread {
            hosts: 24,
            partitions: 4,
            colors: 2,
        },
        shards: 110,
        cap: 6,
        rounds: 6,
        seed: 9,
        shipped: true,
        handed: 0,
    };
    let (mut cell, reads) = lived(&life);
    wait(&mut cell, 200);
    let (bare, stood) = next_loss(&mut cell, 1_000).expect("a shard with no standby");
    let down = records(&cell).filter(|(_, record)| !live(&cell, record.owner));
    let down: Vec<u32> = down.map(|(number, _)| number).collect();
    let survey = cell.survey();
    let rows = survey.status().shards.iter();
    let named: Vec<String> = rows
        .filter(|row| down.contains(&row.shard.get()))
        .map(|row| format!("{:?} {:?}", row.state, row.blocker))
        .collect();
    let free = read(&cell, 0).free;
    assert_eq!(
        down,
        Vec::<u32>::new(),
        "{named:?} with {free} roles free; ticks to an owner {bare:?} and {stood:?}; {reads:?}"
    );
}

/// The most roles of one live host: the shards it owns, and those that name it standby or in their census entry.
fn most_roles(cell: &Cell) -> usize {
    let census = census_of(cell.store());
    let mut held: BTreeMap<Host, usize> = BTreeMap::new();
    for (_, record) in records(cell) {
        let slot = census.as_ref().and_then(|census| census.slot(record.shard));
        let mut named = vec![record.owner];
        named.extend(record.standby);
        named.extend(slot.map(|entry| entry.host));
        named.sort_unstable();
        named.dedup();
        for host in named.into_iter().filter(|&host| live(cell, host)) {
            *held.entry(host).or_default() += 1;
        }
    }
    held.into_values().max().unwrap_or(0)
}

/// What the loss of `lost` at once does: their shards, the most of them that one host takes over, the ticks to the last
/// takeover and to the last standby, the most roles that a live host held on any tick, and the shards left with no
/// live owner and with no standby once 140 ticks change neither count.
fn behind(cell: &mut Cell, lost: &[u64]) -> String {
    let gone = |host: Host| lost.contains(&host.get());
    let mut by: BTreeMap<Host, usize> = BTreeMap::new();
    let (mut owned, mut named) = (0, 0);
    for (_, record) in records(cell) {
        named += usize::from(record.standby.is_some_and(gone));
        if gone(record.owner) {
            owned += 1;
            if let Some(standby) = record.standby.filter(|&standby| !gone(standby)) {
                *by.entry(standby).or_default() += 1;
            }
        }
    }
    lost.iter().for_each(|&host| cell.lose(host));
    let down = |cell: &Cell| {
        let down = records(cell).filter(|(_, record)| !live(cell, record.owner));
        down.count()
    };
    let (mut held, mut still, mut tick) = ((down(cell), left(cell)), 0, 0);
    let (mut taken, mut stood, mut roles) = (0, 0, most_roles(cell));
    while held != (0, 0) && still < 140 {
        tick += 1;
        wait(cell, 1);
        let now = (down(cell), left(cell));
        if now.0 < held.0 {
            taken = tick;
        }
        if now.1 < held.1 {
            stood = tick;
        }
        still = if now == held { still + 1 } else { 0 };
        held = now;
        roles = roles.max(most_roles(cell));
    }
    format!(
        "owned {owned}\tnamed {named}\tone host took {}\tlast takeover {taken}\tlast standby {stood}\tmost roles {roles}\tno owner {}\tno standby {}",
        by.into_values().max().unwrap_or(0),
        held.0,
        held.1 - held.0,
    )
}

fn members(cell: &Cell, partition: u32) -> Vec<u64> {
    let listing = cell.fixture.listing.as_ref().unwrap();
    let of = listing.hosts.iter().filter(|row| {
        row.placement.partition == Partition(partition)
            && row.state == DirectoryState::Active
            && live(cell, row.host)
    });
    of.map(|row| row.host.get()).collect()
}

/// The lives of the file that `OZS_LIVES` names, each ended by the loss of one partition, and by the loss of a host
/// that owns no shard and stands by for the most, from a zone of its own each time.
#[test]
fn outside_replaced_hosts_and_then_a_lost_partition() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let mut lives = Vec::new();
    for life in named_lives() {
        lives.extend((0..=life.zone.partitions).map(|lost| (life, lost as u32)));
    }
    across(&lives, |(life, lost)| {
        let (mut cell, _) = lived(life);
        let ahead = left(&cell);
        let partition = u64::from(*lost) < life.zone.partitions;
        let hosts = if partition {
            members(&cell, *lost)
        } else {
            let roles = roles(&cell).into_iter();
            let idle = roles.filter(|(_, (owned, _))| *owned == 0);
            let most = idle.max_by_key(|(_, (_, named))| *named);
            most.map(|(host, _)| vec![host.get()]).unwrap_or_default()
        };
        let what = if partition { "partition" } else { "idle host" };
        format!(
            "PART\thosts {}\tpartitions {}\tcolors {}\tshards {}\tcap {}\trounds {}\tseed {}\t{what}\tlost {}\tbare ahead {ahead}\t{}",
            life.zone.hosts,
            life.zone.partitions,
            life.zone.colors,
            life.shards,
            life.cap,
            life.rounds,
            life.seed,
            hosts.len(),
            behind(&mut cell, &hosts),
        )
    });
}

/// One host is lost and its replacement takes attaches and never enrolls, at the loop's default rates: the shards with
/// no standby at each 20th tick, the tick on which none is left, and the most census entries that name that host.
#[test]
fn outside_a_replacement_that_never_enrolls() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let mut work = Vec::new();
    for (hosts, partitions) in [(12, 4), (24, 4), (26, 4), (48, 4), (48, 8)] {
        for cap in [6, 10] {
            for lost in [1, 2, 3, 4] {
                for sick in [false, true] {
                    work.push((hosts, partitions, cap, lost, sick));
                }
            }
        }
    }
    across(&work, |&(hosts, partitions, cap, lost, sick)| {
        let shards = if hosts == 26 {
            111
        } else {
            10 * (hosts / 2 - 1)
        };
        let life = Life {
            zone: Spread {
                hosts,
                partitions,
                colors: 2,
            },
            shards: shards as u32,
            cap,
            rounds: 0,
            seed: 0,
            shipped: true,
            handed: 0,
        };
        let (mut cell, _) = lived(&life);
        lose(&mut cell, &[lost]);
        let ahead = left(&cell);
        if sick {
            cell.unenrolled.push(FRESH);
        }
        join(&mut cell, lost, FRESH);
        let (mut reads, mut none, mut most) = (Vec::new(), None, 0);
        for tick in 1..=600 {
            wait(&mut cell, 1);
            let now = left(&cell);
            if tick % 20 == 0 {
                reads.push(now);
            }
            if now == 0 && none.is_none() {
                none = Some(tick);
            }
            let census = census_of(cell.store());
            let named = records(&cell).filter(|(_, record)| {
                let slot = census.as_ref().and_then(|census| census.slot(record.shard));
                slot.is_some_and(|entry| entry.host == host(FRESH))
            });
            most = most.max(named.count());
        }
        // A second host goes down then, and its shards' standbys take over.
        lose(&mut cell, &[lost + 4]);
        let behind = (0..600).position(|_| {
            wait(&mut cell, 1);
            left(&cell) == 0
        });
        format!(
            "SICK\thosts {hosts}\tpartitions {partitions}\tcap {cap}\tlost {lost}\tsick {sick}\tbare ahead {ahead}\tnone at {none:?}\tmost entries {most}\tthen none at {behind:?} of a further loss, left {}\t{reads:?}",
            left(&cell)
        )
    });
}
