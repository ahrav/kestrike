use super::*;

fn at(attempts: u32) -> ShardRecord {
    record(1, 11, attempts)
}

fn declaring(w: &mut Watch, from: u64, sequence: u64) -> Vec<Nominated> {
    w.heartbeat(&held(11, sequence), key, from + 5).unwrap();
    answer_one_class(w, from, &|_| DECLARED);
    tick(w, from + H);
    w.published().to_vec()
}

fn rebooted(sequence: u64) -> Vec<u8> {
    let header = Header {
        healthy: false,
        io: 0,
        completions: 0,
        pending: 0,
        ..header(11, 8, sequence)
    };
    sealed(&header, &[], OWN)
}

fn read(w: &Watch) -> Option<Failure> {
    match w.liveness(host(11)) {
        Some(Liveness::Dead(suspicion)) => Some(suspicion.failure),
        Some(Liveness::Alive) => None,
        other => panic!("owner 11 reads {other:?}"),
    }
}

fn declared(records: &[ShardRecord], b: WatchBounds) -> Watch {
    let mut w = watch_with(records, b);
    for n in 1..=3 {
        let published = declaring(&mut w, (n - 1) * H, n);
        assert!(published.is_empty(), "window {n} publishes nothing");
    }
    assert_eq!(read(&w), Some(Failure::Declared), "three declaring windows");
    w
}

#[test]
fn a_rise_of_the_attempt_count_alone_keeps_the_declared_count_and_both_graces() {
    let mut two_windows = bounds();
    two_windows.arbiter.holder_grace = 2 * H;
    let mut short_peer_grace = two_windows;
    short_peer_grace.detect.peer_grace = H;
    let rows = [
        ("the detector's test bounds", bounds()),
        ("a holder grace of two windows", two_windows),
        (
            "that holder grace with a new-peer grace of one window",
            short_peer_grace,
        ),
    ];
    for (name, b) in rows {
        let mut w = declared(&[at(2)], b);
        let ahead = request_for(&w, 11);
        w.sync(&[at(3)], &placement(), 32).unwrap();
        assert_eq!(
            w.liveness(host(11)),
            Some(Liveness::Alive),
            "{name}: the suspicion starts again"
        );
        assert_eq!(w.probes().count(), 0, "{name}: the probe cycle too");
        assert_eq!(
            w.probe(reply(ahead, 21, DECLARED), 33),
            Err(WatchRefusal::Stale),
            "{name}: a vote on the cycle ahead of the rise"
        );
        let first = declaring(&mut w, 32, 4);
        assert_eq!(
            read(&w),
            Some(Failure::Declared),
            "{name}: the first window behind the rise reads declared"
        );
        assert!(first.is_empty(), "{name}: that close holds no vote");
        let second = declaring(&mut w, 42, 5);
        let nominated: Vec<_> = second.iter().map(|n| (n.shard, n.nomination)).collect();
        let target = Target::of(&at(3));
        assert_eq!(
            nominated,
            [(at(3).shard, FlipNomination { target })],
            "{name}: the second close nominates the record's new E"
        );
        assert!(second[0].generation > ahead.generation, "{name}");
        assert!(
            !valid(&w, &second[0], 52),
            "{name}: the heartbeat at 47 arrived ahead of the tick at 52"
        );
        w.heartbeat(&held(11, 6), key, 52).unwrap();
        assert!(valid(&w, &second[0], 52), "{name}");
    }
}

#[test]
fn a_kept_count_reads_declared_only_at_a_declaring_window_behind_the_rise() {
    let mut w = declared(&[at(2)], bounds());
    w.heartbeat(&held(11, 4), key, 31).unwrap();
    w.sync(&[at(3)], &placement(), 32).unwrap();
    for t in [42, 52] {
        answer_one_class(&mut w, t - H, &|_| DECLARED);
        tick(&mut w, t);
        assert_eq!(read(&w), None, "{t}: no heartbeat behind the rise");
        assert_eq!(w.probes().count(), 0, "{t}");
        assert!(w.published().is_empty(), "{t}");
    }
    tick(&mut w, 62);
    assert_eq!(read(&w), Some(Failure::Silent), "three empty windows");
}

#[test]
fn a_healthy_heartbeat_ahead_of_the_rise_or_behind_it_ends_the_kept_count() {
    let mut ahead = declared(&[at(2)], bounds());
    ahead.heartbeat(&beat(11, 7, 4, &[]), key, 31).unwrap();
    ahead.sync(&[at(3)], &placement(), 32).unwrap();
    let mut read_ahead = Vec::new();
    for (from, sequence) in [(32, 5), (42, 6), (52, 7)] {
        declaring(&mut ahead, from, sequence);
        read_ahead.push(read(&ahead));
    }
    assert_eq!(read_ahead, [None, None, Some(Failure::Declared)]);

    let mut behind = declared(&[at(2)], bounds());
    behind.sync(&[at(3)], &placement(), 32).unwrap();
    behind.heartbeat(&beat(11, 7, 4, &[]), key, 37).unwrap();
    tick(&mut behind, 42);
    let mut read_behind = vec![read(&behind)];
    for (from, sequence) in [(42, 5), (52, 6), (62, 7)] {
        declaring(&mut behind, from, sequence);
        read_behind.push(read(&behind));
    }
    assert_eq!(read_behind, [None, None, None, Some(Failure::Declared)]);
}

type Change = fn(&mut Vec<ShardRecord>, &mut Vec<(Host, Partition)>);

fn behind(b: WatchBounds, changes: &[Change]) -> [Option<Failure>; 4] {
    behind_rekeyed(b, changes, &[])
}

fn behind_rekeyed(b: WatchBounds, changes: &[Change], beats: &[Host]) -> [Option<Failure>; 4] {
    let mut records = vec![at(2), record(4, 11, 2), record(2, 12, 2)];
    let mut w = watch_with(&records, b);
    let (mut sequence, mut owner) = (0, 0);
    let mut window = |w: &mut Watch, from: u64, anew: bool| {
        (sequence, owner) = (sequence + 1, if anew { 1 } else { owner + 1 });
        if w.liveness(host(12)).is_some() {
            let healthy = beat(12, 7, sequence, &[]);
            w.heartbeat(&healthy, key, from + 5).unwrap();
        }
        declaring(w, from, owner);
        read(w)
    };
    for from in [0, 10, 20] {
        window(&mut w, from, false);
    }
    let mut placement = placement();
    for change in changes {
        change(&mut records, &mut placement);
    }
    w.sync_rekeyed(&records, &placement, (beats, &[]), 32)
        .unwrap();
    [32, 42, 52, 62].map(|from| window(&mut w, from, from == 32 && !beats.is_empty()))
}

#[test]
fn every_other_change_opens_the_observation_anew_alone_and_beside_a_rise() {
    let mut long_grace = bounds();
    long_grace.detect.peer_grace = 4 * H;
    let declared = Some(Failure::Declared);
    let graces = [
        (
            "a new-peer grace of two windows",
            bounds(),
            [None, None, declared, declared],
        ),
        (
            "a new-peer grace of four windows",
            long_grace,
            [None, None, None, declared],
        ),
    ];
    let rise: Change = |records, _| records[0] = at(3);
    let second_rise: Change = |records, _| records[1] = record(4, 11, 5);
    let dropped: Change = |records, _| {
        records.remove(1);
    };
    let designated: Change = |records, _| records.push(record(3, 11, 9));
    let regenerated: Change = |records, _| {
        records[1] = ShardRecord {
            generation: ShardGeneration::new(4).unwrap(),
            ..record(4, 11, 3)
        };
    };
    let reowned: Change = |records, _| records[2] = record(2, 11, 3);
    let lowered: Change = |records, _| records[1] = record(4, 11, 1);
    let moved: Change = |_, placement| {
        let owner = placement.iter_mut().find(|(h, _)| *h == host(11));
        owner.unwrap().1 = Partition(4);
    };
    let reversed: Change = |records, _| records.reverse();
    let others = [
        ("a new designation", designated),
        ("a new generation", regenerated),
        ("a changed owner", reowned),
        ("a lower attempt count", lowered),
        ("a move between partitions", moved),
    ];
    for (grace, b, anew) in graces {
        let kept = [declared; 4];
        assert_eq!(behind(b, &[rise]), kept, "{grace}: one target's E rises");
        assert_eq!(
            behind(b, &[rise, second_rise]),
            kept,
            "{grace}: both targets' E rise"
        );
        assert_eq!(
            behind(b, &[rise, dropped]),
            kept,
            "{grace}: a rise beside a dropped target"
        );
        assert_eq!(
            behind_rekeyed(b, &[rise, second_rise], &[host(11)]),
            anew,
            "{grace}: both targets' E rise in the sync that changes the owner's heartbeat key"
        );
        for (name, other) in others {
            assert_eq!(behind(b, &[other]), anew, "{grace}: {name} alone");
            assert_eq!(
                behind(b, &[rise, other]),
                anew,
                "{grace}: {name} behind a rise in the record order"
            );
            assert_eq!(
                behind(b, &[rise, other, reversed]),
                anew,
                "{grace}: {name} ahead of a rise in the record order"
            );
        }
    }
}

#[test]
fn a_new_designation_starts_the_holder_grace_again() {
    let mut b = bounds();
    b.arbiter.holder_grace = 45;
    let mut w = declared(&[at(2)], b);
    w.sync(&[at(2), record(3, 11, 2)], &placement(), 32)
        .unwrap();
    let mut published = Vec::new();
    for (from, sequence) in [(32, 4), (42, 5), (52, 6), (62, 7), (72, 8)] {
        let mut shards: Vec<_> = declaring(&mut w, from, sequence)
            .iter()
            .map(|n| n.shard.get())
            .collect();
        shards.sort_unstable();
        published.push((from + H, shards));
    }
    let none = Vec::new;
    let expected = [
        (42, none()),
        (52, none()),
        (62, none()),
        (72, none()),
        (82, vec![1, 3]),
    ];
    assert_eq!(
        published, expected,
        "the holder's age passes 45 at 82, counted from the sync at 32"
    );
}

#[test]
fn an_admitted_reboot_behind_a_rise_opens_the_observation_anew() {
    let mut w = declared(&[at(2)], bounds());
    w.sync(&[at(3)], &placement(), 32).unwrap();
    let mut readings = Vec::new();
    for (n, at) in [(1, 33), (2, 48), (3, 58)] {
        w.heartbeat(&rebooted(n), key, at).unwrap();
        tick(&mut w, 33 + n * H);
        readings.push(read(&w));
    }
    assert_eq!(readings, [None, None, Some(Failure::Declared)]);
}

#[derive(Clone, Copy)]
struct Braked {
    rounds: u32,
    declared_through: u64,
    rises: &'static [u64],
    named: &'static [u64],
    rekeyed: bool,
    rebooted: bool,
    beats: &'static [(u64, bool)],
    answers_from: u64,
    until: u64,
}

fn braked(run: Braked) -> Vec<(u64, Vec<u32>)> {
    let mut b = bounds();
    b.arbiter.rounds = run.rounds;
    let mut records = vec![record(1, 11, 2), record(2, 12, 2), record(3, 23, 2)];
    let mut w = watch_with(&records, b);
    let windows = run.declared_through / H;
    let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
    let (shards, repair) = run_one_class(&mut w, windows, &three, &|_| DECLARED);
    assert_eq!(repair, None);
    assert!(shards.is_empty(), "three declarations brake: {shards:?}");

    let (mut attempts, mut sequence) = (2, windows);
    let mut published = Vec::new();
    for t in run.declared_through + 1..=run.until {
        if run.rises.contains(&t) {
            attempts += 1;
            records[0] = record(1, 11, attempts);
            w.sync(&records, &placement(), t).unwrap();
        }
        if run.named.contains(&t) {
            records.push(record(records.len() as u32 + 1, 11, 2));
            let beats = [host(11)];
            let rekeyed = (&beats[..usize::from(run.rekeyed)], &[][..]);
            w.sync_rekeyed(&records, &placement(), rekeyed, t).unwrap();
        }
        if t % H == 5 {
            for owner in [12, 23] {
                w.heartbeat(&held(owner, t / H + 1), key, t).unwrap();
            }
        }
        if let Some(&(_, healthy)) = run.beats.iter().find(|(at, _)| *at == t) {
            sequence += 1;
            let bytes = match healthy {
                true => beat(11, 7, sequence, &[]),
                false if run.rebooted => rebooted(sequence),
                false => held(11, sequence),
            };
            w.heartbeat(&bytes, key, t).unwrap();
        }
        if w.deadline() == Some(t) {
            if t >= run.answers_from {
                answer_one_class(&mut w, t, &|_| DECLARED);
            }
            assert_eq!(tick(&mut w, t), None, "{t}: no repair demand");
            let mut shards: Vec<_> = w.published().iter().map(|n| n.shard.get()).collect();
            shards.sort_unstable();
            published.push((t, shards));
        }
    }
    published
}

#[test]
fn a_rise_of_the_attempt_count_keeps_the_brake_on_the_other_declared_owners() {
    let none = Vec::new;
    let one_rise = Braked {
        rounds: 3,
        declared_through: 50,
        rises: &[52],
        named: &[],
        rekeyed: false,
        rebooted: false,
        beats: &[(57, false), (67, false), (77, true)],
        answers_from: 0,
        until: 90,
    };
    let expected = [
        (60, none()),
        (62, none()),
        (70, none()),
        (72, none()),
        (80, none()),
        (82, vec![2, 3]),
        (90, none()),
    ];
    assert_eq!(braked(one_rise), expected);

    let two_rises = Braked {
        rises: &[52, 55],
        beats: &[],
        until: 60,
        ..one_rise
    };
    assert_eq!(
        braked(two_rises),
        [(60, none())],
        "a second rise ahead of the first close behind the first"
    );
    let healthy_between = Braked {
        beats: &[(53, true)],
        ..two_rises
    };
    assert_eq!(
        braked(healthy_between),
        [(60, vec![2, 3])],
        "a healthy heartbeat between the two rises"
    );
}

#[test]
fn a_silent_owner_s_kept_declaration_ends_at_its_third_empty_window_across_rises() {
    let none = Vec::new;
    let one_rise = Braked {
        rounds: 8,
        declared_through: 50,
        rises: &[52],
        named: &[],
        rekeyed: false,
        rebooted: false,
        beats: &[],
        answers_from: 0,
        until: 82,
    };
    let expected = [
        (60, none()),
        (62, none()),
        (70, none()),
        (72, none()),
        (80, none()),
        (82, vec![2, 3]),
    ];
    assert_eq!(braked(one_rise), expected, "empty closes at 62, 72 and 82");

    let two_rises = Braked {
        rises: &[52, 67],
        until: 87,
        ..one_rise
    };
    let expected = [
        (60, none()),
        (62, none()),
        (70, none()),
        (77, none()),
        (80, none()),
        (87, vec![2, 3]),
    ];
    assert_eq!(braked(two_rises), expected, "empty closes at 62, 77 and 87");
}

#[test]
fn a_rise_under_a_suspended_declaration_leaves_it_suspended_until_the_next_heartbeat() {
    let silent = Braked {
        rounds: 8,
        declared_through: 30,
        rises: &[61],
        named: &[],
        rekeyed: false,
        rebooted: false,
        beats: &[],
        answers_from: 61,
        until: 70,
    };
    let none = Vec::new;
    let quiet = [(40, none()), (50, none()), (60, none()), (70, vec![2, 3])];
    assert_eq!(
        braked(silent),
        quiet,
        "empty closes at 40, 50 and 60 suspend the declaration, and the rise at 61 leaves it so"
    );
    let speaks = Braked {
        beats: &[(65, false)],
        ..silent
    };
    let braked_again = [(40, none()), (50, none()), (60, none()), (70, none())];
    assert_eq!(
        braked(speaks),
        braked_again,
        "the unhealthy heartbeat at 65 ends the suspension ahead of the tick at 70"
    );
    let recovers = Braked {
        beats: &[(65, true)],
        ..silent
    };
    assert_eq!(braked(recovers), quiet, "a healthy heartbeat at 65");
}

#[test]
fn a_new_target_of_a_declared_owner_keeps_the_brake_on_the_other_declared_owners() {
    let none = Vec::new;
    let recovers = Braked {
        rounds: 3,
        declared_through: 50,
        rises: &[],
        named: &[52],
        rekeyed: false,
        rebooted: false,
        beats: &[(57, false), (67, false), (77, true)],
        answers_from: 0,
        until: 90,
    };
    let expected = [
        (60, none()),
        (62, none()),
        (70, none()),
        (72, none()),
        (80, none()),
        (82, vec![2, 3]),
        (90, none()),
    ];
    assert_eq!(
        braked(recovers),
        expected,
        "the declaration stands across the new target at 52 and ends at the healthy heartbeat at 77"
    );
    let reboots = Braked {
        rebooted: true,
        beats: &[(57, false)],
        until: 60,
        ..recovers
    };
    assert_eq!(
        braked(reboots),
        [(60, vec![2, 3])],
        "the boot admitted at 57 holds no declaration"
    );
    let rekeyed = Braked {
        rekeyed: true,
        beats: &[(57, false)],
        until: 60,
        ..recovers
    };
    assert_eq!(
        braked(rekeyed),
        [(60, vec![2, 3])],
        "the host tracked under the heartbeat key of the sync at 52 holds no declaration"
    );
}

#[test]
fn a_silent_owner_s_kept_declaration_ends_at_its_third_empty_window_across_new_targets() {
    let none = Vec::new;
    let one_target = Braked {
        rounds: 8,
        declared_through: 50,
        rises: &[],
        named: &[52],
        rekeyed: false,
        rebooted: false,
        beats: &[],
        answers_from: 0,
        until: 82,
    };
    let expected = [
        (60, none()),
        (62, none()),
        (70, none()),
        (72, none()),
        (80, none()),
        (82, vec![2, 3]),
    ];
    assert_eq!(
        braked(one_target),
        expected,
        "empty closes at 62, 72 and 82"
    );

    let two_targets = Braked {
        named: &[52, 67],
        until: 87,
        ..one_target
    };
    let expected = [
        (60, none()),
        (62, none()),
        (70, none()),
        (77, none()),
        (80, none()),
        (87, vec![2, 3]),
    ];
    assert_eq!(
        braked(two_targets),
        expected,
        "empty closes at 62, 77 and 87: the target at 67 keeps the count of the close at 62"
    );
}

#[test]
fn a_new_target_leaves_a_declared_owner_no_vote_no_witness_and_no_count_toward_a_nomination() {
    let mut w = declared(&[at(2)], bounds());
    let first = declaring(&mut w, 30, 4);
    assert_eq!(first.len(), 1, "the tick at 40 publishes");
    w.heartbeat(&held(11, 5), key, 41).unwrap();
    assert!(valid(&w, &first[0], 41), "behind the heartbeat at 41");
    let ahead = request_for(&w, 11);
    w.sync(&[at(2), record(3, 11, 2)], &placement(), 42)
        .unwrap();
    assert_eq!(w.liveness(host(11)), Some(Liveness::Alive));
    assert_eq!(w.probes().count(), 0, "the probe cycle starts again");
    assert_eq!(
        w.probe(reply(ahead, 21, DECLARED), 43),
        Err(WatchRefusal::Stale),
        "a vote on the cycle ahead of the new target"
    );
    assert!(
        !valid(&w, &first[0], 43),
        "the nomination ahead of the new target"
    );
    let mut published = Vec::new();
    for (from, sequence) in [(42, 6), (52, 7), (62, 8), (72, 9)] {
        let mut shards: Vec<_> = declaring(&mut w, from, sequence)
            .iter()
            .map(|n| n.shard.get())
            .collect();
        shards.sort_unstable();
        published.push((from + H, shards));
    }
    let none = Vec::new;
    let expected = [(52, none()), (62, none()), (72, none()), (82, vec![1, 3])];
    assert_eq!(
        published, expected,
        "the third declaring close behind the sync at 42 is the one at 72, and its votes count at 82"
    );
}

fn nominated_under_restarts(period: u64, targets: usize) -> Vec<u32> {
    let mut records = [at(2), record(4, 11, 2)];
    let mut w = declared(&records[..targets], bounds());
    let (mut rises, mut sequence, mut open) = (0, 3, 30);
    let mut nominated = Vec::new();
    for t in 31..=600 {
        if t >= 32 && (t - 32) % period == 0 {
            records[rises % targets].attempts += 1;
            rises += 1;
            w.sync(&records[..targets], &placement(), t).unwrap();
            open = t;
        }
        if t == open + 5 {
            sequence += 1;
            w.heartbeat(&held(11, sequence), key, t).unwrap();
        }
        if w.deadline() == Some(t) {
            answer_one_class(&mut w, t, &|_| DECLARED);
            tick(&mut w, t);
            open = t;
            let targets = w.published().iter().map(|n| n.nomination.target);
            nominated.extend(targets.map(|target| target.attempts));
        }
    }
    nominated
}

#[test]
fn an_owner_that_restarts_less_often_than_every_two_windows_is_nominated_at_each_attempt_count() {
    assert_eq!(
        nominated_under_restarts(25, 1),
        (3..=24).collect::<Vec<_>>()
    );
    assert_eq!(
        nominated_under_restarts(21, 1),
        (3..=29).collect::<Vec<_>>()
    );
    for (period, name) in [(20, "each second close"), (15, "a window and a half")] {
        let nominated = nominated_under_restarts(period, 1);
        assert!(nominated.is_empty(), "a rise at {name}: {nominated:?}");
    }
    let nominated = nominated_under_restarts(15, 2);
    assert!(
        nominated.is_empty(),
        "two targets that each rise every three windows, a window and a half apart: {nominated:?}"
    );
}

#[test]
fn a_nomination_s_wait_ends_across_a_rise_and_starts_again_behind_a_healthy_heartbeat_or_a_new_opening()
 {
    let nominated = || {
        let mut w = declared(&[at(2)], bounds());
        let first = declaring(&mut w, 30, 4);
        assert_eq!(first.len(), 1, "the tick at 40 publishes");
        assert!(!valid(&w, &first[0], 40), "the heartbeat at 35");
        (w, first[0])
    };

    let (mut w, _) = nominated();
    w.sync(&[at(3)], &placement(), 42).unwrap();
    assert!(declaring(&mut w, 42, 5).is_empty(), "the close at 52");
    let risen = declaring(&mut w, 52, 6);
    assert_eq!(risen.len(), 1, "the tick at 62 publishes the new E");
    assert!(
        valid(&w, &risen[0], 62),
        "a rise at 42: two windows behind the tick at 40, on the heartbeat at 57"
    );

    let (mut w, first) = nominated();
    w.heartbeat(&beat(11, 7, 5, &[]), key, 41).unwrap();
    for (from, sequence) in [(40, 6), (50, 7), (60, 8), (70, 9)] {
        assert!(declaring(&mut w, from, sequence).is_empty(), "{from}");
    }
    assert_eq!(read(&w), Some(Failure::Declared), "declared again at 80");
    assert!(
        !valid(&w, &first, 80),
        "a healthy heartbeat at 41: the wait starts again at 80"
    );
    declaring(&mut w, 80, 10);
    assert!(!valid(&w, &first, 90), "one window behind 80");
    assert!(!valid(&w, &first, 99), "one tick short of two windows");
    declaring(&mut w, 90, 11);
    assert!(valid(&w, &first, 100), "two windows behind 80");

    let (mut w, _) = nominated();
    w.sync(&[at(1)], &placement(), 42).unwrap();
    for (from, sequence) in [(42, 5), (52, 6), (62, 7)] {
        assert!(declaring(&mut w, from, sequence).is_empty(), "{from}");
    }
    let anew = declaring(&mut w, 72, 8);
    assert_eq!(anew.len(), 1, "the tick at 82 publishes");
    assert!(
        !valid(&w, &anew[0], 82),
        "a lower attempt count at 42: the wait starts again at 82"
    );
}

#[test]
fn a_silent_owner_is_nominated_between_rises_more_than_the_onset_count_and_one_window_apart() {
    let nominated = |every: u64| {
        let mut w = watch(&[at(2)]);
        let (mut attempts, mut published) = (2, Vec::new());
        for t in 1..=300 {
            if t % every == 0 {
                attempts += 1;
                w.sync(&[at(attempts)], &placement(), t).unwrap();
            }
            if w.deadline() == Some(t) {
                answer_one_class(&mut w, t, &|_| SILENT);
                tick(&mut w, t);
                published.extend(w.published().iter().map(|_| t));
            }
        }
        published
    };
    let none: [u64; 0] = [];
    for every in [25, 35, 40] {
        assert_eq!(nominated(every), none, "a rise every {every}");
    }
    let behind_each = |every: u64| {
        let rises = (1..).map(move |n| n * every + 4 * H);
        let mut ticks = vec![4 * H];
        ticks.extend(rises.take_while(|&at| at <= 300));
        ticks
    };
    for every in [41, 45] {
        assert_eq!(nominated(every), behind_each(every), "a rise every {every}");
    }
}

#[test]
fn a_tick_budget_of_one_starts_the_wait_at_the_owner_s_first_publication() {
    let mut one_a_tick = bounds();
    one_a_tick.per_tick = 1;
    let mut w = declared(&[at(2), record(4, 11, 2)], one_a_tick);
    let mut nominated = Vec::new();
    for (from, sequence, shards) in [(30, 4, 1), (40, 5, 2), (50, 6, 2)] {
        nominated.extend(declaring(&mut w, from, sequence));
        let published: Vec<_> = nominated.iter().map(|n| n.shard.get()).collect();
        assert_eq!(published, [1, 4][..shards], "the tick at {}", from + H);
        for n in &nominated {
            assert_eq!(
                valid(&w, n, from + H),
                from == 50,
                "shard {} at {}: two windows behind the tick at 40",
                n.shard.get(),
                from + H
            );
        }
    }
}

#[test]
fn a_reboot_ends_a_declared_nomination_s_wait() {
    let mut w = declared(&[at(2)], bounds());
    assert_eq!(
        declaring(&mut w, 30, 4).len(),
        1,
        "the tick at 40 publishes"
    );
    let mut again = None;
    let beats = [(1, 45), (2, 60), (3, 70), (4, 80), (5, 90), (6, 100)];
    for (close, (sequence, received)) in (55..).step_by(10).zip(beats) {
        w.heartbeat(&rebooted(sequence), key, received).unwrap();
        answer_one_class(&mut w, close - H, &|_| DECLARED);
        tick(&mut w, close);
        again = again.or(w.published().first().copied());
        assert_eq!(again.is_some(), close >= 85, "{close}");
        if let Some(again) = again {
            assert_eq!(
                valid(&w, &again, close),
                close == 105,
                "{close}: two windows behind the new boot's tick at 85"
            );
        }
    }
}

#[test]
fn a_tick_that_returns_a_repair_demand_starts_the_wait_of_a_nomination_that_reads_declared_again() {
    let others = [12, 14, 23];
    let mut records = vec![at(2)];
    records.extend(
        (2..)
            .zip(others)
            .map(|(shard, owner)| record(shard, owner, 2)),
    );
    let mut w = watch_with(&records, bounds());
    let mut first = None;
    for from in (0..=100).step_by(10) {
        let close = from + H;
        if from == 40 {
            w.heartbeat(&beat(11, 7, 5, &[]), key, 41).unwrap();
        }
        for owner in others.into_iter().filter(|_| from <= 40) {
            let healthy = beat(owner, 7, from / H + 1, &[]);
            w.heartbeat(&healthy, key, from + 5).unwrap();
        }
        let sequence = from / H + 1 + u64::from(from >= 40);
        w.heartbeat(&held(11, sequence), key, from + 5).unwrap();
        answer_one_class(&mut w, from, &|_| DECLARED);
        let demand = tick(&mut w, close);
        assert_eq!(
            demand.map(|demand| demand.until),
            [80, 90].contains(&close).then_some(100),
            "{close}: three silent owners at 80"
        );
        if close == 80 {
            assert_eq!(read(&w), Some(Failure::Declared), "declared again at 80");
            for owner in others {
                let open = request_for(&w, owner);
                w.probe(reply(open, 24, Reading::Alive), 80).unwrap();
            }
        }
        first = first.or(w.published().first().copied());
        assert_eq!(first.is_some(), close >= 40, "{close}");
        if let Some(first) = first {
            assert_eq!(
                valid(&w, &first, close),
                close >= 100,
                "{close}: two windows behind the demand's tick at 80"
            );
        }
    }
}

/// A sync that lists its records in another order keeps each target's publication with its shard, and its targets
/// take the order of that sync. In each row shard 1 and the shard it changes places with share their `(g, owner, E)`,
/// so only the shard tells their targets apart. The first tick with a quorum publishes shards 1 to 4, the tick's cap,
/// and leaves shards 5 and 6 pending. A sync then lists shard 1 and the other shard in each other's place: the four
/// nominations stand behind it, and the next tick publishes the pending shards in the order of that sync. Behind the
/// change of places with shard 5 the pending shards keep their order, and behind the one with shard 6 it turns.
#[test]
fn a_sync_in_another_order_keeps_each_publication_with_its_shard() {
    let rows: [(&str, usize, [u32; 2]); 2] = [
        ("shards 1 and 5 change places", 4, [5, 6]),
        ("shards 1 and 6 change places", 5, [6, 5]),
    ];
    for (row, place, pending) in rows {
        let mut records: Vec<_> = (1..=6).map(|s| record(s, 11, s + 1)).collect();
        records[place].attempts = records[0].attempts;
        let mut w = watch(&records);
        for t in [10, 20, 30] {
            tick(&mut w, t);
        }
        answer(&mut w, 30, SILENT);
        tick(&mut w, 40);
        let first = w.published().to_vec();
        let shards = |published: &[Nominated]| -> Vec<u32> {
            published.iter().map(|n| n.shard.get()).collect()
        };
        assert_eq!(
            shards(&first),
            [1, 2, 3, 4],
            "{row}: the first capped batch"
        );
        assert!(first.iter().all(|n| valid(&w, n, 40)), "{row}");
        let mut swapped = records.clone();
        swapped.swap(0, place);
        w.sync(&swapped, &placement(), 40).unwrap();
        assert!(
            first.iter().all(|n| valid(&w, n, 40)),
            "{row}: a publication follows its shard to another place"
        );
        answer(&mut w, 40, SILENT);
        tick(&mut w, 50);
        assert_eq!(
            shards(w.published()),
            pending,
            "{row}: the pending shards publish next, in the order of the sync"
        );
    }
}
