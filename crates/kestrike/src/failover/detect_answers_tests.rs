use super::*;

const LOST: [u64; 3] = [11, 12, 23];
const OUTSIDE: [u64; 7] = [14, 21, 22, 24, 25, 26, 27];

fn owned_by(owners: &[u64]) -> Vec<ShardRecord> {
    let numbered = owners.iter().zip(1..);
    numbered
        .map(|(&owner, shard)| record(shard, owner, 2))
        .collect()
}

fn heard(request: ProbeRequest, prober: u64, hearing: Hearing) -> Heard {
    Heard {
        request,
        prober: host(prober),
        class: ObserverClass(1),
        hearing,
    }
}

fn ask_of(w: &Watch, suspect: u64) -> Option<ProbeRequest> {
    w.asks().find(|ask| ask.suspect == host(suspect))
}

fn told(w: &mut Watch, hosts: &[u64], hearing: Hearing) {
    let asks: Vec<ProbeRequest> = w.asks().collect();
    for ask in asks {
        for &prober in hosts {
            w.hear(heard(ask, prober, hearing)).unwrap();
        }
    }
}

fn asking(owners: &[u64]) -> (Watch, Option<RepairDemand>) {
    let mut w = watch(&owned_by(owners));
    let mut demand = None;
    for t in [10, 20, 30] {
        demand = tick(&mut w, t);
    }
    (w, demand)
}

fn shards(w: &Watch) -> Vec<u32> {
    w.published().iter().map(|n| n.shard.get()).collect()
}

#[test]
fn three_silent_owners_of_one_partition_are_asked_about_and_three_of_two_partitions_are_not() {
    let (w, demand) = asking(&LOST);
    let until = 50;
    assert_eq!(demand, Some(RepairDemand { suspects: 3, until }));
    let asks: Vec<(u64, u64, u32, u64)> = w
        .asks()
        .map(|ask| (ask.suspect.get(), ask.cycle, ask.round, ask.issued))
        .collect();
    assert_eq!(asks, [(11, 0, 1, 30), (12, 0, 1, 30), (23, 0, 1, 30)]);
    assert!(w.asks().all(|ask| ask.partition == Partition(1)));

    let (w, demand) = asking(&[11, 12, 14]);
    assert_eq!(demand, Some(RepairDemand { suspects: 3, until }));
    assert_eq!(w.asks().count(), 0, "host 14 stands in partition 4");
}

#[test]
fn every_host_outside_answers_silent_in_two_rounds_before_the_owners_are_named() {
    let (mut w, _) = asking(&LOST);
    told(&mut w, &OUTSIDE, Hearing::Silent);
    let demand = tick(&mut w, 40);
    assert_eq!(demand.map(|demand| demand.suspects), Some(3));
    assert_eq!(
        shards(&w),
        [0u32; 0],
        "one round of answers at the close of 40"
    );
    assert_eq!(
        ask_of(&w, 11).map(|ask| (ask.round, ask.issued)),
        Some((2, 40))
    );
    told(&mut w, &OUTSIDE, Hearing::Silent);
    let demand = tick(&mut w, 50);
    assert_eq!(
        demand,
        Some(RepairDemand {
            suspects: 3,
            until: 70
        })
    );
    assert_eq!(
        shards(&w),
        [1, 2, 3],
        "a second round a window behind the first"
    );
    let first = w.published()[0];
    assert!(valid(&w, &first, 51));
    for t in [60, 70] {
        assert!(tick(&mut w, t).is_some());
    }
    assert!(
        valid(&w, &first, 75),
        "an answer asked at 40 counts through 75"
    );
    assert!(!valid(&w, &first, 76));
}

#[test]
fn one_missing_answer_one_cannot_and_one_heard_each_hold_the_naming() {
    for (name, last, hearing) in [
        ("no answer of host 27", None, Hearing::Silent),
        ("host 27 cannot say", Some(27), Hearing::Cannot),
        ("host 27 hears the owners", Some(27), Hearing::Heard),
    ] {
        let (mut w, _) = asking(&LOST);
        let mut named = Vec::new();
        for t in [40, 50, 60, 70] {
            told(&mut w, &OUTSIDE[..6], Hearing::Silent);
            told(&mut w, &last.into_iter().collect::<Vec<u64>>(), hearing);
            assert!(tick(&mut w, t).is_some(), "{name} at {t}");
            named.extend(shards(&w));
        }
        assert_eq!(named, [0u32; 0], "{name}");
    }
}

#[test]
fn an_answer_outside_its_ask_is_refused_and_changes_nothing() {
    let (mut w, _) = asking(&LOST);
    let ask = ask_of(&w, 11).unwrap();
    let generation = ObservationGeneration(ask.generation.0 + 1);
    let refused = [
        (heard(ask, 12, Hearing::Silent), WatchRefusal::Prober),
        (heard(ask, OWN, Hearing::Silent), WatchRefusal::Prober),
        (heard(ask, 99, Hearing::Silent), WatchRefusal::Prober),
        (
            heard(ProbeRequest { cycle: 1, ..ask }, 21, Hearing::Heard),
            WatchRefusal::Stale,
        ),
        (
            heard(ProbeRequest { round: 2, ..ask }, 21, Hearing::Silent),
            WatchRefusal::Stale,
        ),
        (
            heard(ProbeRequest { round: 0, ..ask }, 21, Hearing::Silent),
            WatchRefusal::Stale,
        ),
        (
            heard(ProbeRequest { issued: 31, ..ask }, 21, Hearing::Silent),
            WatchRefusal::Stale,
        ),
        (
            heard(ProbeRequest { generation, ..ask }, 21, Hearing::Heard),
            WatchRefusal::Stale,
        ),
        (
            heard(
                ProbeRequest {
                    suspect: host(21),
                    ..ask
                },
                22,
                Hearing::Silent,
            ),
            WatchRefusal::Stale,
        ),
    ];
    let before = w.snapshot();
    for (answer, refusal) in refused {
        assert_eq!(w.hear(answer), Err(refusal), "{answer:?}");
        assert_eq!(w.snapshot(), before, "{answer:?}");
    }
    assert_eq!(w.hear(heard(ask, 21, Hearing::Silent)), Ok(()));
    let before = w.snapshot();
    assert_eq!(
        w.hear(heard(ask, 21, Hearing::Cannot)),
        Err(WatchRefusal::Stale),
        "host 21 holds an answer of round 1"
    );
    assert_eq!(w.snapshot(), before);
}

#[test]
fn a_heard_answer_and_a_heartbeat_of_the_partition_each_end_the_cycle() {
    let (mut w, _) = asking(&LOST);
    let ask = ask_of(&w, 11).unwrap();
    assert_eq!(w.hear(heard(ask, 21, Hearing::Heard)), Ok(()));
    assert_eq!(ask_of(&w, 11), None);
    assert_eq!(
        w.hear(heard(ask, 22, Hearing::Silent)),
        Err(WatchRefusal::Stale),
        "the cycle of the ask has ended"
    );
    assert!(tick(&mut w, 40).is_some());
    let again = ask_of(&w, 11).map(|ask| (ask.cycle, ask.round, ask.issued));
    assert_eq!(again, Some((1, 1, 40)));

    w.heartbeat(&beat(23, 7, 1, &[]), key, 45).unwrap();
    assert_eq!(w.asks().count(), 0, "host 23 of partition 1 is heard at 45");
    assert!(
        tick(&mut w, 50).is_some(),
        "hosts 11 and 12 and the dwell stand"
    );
    assert_eq!(
        w.asks().count(),
        0,
        "host 23 was heard less than three windows ago"
    );
}
