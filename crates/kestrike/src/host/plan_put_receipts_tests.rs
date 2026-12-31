use std::sync::atomic::Ordering;

use super::{
    LARGEST, LIMITS, Round, SLOTS, SOURCES, Volume, WINDOW, configured, object_key, planned, tenure,
};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::recover::Role;
use crate::net::rules::{Chain, MANIFEST};
use crate::net::{FragmentGeometry, Kind, UploadOutcome};
use crate::storage::CacheVersion;

const BEGIN_ROUND: u64 = 200;

const FRAGMENTS: u32 = 32;

const PLAN_WINDOW: u32 = 16;

const POLLS_A_ROUND: usize = 8;

fn kinds_indexes_and_rounds_sent(window: u32, slots: u32) -> Vec<(Kind, u32, u64)> {
    let config = Config {
        endpoint: crate::net::owner_tests::OWNER.endpoint,
        volume_iops: Some(32_000),
        ..configured()
    };
    let config = super::clients::crowded(config, 1);
    let plan = planned(&config).expect("the client's plan");
    assert_eq!(plan.owner.put.window, PLAN_WINDOW);
    LIMITS.set(Some(config.limits));
    SLOTS.set(Some(2));
    WINDOW.set(Some(window));
    SOURCES.set(Some(slots));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object: Vec<u8> = (0..LARGEST).map(|at| (at % 251) as u8).collect();
    let (mut id, mut prepared, mut supplied) = (None, false, 0_u32);
    let (mut outcome, mut rounds, mut seen, mut left) = (None, 0_u64, 0, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if rounds < BEGIN_ROUND {
            return;
        }
        let client = &mut round.clients[0];
        if rounds == BEGIN_ROUND {
            let chain = Chain::new(Vec::new(), &[0], &MANIFEST).expect("a chain of no rule");
            round.nets[0].borrow_mut().set_rules(chain);
            let begun = client.put(object_key(1), CacheVersion(0), round.now, 2_000_000);
            id = Some(begun.expect("an active session"));
        }
        let id = id.expect("the upload began");
        for _ in 0..POLLS_A_ROUND {
            prepared = prepared || client.prepare(id, 0, LARGEST as u32, 60_000).is_ok();
            if let Some(first) = client.put_first(id) {
                let total = LARGEST as u64;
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
        }
        outcome = outcome.or(client.put_outcome(id));
        let net = round.nets[0].borrow();
        let sent = net.rules().captures();
        left.extend(
            (sent[seen..].iter())
                .filter(|frame| frame.toward == 1)
                .filter_map(|frame| Some((frame.kind?, frame.index.unwrap_or(0), rounds))),
        );
        seen = sent.len();
        if outcome.is_some() || rounds == BEGIN_ROUND + 1_000 {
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
    assert_eq!(outcome, Some(UploadOutcome::Published));
    left
}

#[test]
fn each_window_of_fragments_leaves_one_round_behind_the_one_before_it() {
    for (window, slots) in [(8, 33), (16, 33), (32, 33), (16, 8), (32, 8), (32, 4)] {
        let sent = kinds_indexes_and_rounds_sent(window, slots);
        let data = sent.iter().filter(|frame| frame.0 == Kind::PutData);
        let start = data.clone().next().expect("a fragment").2;
        let data: Vec<(u32, u64)> = data.map(|frame| (frame.1, frame.2 - start)).collect();
        let group = window.min(slots).min(PLAN_WINDOW);
        let expected: Vec<(u32, u64)> = (0..FRAGMENTS)
            .map(|index| (index, u64::from(index / group)))
            .collect();
        assert_eq!(data, expected, "window {window}, {slots} source slots");
        let prepares = sent.iter().filter(|frame| frame.0 == Kind::PutPrepare);
        assert_eq!(prepares.count(), 1, "window {window}, {slots} source slots");
    }
}
