//! Each placement partition contributes at most two suspects to a host's self-suspicion.

use super::*;

const ONE_PARTITION: [u64; 3] = [11, 12, 23];
const TWO_PARTITIONS: [u64; 3] = [11, 12, 14];

fn owned_by(owners: &[u64]) -> Vec<ShardRecord> {
    let numbered = owners.iter().zip(1..);
    numbered
        .map(|(&owner, shard)| record(shard, owner, 2))
        .collect()
}

fn silent_from_the_start(owners: [u64; 3]) -> (Vec<u32>, Vec<Option<RepairDemand>>, WatchCensus) {
    let mut w = watch(&owned_by(&owners));
    let (mut shards, mut demands) = (Vec::new(), Vec::new());
    for t in (1..=5).map(|n| n * H) {
        answer(&mut w, t - H, SILENT);
        demands.push(tick(&mut w, t));
        shards.extend(w.published().iter().map(|n| n.shard.get()));
    }
    shards.sort_unstable();
    (shards, demands, w.census())
}

#[test]
fn three_silent_owners_of_one_partition_are_nominated_and_three_of_two_partitions_stop_the_tick() {
    let (shards, demands, census) = silent_from_the_start(ONE_PARTITION);
    assert_eq!(demands, [None; 5], "hosts 11, 12 and 23 share partition 1");
    assert_eq!(shards, [1, 2, 3]);
    assert_eq!((census.suspected, census.suspect_left), (3, Some(0)));
    let detector = crate::failover::report::Detector::of(&census);
    let peers = crate::failover::report::Members::Known { used: 3, limit: 3 };
    assert_eq!((detector.peers, detector.self_suspect_us), (peers, Some(0)));

    let (shards, demands, census) = silent_from_the_start(TWO_PARTITIONS);
    let demand = |until| Some(RepairDemand { suspects: 3, until });
    assert_eq!(demands, [None, None, demand(50), demand(60), demand(70)]);
    assert_eq!(shards, NONE, "host 14 stands in partition 4");
    assert_eq!((census.suspected, census.suspect_left), (3, Some(20)));
}

fn one_silent_and_two_that_follow(owners: [u64; 3]) -> (Watch, Nominated) {
    let mut w = watch(&owned_by(&owners));
    let followers_through_window_4 = |n: u64| match n {
        1..=4 => vec![beat(owners[1], 7, n, &[]), beat(owners[2], 7, n, &[])],
        _ => Vec::new(),
    };
    let shards = run_observer(&mut w, (1, 4), true, &followers_through_window_4, &|_| {
        SILENT
    });
    assert_eq!(shards, [1]);
    let first = published(&w, 1);
    for t in [50, 60] {
        assert_eq!(tick(&mut w, t), None);
    }
    assert!(
        !valid(&w, &first, 66),
        "the votes issued at 30 count through 65"
    );
    assert!(stands(&w, &first, 66), "a lapsed quorum");
    (w, first)
}

#[test]
fn a_nomination_revalidates_and_stands_beside_three_silent_owners_of_one_partition() {
    let (mut w, first) = one_silent_and_two_that_follow(ONE_PARTITION);
    assert_eq!(tick(&mut w, 70), None, "three silent owners of partition 1");
    assert_eq!(w.census().suspected, 3);
    assert!(
        stands(&w, &first, 71),
        "the lapsed quorum stands for a report"
    );
    answer_one_class(&mut w, 70, &|_| SILENT);
    assert!(valid(&w, &first, 71), "votes issued at 70 revalidate it");
    assert_eq!(tick(&mut w, 80), None);
    let later: Vec<u32> = w.published().iter().map(|n| n.shard.get()).collect();
    assert_eq!(later, [2, 3]);

    let (mut w, first) = one_silent_and_two_that_follow(TWO_PARTITIONS);
    let demand = tick(&mut w, 70).expect("silent owners in partitions 1 and 4");
    assert_eq!(demand.suspects, 3);
    assert!(!stands(&w, &first, 71));
    answer_one_class(&mut w, 70, &|_| SILENT);
    assert!(!valid(&w, &first, 71));
}

type Demands = Vec<(u64, usize, u64)>;

fn returned_together(owners: &[u64], again: u64) -> (Demands, Vec<(u64, u32)>) {
    let mut w = watch(&owned_by(owners));
    let (mut demands, mut shards) = (Vec::new(), Vec::new());
    for n in 1..=12 {
        let t = n * H;
        for &owner in &owners[..3] {
            if n == 4 || (n > 4 && owner != again) {
                w.heartbeat(&beat(owner, 7, n, &[]), key, t - 5).unwrap();
            }
        }
        answer(&mut w, t - H, SILENT);
        if let Some(demand) = tick(&mut w, t) {
            demands.push((t, demand.suspects, demand.until));
        }
        shards.extend(w.published().iter().map(|n| (t, n.shard.get())));
    }
    (demands, shards)
}

#[test]
fn a_partition_of_three_that_returns_together_with_one_host_silent_again_starts_no_dwell() {
    let (demands, shards) = returned_together(&ONE_PARTITION, 23);
    assert_eq!(
        demands,
        [],
        "owners 11, 12 and 23 of partition 1 are heard at 35, and owner 23 never again"
    );
    assert_eq!(shards, [(60, 3)], "two windows stand empty behind owner 23");
}

#[test]
fn returned_suspects_of_one_partition_and_a_silent_owner_of_another_reach_the_threshold() {
    let (demands, shards) = returned_together(&[11, 12, 23, 14], 23);
    assert_eq!(
        demands,
        [(30, 4, 50), (40, 4, 60), (50, 4, 70), (60, 2, 70)],
        "the three owners heard at 35 count at 40 and 50, two for partition 1 beside owner 14"
    );
    assert_eq!(shards, [(90, 3), (90, 4)]);
}

fn moved(to: u32) -> Vec<(Host, Partition)> {
    let mut placed = placement();
    for entry in placed.iter_mut().filter(|(h, _)| *h == host(23)) {
        entry.1 = Partition(to);
    }
    placed
}

#[test]
fn a_suspect_counts_in_the_partition_of_the_last_accepted_sync() {
    let records = owned_by(&ONE_PARTITION);
    let mut w = watch(&records);
    for t in [10, 20, 30, 40] {
        assert_eq!(tick(&mut w, t), None, "three silent owners of partition 1");
    }
    assert_eq!(w.census().suspected, 3);
    w.sync(&records, &moved(6), 40).unwrap();
    assert_eq!(
        w.census().suspected,
        2,
        "the move opens a new observation of host 23"
    );
    let demands = [50, 60, 70].map(|t| tick(&mut w, t));
    let third = Some(RepairDemand {
        suspects: 3,
        until: 90,
    });
    assert_eq!(
        demands,
        [None, None, third],
        "host 23 reads silent in partition 6"
    );
}

fn run_one_window(
    w: &mut Watch,
    n: u64,
    beats: &[Vec<u8>],
    reading: Reading,
) -> (u64, Vec<u32>, Option<RepairDemand>) {
    let t = n * H;
    for bytes in beats {
        w.heartbeat(bytes, key, t - 5).unwrap();
    }
    answer_one_class(w, t - H, &|_| reading);
    let repair = tick(w, t);
    let shards = w.published().iter().map(|n| n.shard.get()).collect();
    (t, shards, repair)
}

#[test]
fn three_owners_of_one_partition_that_declare_and_fall_silent_pass_from_the_brake_to_nominations() {
    let mut w = watch(&owned_by(&[11, 12, 23, 14]));
    let three = |n: u64| vec![held(11, n), held(12, n), held(23, n), beat(14, 7, n, &[])];
    let (shards, repair) = run_one_class(&mut w, 5, &three, &|_| DECLARED);
    assert_eq!(
        (shards, repair),
        (vec![], None),
        "the brake holds three declarations of partition 1"
    );
    let ticks: Vec<_> = (6..=12)
        .map(|n| run_one_window(&mut w, n, &[beat(14, 7, n, &[])], SILENT))
        .collect();
    let mut expected: Vec<_> = (6..=12).map(|n| (n * H, vec![], None)).collect();
    expected[3].1 = vec![1, 2, 3];
    assert_eq!(
        ticks, expected,
        "the third empty close at 80 reads the three silent"
    );
}

#[test]
fn a_silent_partition_s_single_reach_shard_is_named_by_no_nomination() {
    let mut records = owned_by(&ONE_PARTITION);
    records.push(ShardRecord {
        standby: None,
        reach: crate::failover::records::Reach::Instance,
        ..record(4, 11, 2)
    });
    let mut w = watch(&records);
    let mut shards = Vec::new();
    for t in (1..=8).map(|n| n * H) {
        answer(&mut w, t - H, SILENT);
        assert_eq!(tick(&mut w, t), None);
        shards.extend(w.published().iter().map(|n| n.shard.get()));
    }
    shards.sort_unstable();
    assert_eq!(
        shards,
        [1, 2, 3],
        "the record of shard 4 names no standby, so no target of owner 11 holds it"
    );
}

fn silent_while(heard: fn(Host, u64) -> Option<u64>) -> Vec<Option<RepairDemand>> {
    let mut w = watch(&owned_by(&ONE_PARTITION));
    let mut demands = Vec::new();
    for t in (1..=5).map(|n| n * H) {
        answer(&mut w, t - H, SILENT);
        let heard = |h: Host| heard(h, t);
        demands.push(w.tick(t, clock(t), true, &heard).unwrap());
    }
    demands
}

#[test]
fn one_partition_adds_two_suspects_while_every_placed_host_outside_it_was_heard_within_d_windows() {
    let demand = |until| Some(RepairDemand { suspects: 3, until });
    let by_peers = [None, None, demand(50), demand(60), demand(70)];
    let inside = |h: Host| ONE_PARTITION.contains(&h.get());
    type Heard = fn(Host, u64) -> Option<u64>;
    let rows: [(&str, Heard, bool); 8] = [
        ("every host heard at the tick", |_, t| Some(t), true),
        (
            "no heartbeat of host 24, which no record names",
            |h, t| (h != host(24)).then_some(t),
            false,
        ),
        (
            "host 24 heard 29 before the tick",
            |h, t| {
                Some(if h == host(24) {
                    t.saturating_sub(29)
                } else {
                    t
                })
            },
            true,
        ),
        (
            "host 24 heard 30 before the tick, three windows",
            |h, t| {
                Some(if h == host(24) {
                    t.saturating_sub(30)
                } else {
                    t
                })
            },
            false,
        ),
        (
            "no heartbeat of host 21, a prober of partition 2",
            |h, t| (h != host(21)).then_some(t),
            false,
        ),
        (
            "no heartbeat of the observer itself",
            |h, t| (h != host(OWN)).then_some(t),
            true,
        ),
        (
            "no heartbeat of the three owners of partition 1",
            |h, t| (!ONE_PARTITION.contains(&h.get())).then_some(t),
            true,
        ),
        ("no heartbeat of any host", |_, _| None, false),
    ];
    assert!(inside(host(23)) && !inside(host(24)));
    for (name, heard, bounded) in rows {
        let expected = if bounded { [None; 5] } else { by_peers };
        assert_eq!(silent_while(heard), expected, "{name}");
    }
}

#[test]
fn a_refused_sync_between_two_ticks_leaves_each_suspect_in_the_partition_of_the_last_accepted_sync()
{
    let records = owned_by(&ONE_PARTITION);
    let moved: Vec<(Host, Partition)> = (placement().into_iter())
        .map(|(h, p)| {
            if h == host(23) {
                (h, Partition(7))
            } else {
                (h, p)
            }
        })
        .collect();
    let twice = [&moved[..], &moved[..1]].concat();
    for (name, placement, refusal, suspected) in [
        ("refused", &twice, Err(WatchRefusal::Duplicate), 3),
        ("accepted", &moved, Ok(()), 2),
    ] {
        let mut w = watch(&records);
        for t in [10, 20, 30] {
            answer(&mut w, t - H, SILENT);
            assert_eq!(tick(&mut w, t), None, "{name}");
        }
        assert_eq!(w.sync(&records, placement, 35), refusal, "{name}");
        answer(&mut w, 30, SILENT);
        assert_eq!(tick(&mut w, 40), None, "{name}");
        assert_eq!(w.census().suspected, suspected, "{name}: host 23 at 40");
    }
}

fn third_owner_silent_a_window_behind(alive_at_41: bool) -> (Vec<u32>, Vec<u32>) {
    let mut w = watch(&owned_by(&ONE_PARTITION));
    w.heartbeat(&beat(23, 7, 1, &[]), key, 5).unwrap();
    for t in [10, 20, 30] {
        assert_eq!(tick(&mut w, t), None);
        assert!(
            !w.widens(),
            "owners 11 and 12 stand below the threshold at {t}"
        );
    }
    answer(&mut w, 30, SILENT);
    assert_eq!(tick(&mut w, 40), None);
    assert!(
        w.widens(),
        "owner 23 reads silent at 40 beside owners 11 and 12"
    );
    let at_40: Vec<u32> = w.published().iter().map(|n| n.shard.get()).collect();
    answer(&mut w, 40, SILENT);
    if alive_at_41 {
        let wide = request_for(&w, 11);
        w.probe(reply(wide, 24, Reading::Alive), 41).unwrap();
    }
    assert_eq!(tick(&mut w, 50), None);
    let mut at_50: Vec<u32> = w.published().iter().map(|n| n.shard.get()).collect();
    at_50.sort_unstable();
    (at_40, at_50)
}

#[test]
fn a_quorum_gathered_before_the_bound_decides_waits_one_window_for_the_answers_of_every_host_asked()
{
    assert_eq!(
        third_owner_silent_a_window_behind(false),
        (vec![], vec![1, 2, 3]),
        "the votes of 30 answered a request sent to eight hosts, and the request of 40 goes to every host"
    );
    assert_eq!(
        third_owner_silent_a_window_behind(true),
        (vec![], vec![2, 3]),
        "host 24, which answered no request of 30, answers ALIVE for owner 11 at 41"
    );
}
