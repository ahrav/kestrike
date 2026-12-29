//! Clients upload large objects to a planned owner over simulated links that share one receive ring.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use super::{
    KEPT, LIMITS, RING, Round, SLOTS, SOURCES, Volume, WINDOW, configured, object_key, planned,
    tenure,
};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::plan::Plan;
use crate::host::recover::Role;
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::net::{FragmentGeometry, GET_WINDOW, Kind, RequestId, UploadOutcome};
use crate::storage::CacheVersion;

/// The body of an upload: 30 fragments.
const BODY: usize = 241_011;

/// The round in which every upload begins, behind the round that opens the last session.
const BEGIN: u64 = 200;

/// A case ends when every upload ends or `PATIENCE` rounds after the uploads begin.
const PATIENCE: u64 = 2_000;

#[derive(Debug, Clone, Default)]
struct Upload {
    id: Option<RequestId>,
    prepared: bool,
    supplied: bool,
    outcome: Option<UploadOutcome>,
}

#[derive(Debug)]
struct Burst {
    /// For each client, the times each fragment index left it.
    sent: Vec<BTreeMap<u32, usize>>,
    published: usize,
    missed: u64,
    rounds: Option<u64>,
}

impl Burst {
    fn fragments(&self) -> usize {
        self.sent.iter().flat_map(BTreeMap::values).sum()
    }
}

fn plan(clients: u8) -> (Config, Plan) {
    plan_of(clients, configured().keys_max)
}

fn plan_of(clients: u8, keys_max: u64) -> (Config, Plan) {
    let config = Config {
        keys_max,
        endpoint: crate::net::owner_tests::OWNER.endpoint,
        volume_iops: Some(32_000),
        ..configured()
    };
    let config = super::clients::crowded(config, clients);
    let plan = planned(&config).expect("the clients plan");
    (config, plan)
}

/// Each client begins `each` uploads in one round. A client sends every granted fragment in the round it reads the
/// grant, and each link applies `rules`.
fn burst((config, plan): &(Config, Plan), window: u32, each: usize, rules: &[Rule]) -> Burst {
    let clients = config.clients.len();
    LIMITS.set(Some(config.limits));
    SLOTS.set(Some(each as u32));
    WINDOW.set(Some(window));
    SOURCES.set(Some(32 * each as u32));
    RING.set(Some(512));
    KEPT.set(Some(plan.dataplane().reserve));
    let volume = Volume::fresh(plan, config.volume_bytes);
    let object: Vec<u8> = (0..BODY).map(|at| (at / 8_192 + at % 251) as u8).collect();
    let mut uploads = vec![vec![Upload::default(); each]; clients];
    let mut seen = Burst {
        sent: vec![BTreeMap::new(); clients],
        published: 0,
        missed: 0,
        rounds: None,
    };
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        if rounds == 0 {
            for net in round.nets {
                let chain = Chain::new(rules.to_vec(), &[rules.len()], &MANIFEST);
                let chain = chain.expect("a chain within the manifest");
                net.borrow_mut().set_rules(chain);
            }
        }
        rounds += 1;
        if rounds < BEGIN || round.stop.load(Ordering::Relaxed) {
            return;
        }
        for (peer, uploads) in uploads.iter_mut().enumerate() {
            let client = &mut round.clients[peer];
            for turn in 0..64 {
                for (at, upload) in uploads.iter_mut().enumerate() {
                    let Some(id) = upload.id else {
                        let key = object_key((peer * each + at) as u8);
                        let id = client.put(key, CacheVersion(0), round.now, 2_000_000);
                        upload.id = Some(id.expect("a session holds each upload"));
                        continue;
                    };
                    if upload.outcome.is_some() {
                        continue;
                    }
                    upload.outcome = client.put_outcome(id);
                    if !upload.prepared {
                        upload.prepared = client.prepare(id, 0, BODY as u32, 60_000).is_ok();
                    } else if let Some(first) = client.put_first(id).filter(|_| !upload.supplied) {
                        let total = BODY as u64;
                        for index in 0..FragmentGeometry::cut_fragments(first, total) as u32 {
                            let range = FragmentGeometry::cut_fragment(first, index, total);
                            let piece = &object[range.start as usize..range.end as usize];
                            client.supply(id, index, piece).expect("a source slot");
                        }
                        upload.supplied = true;
                    }
                }
                if turn > 0 || rounds > BEGIN {
                    client.poll(round.now);
                }
            }
        }
        let ended = uploads
            .iter()
            .flatten()
            .all(|upload| upload.outcome.is_some());
        if ended || rounds == BEGIN + PATIENCE {
            seen.rounds = ended.then_some(rounds - BEGIN);
            for (sent, net) in seen.sent.iter_mut().zip(round.nets) {
                let net = net.borrow();
                assert_eq!(net.rules().overflow(), None, "each frame is captured");
                let frames = net.rules().captures().iter();
                for frame in frames.filter(|frame| frame.kind == Some(Kind::PutData)) {
                    let index = frame.index.expect("an index");
                    *sent.entry(index).or_default() += 1;
                }
                seen.missed += net.report(1).missed;
            }
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(plan, config.volume_bytes, fresh, (clients, false), script);
    for cell in [&SLOTS, &WINDOW, &SOURCES, &KEPT] {
        cell.set(None);
    }
    LIMITS.set(None);
    RING.set(None);
    assert_eq!(exit, Exit::Stopped);
    let published = |upload: &&Upload| upload.outcome == Some(UploadOutcome::Published);
    seen.published = uploads.iter().flatten().filter(published).count();
    seen
}

fn receipts_lost() -> Rule {
    let receipts = Selector::All(vec![Selector::Toward(0), Selector::Kind(Kind::PutAck)]);
    Rule::new(receipts, Effect::Drop)
}

#[test]
fn an_upload_into_an_idle_owner_needs_no_receipt_and_a_client_of_16_sends_16_ahead_of_one() {
    let plan = plan(1);
    let seen = burst(&plan, GET_WINDOW, 1, &[receipts_lost()]);
    assert_eq!((seen.published, seen.fragments()), (1, 30), "{seen:?}");
    let seen = burst(&plan, 16, 1, &[]);
    assert_eq!((seen.published, seen.fragments()), (1, 30), "{seen:?}");
    let older = burst(&plan, 16, 1, &[receipts_lost()]);
    let highest = older.sent[0].keys().max().copied();
    assert_eq!((older.published, highest), (0, Some(15)), "{older:?}");
}

#[test]
fn uploads_that_begin_at_one_instant_lose_no_fragment_to_a_ring_of_512() {
    for (keys, each) in [(1_024, 6), (1_024, 8), (98_240, 12)] {
        let plan = plan_of(4, keys);
        let uploads = 4 * each;
        assert!(
            plan.1.owner.put.puts as usize >= uploads,
            "{uploads} places"
        );
        let seen = burst(&plan, GET_WINDOW, each, &[]);
        assert_eq!(
            (seen.published, seen.missed),
            (uploads, 0),
            "{uploads} uploads in {:?} rounds",
            seen.rounds
        );
    }
}
