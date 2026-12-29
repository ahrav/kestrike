use super::agent::tests::record;
use super::agent_hosts_tests::{H, Hosts, Q, Sent};
use super::agent_partition_tests::{Fault, History, Named, Version, named, run};
use crate::failover::detect::Liveness;
use crate::failover::sim::host;

const X: u64 = 1;
const O: u64 = 3;
const CUT: u64 = 30 * H;

fn windows(at: u64) -> f64 {
    at as f64 / H as f64
}

fn others_outside(version: &Version) -> Vec<u64> {
    let outside = version.outside(0).into_iter();
    outside.filter(|&h| h != O).collect()
}

fn hearer_pairs(version: &Version) -> Vec<(u64, u64)> {
    let all = others_outside(version);
    let pairs = all.iter().flat_map(|&a| all.iter().map(move |&b| (a, b)));
    pairs.filter(|(a, b)| a < b).collect()
}

fn losers(version: &Version, hearers: (u64, u64)) -> Vec<u64> {
    let all = others_outside(version).into_iter();
    all.filter(|&h| h != hearers.0 && h != hearers.1).collect()
}

fn suspects_of(hosts: &Hosts, h: u64) -> usize {
    hosts.nodes[hosts.node(h)].agent.watch().census().suspected
}

fn nine_lose_three(hearers: (u64, u64), heal: Option<u64>, windows: u64) -> History {
    let version = Version::even(&[4, 4, 4, 4]);
    let roles = vec![(X, O), (5, hearers.0), (9, hearers.1)];
    let mut history = History::of(&version, roles, windows);
    let nine = losers(&version, hearers);
    history.faults = vec![
        Fault::between(&[O], &[X], CUT),
        Fault::between(&nine, &[X, 5, 9], CUT),
    ];
    for fault in &mut history.faults {
        fault.until = heal.unwrap_or(u64::MAX);
    }
    history
}

#[test]
fn a_standby_that_asks_eight_takes_no_quorum_from_hosts_that_lost_three_of_one_partition() {
    let version = Version::even(&[4, 4, 4, 4]);
    let mut red = Vec::new();
    let mut runs = 0;
    for heal in [None, Some(CUT + 5 * H)] {
        for hearers in hearer_pairs(&version) {
            let history = nine_lose_three(hearers, heal, 50);
            let hosts = run(&history);
            let seen = named(&hosts);
            runs += 1;
            if !seen.is_empty() {
                eprintln!(
                    "ROW	hearers {hearers:?}\theal {:?}\twitnesses {:?}",
                    heal.map(windows),
                    seen.iter()
                        .map(|(pair, at)| (*pair, windows(at.0), windows(at.1)))
                        .collect::<Vec<_>>()
                );
                red.push((hearers, heal.map(windows), seen));
            }
        }
    }
    eprintln!("ROW	{} of {runs} runs name an owner", red.len());
    assert!(
        red.is_empty(),
        "{} of {runs} runs name a sound owner; owner 1 runs and two hosts outside its partition hear it: {red:?}",
        red.len()
    );
}

fn step(hosts: &mut Hosts) {
    let next = hosts.now + Q;
    hosts.run_until(next);
}

fn reads_dead(hosts: &Hosts, observer: u64, peer: u64) -> bool {
    let watch = hosts.nodes[hosts.node(observer)].agent.watch();
    matches!(watch.liveness(host(peer)), Some(Liveness::Dead(_)))
}

fn witnesses_of(hosts: &Hosts, owner: u64, from: u64) -> Vec<(u64, f64)> {
    let of = |w: &&super::agent_hosts_tests::Witness| w.owner.get() == owner && w.at >= from;
    let late = hosts.witnesses.iter().filter(of);
    late.map(|w| (hosts.nodes[w.observer].host.get(), windows(w.at)))
        .collect()
}

fn held_quorum_of_eight(three: bool, later: u64, cut_13: bool) -> History {
    let version = Version::even(&[4, 4, 4, 4]);
    let mut history = History::of(&version, vec![(X, O), (5, 10), (9, 12)], 50);
    let nine = losers(&version, (10, 12));
    let lost: &[u64] = if three { &[X, 5, 9] } else { &[X] };
    history.faults = vec![
        Fault::between(&[O], &[X], CUT),
        Fault::between(&nine, lost, CUT),
        Fault::between(&[O], &[5, 9], CUT + later),
    ];
    if cut_13 {
        history.faults.push(Fault::between(&[O], &[13], CUT));
    }
    history
}

fn fifth_silent_step(history: &History) -> u64 {
    let mut hosts = run(&History {
        until: 20 * H,
        ..history.clone()
    });
    let o = hosts.node(O);
    hosts.nodes[o].processes.clear();
    while hosts.now < history.until {
        let before = hosts.now;
        step(&mut hosts);
        if reads_dead(&hosts, O, 5) {
            assert_eq!(named(&hosts), Named::new(), "no status, no witness");
            return before;
        }
    }
    panic!("host 3 never reads host 5 silent");
}

#[test]
fn a_status_that_arrives_at_the_tick_of_the_third_suspect_sends_no_witness_of_a_held_quorum() {
    let mut red = Vec::new();
    let mut runs = 0;
    for three in [true, false] {
        for cut_13 in [false, true] {
            for quarters in u64::from(!three)..=12 {
                let history = held_quorum_of_eight(three, quarters * Q, cut_13);
                let supplied = fifth_silent_step(&history);
                let mut hosts = run(&History {
                    until: 20 * H,
                    ..history.clone()
                });
                let o = hosts.node(O);
                assert_eq!(hosts.nodes[o].processes.len(), 1, "host 3 stands by once");
                let process = hosts.nodes[o].processes.remove(0);
                hosts.run_until(supplied);
                assert_eq!(named(&hosts), Named::new(), "no status, no witness");
                hosts.nodes[o].processes.push(process);
                step(&mut hosts);
                let count = suspects_of(&hosts, O);
                hosts.run_until(history.until);
                let seen = named(&hosts);
                runs += 1;
                if !seen.is_empty() {
                    let row = (
                        (three, cut_13, quarters),
                        (windows(supplied), count),
                        witnesses_of(&hosts, X, 0),
                        seen.len(),
                    );
                    eprintln!(
                        "ROW	(nine lose three, host 13 cut, quarters behind), (status from, count behind that step), witnesses of 1, owners named\t{row:?}"
                    );
                    red.push(row);
                }
            }
        }
    }
    eprintln!("ROW	{} of {runs} runs name an owner", red.len());
    assert!(
        red.is_empty(),
        "{} of {runs} runs name owner 1, which hosts 10 and 12 hear; the first: {:?}",
        red.len(),
        red.first()
    );
}

fn half_window_behind(history: &History, owner: u64, standby: u64) -> Hosts {
    let mut hosts = run(&History {
        until: 10 * H + H / 2,
        ..history.clone()
    });
    let last = hosts.records.len() - 1;
    let shard = hosts.records[last].shard.get();
    hosts.records[last] = record(shard, owner, Some(standby));
    hosts
}

fn counted(hosts: &mut Hosts, h: u64, until: u64) -> Vec<(f64, usize)> {
    let mut changes: Vec<(f64, usize)> = Vec::new();
    while hosts.now < until {
        let before = hosts.now;
        step(hosts);
        let count = suspects_of(hosts, h);
        if changes.last().is_none_or(|&(_, last)| last != count) {
            changes.push((windows(before), count));
        }
    }
    changes
}

fn canceled_wait(z_later: u64, heal: Option<u64>, cut_13: bool) -> History {
    let version = Version::even(&[4, 4, 4, 4]);
    let mut history = History::of(&version, vec![(X, O), (5, 10), (2, 12)], 50);
    let ten = [vec![O], losers(&version, (10, 12))].concat();
    let mut healed = Fault::between(&ten, &[X], CUT);
    healed.until = heal.unwrap_or(u64::MAX);
    history.faults = vec![
        healed,
        Fault::between(&ten, &[5], CUT),
        Fault::between(&[O], &[9], CUT + z_later),
    ];
    if cut_13 {
        history.faults.push(Fault::between(&[O], &[13], CUT));
    }
    history
}

#[test]
fn a_third_suspect_that_an_alive_answer_clears_leaves_no_witness_on_the_votes_of_eight() {
    let mut red = Vec::new();
    let mut runs = 0;
    for cut_13 in [false, true] {
        for heal in [Some(CUT + 4 * H + Q), None] {
            for quarters in 1..=4 {
                let history = canceled_wait(quarters * Q, heal, cut_13);
                let mut hosts = half_window_behind(&history, 9, 12);
                let counts = counted(&mut hosts, O, history.until);
                let seen = named(&hosts);
                runs += 1;
                let row = (
                    (cut_13, heal.map(windows), quarters),
                    counts,
                    witnesses_of(&hosts, X, 0),
                    seen.len(),
                );
                eprintln!(
                    "ROW	(host 13 cut, heal, host 9 cut quarters behind), counts of host 3, witnesses of 1, owners named\t{row:?}"
                );
                if !seen.is_empty() {
                    red.push(row);
                }
            }
        }
    }
    eprintln!("ROW	{} of {runs} runs name an owner", red.len());
    assert!(
        red.is_empty(),
        "{} of {runs} runs name an owner that runs; hosts 10 and 12 hear owner 1; the first: {:?}",
        red.len(),
        red.first()
    );
}

fn moved_hearers(relist: u64, o_hears: bool) -> History {
    let version = Version::even(&[5, 4, 4, 4]);
    let mut history = History::of(&version, vec![(X, O), (5, 2), (9, 4)], 50);
    history.faults = vec![Fault::between(&[X, 5, 9], &version.outside(0), CUT)];
    if !o_hears {
        let mut unheard = Fault::between(&[O], &[13, 17], CUT);
        unheard.until = relist;
        history.faults.push(unheard);
    }
    let mut moved = version.clone();
    for place in &mut moved.placed {
        match place.0 {
            13 => place.1 = 1,
            17 => place.1 = 2,
            _ => {}
        }
    }
    history.relists = vec![(relist, moved)];
    history
}

#[test]
fn two_hearers_that_a_sync_moves_out_of_the_partition_leave_no_witness_on_older_answers() {
    let mut red = Vec::new();
    let mut runs = 0;
    for o_hears in [true, false] {
        for quarters in 1..=14 {
            let relist = CUT + 3 * H + quarters * Q;
            let history = moved_hearers(relist, o_hears);
            let hosts = run(&history);
            let early = witnesses_of(&hosts, X, 0).len();
            let late = witnesses_of(&hosts, X, relist);
            runs += 1;
            let row = ((o_hears, windows(relist)), early - late.len(), late.clone());
            eprintln!(
                "ROW	(host 3 hears 13 and 17, moved at), witnesses of 1 before the move, witnesses of 1 from the move on\t{row:?}"
            );
            if !late.is_empty() {
                red.push(row);
            }
        }
    }
    eprintln!(
        "ROW	{} of {runs} runs name owner 1 from the move on",
        red.len()
    );
    assert!(
        red.is_empty(),
        "{} of {runs} runs name owner 1 once hosts 13 and 17, which hear it, stand outside its partition; the first: {:?}",
        red.len(),
        red.first()
    );
}

fn slowed(hosts: &mut Hosts, from: &[u64], to: u64, by: u64) {
    let from: Vec<usize> = from.iter().map(|&h| hosts.node(h)).collect();
    let to = hosts.node(to);
    let mut inner = std::mem::replace(&mut hosts.delivery_delays, Box::new(|_| Vec::new()));
    hosts.delivery_delays = Box::new(move |sent: Sent| {
        let slow = sent.probe && sent.to == to && from.contains(&sent.from);
        let more = if slow { by } else { 0 };
        inner(sent).into_iter().map(|delay| delay + more).collect()
    });
}

fn later_suspect(x_cut: u64) -> History {
    let version = Version::even(&[4, 4, 4, 4]);
    let roles = vec![(X, O), (5, 10), (9, 12), (2, 6)];
    let mut history = History::of(&version, roles, 60);
    let ten = [vec![O], losers(&version, (10, 12))].concat();
    history.faults = vec![
        Fault::between(&[5, 9, 13], &version.outside(0), CUT),
        Fault::between(&ten, &[X], x_cut),
    ];
    history
}

#[test]
fn a_fourth_suspect_of_a_partition_takes_no_witness_ahead_of_two_slow_hearers() {
    let mut red = Vec::new();
    let mut runs = 0;
    for window in 40..=43 {
        for quarters in 0..=6 {
            let history = later_suspect(window * H);
            let mut hosts = half_window_behind(&history, 13, 6);
            slowed(&mut hosts, &[10, 12], O, quarters * Q);
            let counts = counted(&mut hosts, O, history.until);
            let seen = witnesses_of(&hosts, X, 0);
            runs += 1;
            let row = ((window, quarters), counts, seen.clone());
            eprintln!(
                "ROW	(host 1 cut at, quarters the answers of 10 and 12 take), counts of host 3, witnesses of 1\t{row:?}"
            );
            if !seen.is_empty() {
                red.push(row);
            }
        }
    }
    eprintln!("ROW	{} of {runs} runs name owner 1", red.len());
    assert!(
        red.is_empty(),
        "{} of {runs} runs name owner 1, which hosts 10 and 12 hear; the first: {:?}",
        red.len(),
        red.first()
    );
}

fn lost_partition(heard_from: u64) -> History {
    let version = Version::even(&[4, 4, 4, 4]);
    let mut history = History::of(&version, vec![(X, O), (5, 2), (9, 4)], 50);
    let outside = version.outside(0);
    let mut late = Fault::between(&[X], &[10, 12], CUT);
    late.until = heard_from;
    history.faults = vec![
        Fault::between(&[5, 9, 13], &outside, CUT),
        Fault::between(&[X], &losers(&version, (10, 12)), CUT),
        Fault::between(&[X], &[O], CUT),
        late,
    ];
    history
}

#[test]
fn an_owner_of_a_lost_partition_that_two_hosts_outside_hear_again_is_named_for_one_window_at_most()
{
    let mut red = Vec::new();
    let mut runs = 0;
    for quarters in 0..=16 {
        let heard_from = CUT + 3 * H + quarters * Q;
        let history = lost_partition(heard_from);
        let hosts = run(&history);
        let all = witnesses_of(&hosts, X, 0);
        let late = witnesses_of(&hosts, X, heard_from);
        let stale = witnesses_of(&hosts, X, heard_from + H);
        runs += 1;
        let row = (windows(heard_from), all.len(), late, stale.clone());
        eprintln!(
            "ROW\thosts 10 and 12 hear owner 1 from, witnesses of 1, those from that time on, those a window behind it or later\t{row:?}"
        );
        if !stale.is_empty() {
            red.push(row);
        }
    }
    eprintln!(
        "ROW\t{} of {runs} runs name owner 1 a window or more behind the time two hosts outside hear it",
        red.len()
    );
    assert!(
        red.is_empty(),
        "{} of {runs} runs; the first: {:?}",
        red.len(),
        red.first()
    );
}
