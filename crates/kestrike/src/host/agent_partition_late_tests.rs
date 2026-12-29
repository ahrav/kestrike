use super::agent_hosts_tests::{H, Hosts, Q, Sent};
use super::agent_partition_tests::{Fault, History, Named, Version, named, run};

const AT: u64 = 30 * H;
const X: u64 = 1;
const O: u64 = 2;

fn cut(owners: &[u64], others: &[u64], from: u64, until: u64, every: u64) -> Fault {
    Fault {
        until,
        every,
        ..Fault::between(owners, others, from)
    }
}

fn carries(faults: &[Fault], link: (u64, u64), at: u64) -> bool {
    !faults.iter().any(|fault| {
        let open = at >= fault.until && ((at - fault.until) / H).is_multiple_of(fault.every);
        at >= fault.from && !open && fault.links.contains(&link)
    })
}

fn deliver(
    hosts: &mut Hosts,
    faults: Vec<Fault>,
    delay: impl Fn(&Sent, (u64, u64)) -> u64 + 'static,
) {
    hosts.delivery_delays = Box::new(move |sent: Sent| {
        let link = (sent.from as u64 + 1, sent.to as u64 + 1);
        match carries(&faults, link, sent.at) {
            true => vec![delay(&sent, link)],
            false => Vec::new(),
        }
    });
}

fn taken(hosts: &Hosts, to: u64, from: u64, since: u64) -> Vec<u64> {
    let (to, from) = (hosts.node(to), hosts.node(from));
    let beats = hosts.first_deliveries.iter();
    let of = beats.filter(|taken| (taken.to, taken.from) == (to, from) && taken.sent >= since);
    of.map(|taken| taken.turn).collect()
}

fn heard_of(hosts: &Hosts, version: &Version, since: u64) -> Vec<u64> {
    let inside = version.members(0).into_iter();
    inside.flat_map(|h| taken(hosts, O, h, since)).collect()
}

fn without(hosts: &[u64], spared: &[u64]) -> Vec<u64> {
    let kept = hosts.iter().copied();
    kept.filter(|h| !spared.contains(h)).collect()
}

fn shown(case: &str, seen: &Named) {
    eprintln!("WITNESS\t{case}\t(observer, owner) -> (first, last): {seen:?}");
}

#[test]
fn an_older_dead_answer_taken_behind_the_same_host_s_newer_answer_names_no_owner_that_host_hears() {
    let version = Version::even(&[3, 9, 1]);
    let outside = version.outside(0);
    let lone = version.members(2)[0];
    let healed_at = AT + 3 * H + H / 2;
    let mut history = History::of(&version, vec![(X, O), (4, 6), (6, 4)], 30 + 12);
    history.faults = vec![
        Fault::between(&[4, 6], &outside, AT),
        Fault::between(&[X], &without(&outside, &[lone]), AT),
        cut(&[X], &[lone], AT, healed_at, 1),
    ];
    let mut hosts = run(&History {
        until: 0,
        ..history.clone()
    });
    deliver(&mut hosts, history.faults.clone(), move |sent, link| {
        let first_answer = sent.probe && sent.kind % 2 == 0 && link == (lone, O);
        if first_answer && sent.at < AT + 4 * H {
            3 * H / 2
        } else {
            0
        }
    });
    hosts.run_until(history.until);
    let seen = named(&hosts);
    shown("older dead answer behind a newer one", &seen);
    assert_eq!(
        version.members(0),
        [X, 4, 6],
        "premise: the owners' partition"
    );
    assert_eq!(
        version.members(1).len(),
        9,
        "premise: eight askable hosts beside O"
    );
    let heard = taken(&hosts, lone, X, healed_at);
    assert_eq!(
        heard.first(),
        Some(&(AT + 4 * H + 2 * Q / 13)),
        "premise: host {lone} of the third partition takes the owner's heartbeats again from the fourth window"
    );
    assert_eq!(
        heard_of(&hosts, &version, AT),
        [0u64; 0],
        "premise: O takes no heartbeat of the owners' partition"
    );
    assert_eq!(
        seen,
        Named::new(),
        "the owner runs and host {lone} outside its partition takes its heartbeats from {:?} on",
        heard.first()
    );
}

fn three_owners() -> (Version, Vec<(u64, u64)>) {
    (Version::even(&[4, 4, 4, 4]), vec![(X, O), (5, 9), (9, 5)])
}

#[test]
fn an_owner_restored_to_two_asked_hosts_ahead_of_their_answers_takes_no_witness() {
    let (version, roles) = three_owners();
    let outside = version.outside(0);
    let healed = [7, 8];
    let healed_at = AT + 3 * H;
    let mut history = History::of(&version, roles, 30 + 12);
    history.faults = vec![
        Fault::between(&[5, 9, 13], &outside, AT),
        Fault::between(&[X], &without(&outside, &healed), AT),
        cut(&[X], &healed, AT, healed_at, 1),
    ];
    let hosts = run(&history);
    let seen = named(&hosts);
    shown("restored to two asked hosts", &seen);
    for (at, h) in [(6, 7), (7, 8)] {
        assert_eq!(
            taken(&hosts, h, X, AT).first(),
            Some(&(healed_at + at * Q / 16)),
            "premise: host {h} takes the owner's heartbeat in the turn of its third empty close"
        );
    }
    assert_eq!(
        heard_of(&hosts, &version, AT),
        [0u64; 0],
        "premise: O takes no heartbeat of the owners' partition"
    );
    assert_eq!(
        seen,
        Named::new(),
        "the owner runs and hosts 7 and 8 outside its partition take its heartbeats from {healed_at} on"
    );
}

#[test]
fn an_owner_heard_by_two_asked_hosts_whose_records_name_no_host_of_its_partition_takes_no_witness()
{
    let (version, mut roles) = three_owners();
    roles.push((3, 4));
    let hearers = [7, 8];
    let mut history = History::of(&version, roles, 30 + 12);
    let cut_off = without(&version.outside(0), &hearers);
    history.faults = vec![Fault::between(&version.members(0), &cut_off, AT)];
    let mut hosts = run(&History {
        until: 0,
        ..history.clone()
    });
    let all = hosts.records.clone();
    hosts.records.retain(|record| record.shard.get() == 4);
    for h in [X, 5, 9] {
        let at = hosts.node(h);
        hosts.nodes[at].reads_store = false;
    }
    hosts.run_until(5 * H);
    hosts.records = all;
    for h in [X, 5, 9, 7, 8] {
        let at = hosts.node(h);
        hosts.nodes[at].reads_store = !hearers.contains(&h);
    }
    hosts.run_until(history.until);
    let seen = named(&hosts);
    shown("heard by two hosts with an older record view", &seen);
    for h in hearers {
        let agent = &hosts.nodes[hosts.node(h)].agent;
        assert_eq!(
            agent.watch().census().tracked,
            2,
            "premise: host {h} tracks the two hosts of its record view and no host of the owners' partition"
        );
        let last = taken(&hosts, h, X, AT).last().copied();
        assert!(
            last.is_some_and(|turn| turn + H >= history.until),
            "premise: host {h} takes the owner's heartbeats to the end: {last:?}"
        );
    }
    assert_eq!(
        heard_of(&hosts, &version, AT),
        [0u64; 0],
        "premise: O takes no heartbeat of the owners' partition"
    );
    let tracked = hosts.nodes[hosts.node(O)].agent.watch().census().tracked;
    assert_eq!(
        tracked, 5,
        "premise: O tracks the three owners and the two hosts of the fourth record"
    );
    assert_eq!(
        seen,
        Named::new(),
        "the owner runs and hosts 7 and 8 outside its partition take each of its heartbeats"
    );
}

#[test]
fn three_owners_carried_in_one_window_of_three_take_no_witness_between_two_returns() {
    let (version, roles) = three_owners();
    let (inside, outside) = (version.members(0), version.outside(0));
    let (cut_at, back_at) = (AT + 3 * H / 10, AT + 33 * H / 10);
    let mut history = History::of(&version, roles, 30 + 14);
    history.starts = (version.placed.iter())
        .map(|&(h, partition)| match (h, partition) {
            (O, _) => 2 * H / 10,
            (_, 0) => 4 * H / 10,
            _ => 7 * H / 10,
        })
        .collect();
    history.faults = vec![cut(&inside, &outside, cut_at, back_at, 3)];
    let mut hosts = run(&History {
        until: 0,
        ..history.clone()
    });
    deliver(&mut hosts, history.faults.clone(), |sent, _| {
        if sent.probe && sent.kind % 2 == 1 {
            H / 2
        } else {
            0
        }
    });
    hosts.run_until(history.until);
    let seen = named(&hosts);
    shown("one window of three", &seen);
    let returns = [34, 64, 94, 124].map(|tenths| AT + tenths * H / 10 + H / 20);
    assert_eq!(
        taken(&hosts, O, X, cut_at),
        returns,
        "premise: O takes one heartbeat of the owner in every third window"
    );
    for h in without(&outside, &[O]) {
        assert_eq!(
            taken(&hosts, h, X, cut_at),
            returns,
            "premise: host {h} takes one heartbeat of the owner in every third window"
        );
    }
    assert_eq!(
        seen,
        Named::new(),
        "the owner runs and every host outside its partition takes its heartbeat in one window of three"
    );
}
