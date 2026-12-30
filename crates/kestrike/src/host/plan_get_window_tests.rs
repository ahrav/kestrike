//! Clients fetch the largest object from a planned owner over simulated links.

use std::sync::atomic::Ordering;

use super::{
    LARGEST, LIMITS, Round, SLOTS, Volume, WINDOW, configured, get, object_key, planned, put,
    tenure,
};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::plan::Plan;
use crate::host::recover::Role;
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::net::{GET_WINDOW, Kind, Outcome as Fetched, UploadOutcome};

const FRAGMENTS: u32 = 31;

/// A case ends when all GETs finish or `PATIENCE` rounds elapse after they start, whichever comes first.
const PATIENCE: u64 = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    rounds: Option<u64>,
    data: Vec<u32>,
    held: usize,
}

fn plan(clients: u8) -> (Config, Plan) {
    let config = Config {
        endpoint: crate::net::owner_tests::OWNER.endpoint,
        volume_iops: Some(32_000),
        ..configured()
    };
    let config = super::clients::crowded(config, clients);
    let plan = planned(&config).expect("the clients plan");
    (config, plan)
}

/// Each client starts `gets` GETs in one round, and each link applies `rules` from that round on.
fn asked((config, plan): &(Config, Plan), window: u32, gets: usize, rules: &[Rule]) -> Vec<Asked> {
    let clients = config.clients.len();
    LIMITS.set(Some(config.limits));
    SLOTS.set(Some(gets as u32 + 1));
    WINDOW.set(Some(window));
    let volume = Volume::fresh(plan, config.volume_bytes);
    let byte = |at: usize| (at / 8_192 + at % 251) as u8;
    let object: Vec<u8> = (0..LARGEST).map(byte).collect();
    let (mut upload, mut filled) = (None, None);
    let mut lanes = vec![vec![(None, None); gets]; clients];
    let mut ended = vec![None; clients];
    let mut data = vec![Vec::new(); clients];
    let (mut rounds, mut start) = (0_u64, u64::MAX);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if filled.is_none() {
            let client = &mut round.clients[0];
            (filled, _) = put(client, &mut upload, (object_key(1), 0), &object, round.now);
            if filled.is_some() {
                start = rounds + 1_000;
            }
        }
        let Some(since) = rounds.checked_sub(start) else {
            return;
        };
        if since == 0 {
            for net in round.nets {
                let chain = Chain::new(rules.to_vec(), &[rules.len()], &MANIFEST);
                let chain = chain.expect("a chain within the manifest");
                net.borrow_mut().set_rules(chain);
            }
        }
        for (peer, lanes) in lanes.iter_mut().enumerate() {
            for (fetch, got) in lanes.iter_mut().filter(|(_, got)| got.is_none()) {
                *got = get(&mut round.clients[peer], fetch, object_key(1), round.now);
            }
            if ended[peer].is_none() && lanes.iter().all(|(_, got)| got.is_some()) {
                ended[peer] = Some(since);
            }
        }
        if ended.iter().all(Option::is_some) || since == PATIENCE {
            for (data, net) in data.iter_mut().zip(round.nets) {
                let net = net.borrow();
                assert_eq!(net.rules().overflow(), None, "each frame is captured");
                let sent = net.rules().captures().iter();
                let sent = sent.filter(|frame| frame.toward == 0 && frame.kind == Some(Kind::Data));
                *data = sent.filter_map(|frame| frame.index).collect();
            }
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(plan, config.volume_bytes, fresh, (clients, false), script);
    LIMITS.set(None);
    SLOTS.set(None);
    WINDOW.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(filled, Some(UploadOutcome::Published));
    let whole = Some((Fetched::Complete, object));
    let peers = lanes.into_iter().zip(ended).zip(data);
    let peers = peers.map(|((lanes, rounds), data)| {
        for (_, got) in &lanes {
            assert!(
                got.is_none() || *got == whole,
                "an ended GET holds the object"
            );
        }
        let open = lanes.iter().find_map(|(fetch, _)| fetch.as_ref());
        Asked {
            rounds,
            data,
            held: open.map_or(0, |(_, bytes)| bytes.len() / 8_192),
        }
    });
    peers.collect()
}

fn data_of(first: u32, last: u32) -> Selector {
    let fragments = Selector::Fragments { first, last };
    Selector::All(vec![Selector::Kind(Kind::Data), fragments])
}

#[test]
fn a_hit_of_the_largest_object_leaves_in_one_part_and_a_session_of_an_older_end_serves_it_in_two() {
    let receipts = Selector::All(vec![Selector::Toward(1), Selector::Kind(Kind::Ack)]);
    let unreceipted = Rule::new(receipts, Effect::Drop);
    let whole: Vec<u32> = (0..FRAGMENTS).collect();
    let new = plan(1);
    let mut older = new.clone();
    older.1.owner.caps.window = 16;
    for (name, owner, client, part) in [
        ("both ends new", &new, GET_WINDOW, 31),
        ("an older client", &new, 16, 16),
        ("an older owner", &older, GET_WINDOW, 16),
    ] {
        let [seen] = &asked(owner, client, 1, std::slice::from_ref(&unreceipted))[..] else {
            panic!("one client asks");
        };
        assert_eq!(
            (seen.rounds.is_some(), &seen.data[..part]),
            (part == 31, &whole[..part]),
            "{name}: the first part, with every receipt lost on its way"
        );
        assert_eq!(seen.held, if part == 31 { 0 } else { part }, "{name}");
        let [seen] = &asked(owner, client, 1, &[])[..] else {
            panic!("one client asks");
        };
        assert!(
            seen.rounds.is_some() && seen.data == whole,
            "{name}: {seen:?}"
        );
    }
}

#[test]
fn a_datagram_lost_in_a_hit_of_one_part_is_sent_once_more_and_no_other_is() {
    let plan = plan(1);
    let clean = asked(&plan, GET_WINDOW, 1, &[])[0].rounds;
    let clean = clean.expect("a hit that loses nothing ends");
    for lost in 0..FRAGMENTS {
        let rule = Rule::new(data_of(lost, lost), Effect::Drop).window(0, 1);
        let [seen] = &asked(&plan, GET_WINDOW, 1, &[rule])[..] else {
            panic!("one client asks");
        };
        let mut sent = seen.data.clone();
        sent.sort_unstable();
        let mut expected: Vec<u32> = (0..FRAGMENTS).chain([lost]).collect();
        expected.sort_unstable();
        assert_eq!(sent, expected, "fragment {lost} is lost");
        let late = if lost + 1 == FRAGMENTS { 30 } else { 10 };
        let rounds = seen.rounds.expect("a hit that loses one datagram ends");
        assert!(
            rounds <= clean + late,
            "fragment {lost}: {rounds} rounds beside {clean}"
        );
    }
}

#[test]
fn five_clients_that_ask_25_large_hits_each_at_one_instant_are_sent_each_fragment_once_and_a_lost_run_again()
 {
    const GETS: usize = 25;
    let plan = plan(5);
    let once: Vec<u32> = (0..FRAGMENTS).flat_map(|at| [at; GETS]).collect();
    for lost in [0, 8] {
        let rule = Rule::new(data_of(0, FRAGMENTS), Effect::Drop).window(200, lost);
        for (peer, seen) in asked(&plan, GET_WINDOW, GETS, &[rule]).iter().enumerate() {
            let mut expected = once.clone();
            let run = seen.data.iter().skip(200).take(lost as usize);
            expected.extend(run);
            expected.sort_unstable();
            let mut sent = seen.data.clone();
            sent.sort_unstable();
            assert!(seen.rounds.is_some(), "client {peer}: each hit ends");
            assert_eq!(sent, expected, "client {peer}: {lost} datagrams lost");
        }
    }
}
