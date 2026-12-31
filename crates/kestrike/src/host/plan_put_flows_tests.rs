//! A client uploads to a planned owner over eight flows, each with a delay of its own or dead.

use std::sync::atomic::Ordering;

use super::{
    LARGEST, LIMITS, PUTS, Round, SLOTS, SOURCES, Volume, WINDOW, configured, object_key, planned,
    tenure,
};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::recover::Role;
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::net::{FragmentGeometry, GET_WINDOW, Kind, UploadOutcome};
use crate::storage::CacheVersion;
use crate::storage::seeded::SplitMix64;

/// The round in which the upload begins, behind the round that opens the session.
const BEGIN: u64 = 200;

/// A case ends when the upload ends or `PATIENCE` rounds after it begins.
const PATIENCE: u64 = 2_000;

const AHEAD: u32 = 16;

#[derive(Debug)]
struct Uploaded {
    outcome: Option<UploadOutcome>,
    /// The kind, the index field and the port of each datagram the client sent for the upload.
    left: Vec<(Kind, u32, u16)>,
    dropped: u64,
}

impl Uploaded {
    /// The ports from which fragment `index` left, in send order.
    fn ports(&self, index: u32) -> Vec<u16> {
        let data = self.left.iter().filter(|left| left.0 == Kind::PutData);
        data.filter(|left| left.1 == index)
            .map(|left| left.2)
            .collect()
    }
}

/// One client uploads an object of `body` bytes. A datagram of port `p` arrives `lag[p]` rounds late, port `dead`
/// loses each of its datagrams, and the first send of each fragment of `lost` is lost. The client polls until it has
/// sent every datagram that is due in a round.
fn uploaded(body: usize, lag: [u64; 8], dead: Option<u16>, lost: std::ops::Range<u32>) -> Uploaded {
    uploaded_behind(false, body, lag, (dead, lost))
}

fn uploaded_behind(
    authority: bool,
    body: usize,
    lag: [u64; 8],
    (dead, lost): (Option<u16>, std::ops::Range<u32>),
) -> Uploaded {
    let config = Config {
        endpoint: crate::net::owner_tests::OWNER.endpoint,
        volume_iops: Some(32_000),
        ..configured()
    };
    let config = super::clients::crowded(config, 1);
    let mut plan = planned(&config).expect("the client's plan");
    plan.owner.put.ahead_large = AHEAD;
    LIMITS.set(Some(config.limits));
    SLOTS.set(Some(2));
    WINDOW.set(Some(GET_WINDOW));
    SOURCES.set(Some(33));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object: Vec<u8> = (0..body).map(|at| (at / 8_192 + at % 251) as u8).collect();
    let (mut id, mut prepared, mut supplied) = (None, false, 0);
    let (mut outcome, mut rounds, mut left) = (None, 0_u64, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if rounds < BEGIN {
            return;
        }
        let client = &mut round.clients[0];
        if rounds == BEGIN {
            let data = Selector::All(vec![Selector::Kind(Kind::PutData), Selector::Toward(1)]);
            let rule = Rule::new(data, Effect::Drop).window(lost.start, lost.len() as u32);
            let chain = Chain::new(vec![rule], &[1], &MANIFEST);
            let mut net = round.nets[0].borrow_mut();
            net.set_rules(chain.expect("a chain within the manifest"));
            net.part_flows(lag, dead);
            drop(net);
            let begun = client.put(object_key(1), CacheVersion(0), round.now, 2_000_000);
            id = Some(begun.expect("an active session"));
        }
        let id = id.expect("the upload began");
        for _ in 0..8 {
            let named = client
                .put_receipt(id)
                .is_some_and(|(serial, ..)| serial != 0);
            if !prepared {
                prepared =
                    (named || !authority) && client.prepare(id, 0, body as u32, 60_000).is_ok();
            } else if let Some(first) = client.put_first(id) {
                let total = body as u64;
                while u64::from(supplied) < FragmentGeometry::cut_fragments(first, total) {
                    let range = FragmentGeometry::cut_fragment(first, supplied, total);
                    let piece = &object[range.start as usize..range.end as usize];
                    if client.supply(id, supplied, piece).is_err() {
                        break;
                    }
                    supplied += 1;
                }
            }
            client.poll(round.now);
            outcome = outcome.or(client.put_outcome(id));
        }
        if outcome.is_some() || rounds == BEGIN + PATIENCE {
            let net = round.nets[0].borrow();
            let sent = &net.flows().expect("parted flows").left;
            left = sent
                .iter()
                .filter_map(|&(kind, index, port)| Some((kind?, index, port)))
                .collect();
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
    LIMITS.set(None);
    for cell in [&SLOTS, &WINDOW, &SOURCES] {
        cell.set(None);
    }
    assert_eq!(exit, Exit::Stopped);
    let dropped = PUTS
        .take()
        .expect("the owner reports its PUTs")
        .ahead_dropped;
    Uploaded {
        outcome,
        left,
        dropped,
    }
}

#[test]
fn an_upload_of_31_fragments_leaves_over_eight_ports_and_is_sent_once_where_the_flows_reorder_it() {
    for lag in [[0; 8], [0, 4, 1, 3, 2, 4, 0, 3], [3, 0, 0, 0, 0, 0, 0, 0]] {
        let seen = uploaded(LARGEST, lag, None, 0..0);
        assert_eq!(seen.outcome, Some(UploadOutcome::Published), "{lag:?}");
        for index in 0..31 {
            let own = if index < AHEAD { 0 } else { (index % 8) as u16 };
            assert_eq!(seen.ports(index), [own], "fragment {index} under {lag:?}");
        }
        let control = seen.left.iter().filter(|left| left.0 != Kind::PutData);
        let ports: Vec<u16> = control.map(|left| left.2).collect();
        assert_eq!(ports, [0, 0], "BEGIN and PREPARE under {lag:?}");
    }
}

#[test]
fn an_upload_whose_flow_is_dead_is_published_by_resends_from_the_next_port() {
    for dead in 1..8_u16 {
        let seen = uploaded(LARGEST, [0; 8], Some(dead), 0..0);
        assert_eq!(seen.outcome, Some(UploadOutcome::Published), "port {dead}");
        for index in (AHEAD..31).filter(|index| index % 8 == u32::from(dead)) {
            let ports = seen.ports(index);
            assert_eq!(
                ports[..2],
                [dead, (dead + 1) % 8],
                "fragment {index} leaves the dead port {dead} for the next one"
            );
        }
    }
}

#[test]
fn an_upload_of_one_fragment_leaves_whole_from_its_slot_s_port() {
    let seen = uploaded(8_192, [0, 9, 9, 9, 9, 9, 9, 9], None, 0..0);
    assert_eq!(seen.outcome, Some(UploadOutcome::Published));
    let whole = [
        (Kind::PutBegin, 0, 0),
        (Kind::PutPrepare, 0, 0),
        (Kind::PutData, 0, 0),
    ];
    assert_eq!(seen.left, whole);
}

/// Below nine fragments, and among the last eight, no later fragment of a lost one's port exists.
#[test]
fn a_lost_fragment_goes_again_alone() {
    let one = |at: u32| at..at + 1;
    for (count, losses) in [
        (3, vec![one(0), one(1), one(2), 0..2]),
        (9, vec![one(0), one(4), one(8), 1..3]),
        (30, vec![one(0), one(12), one(22), one(29), 26..28]),
    ] {
        for lost in losses {
            let seen = uploaded(count * 8_192 - 1_000, [0; 8], None, lost.clone());
            assert_eq!(
                seen.outcome,
                Some(UploadOutcome::Published),
                "{lost:?} of {count}"
            );
            let sends: Vec<usize> = (0..count as u32).map(|at| seen.ports(at).len()).collect();
            let once: Vec<usize> = (0..count as u32)
                .map(|at| 1 + usize::from(lost.contains(&at)))
                .collect();
            assert_eq!(sends, once, "{lost:?} of {count}");
        }
    }
}

#[test]
fn a_first_window_meets_its_prepare_whatever_the_order_of_the_flows() {
    let mut draws = SplitMix64::new(17);
    for (body, count) in [(15_743, 2), (241_011, 30)] {
        for authority in [false, true] {
            for _ in 0..16 {
                let lag = std::array::from_fn(|_| draws.next_u64() % 6);
                let seen = uploaded_behind(authority, body, lag, (None, 0..0));
                let told = (body, authority, lag);
                assert_eq!(seen.outcome, Some(UploadOutcome::Published), "{told:?}");
                let data = seen.left.iter().filter(|left| left.0 == Kind::PutData);
                assert_eq!(data.count(), count as usize, "{told:?}: {:?}", seen.left);
                for index in 0..AHEAD.min(count) {
                    assert_eq!(seen.ports(index), [0], "fragment {index} of {told:?}");
                }
                assert_eq!(seen.dropped, 0, "{told:?}: {:?}", seen.left);
            }
        }
    }
}
