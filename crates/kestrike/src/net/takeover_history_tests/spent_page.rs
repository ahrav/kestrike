use super::readmitted::restart_of;
use super::*;
use crate::failover::records::CoveragePage;
use crate::net::client::Invalidated;
use crate::net::upload::UploadOutcome;
use crate::storage::store::Key;
use crate::storage::store::sim::MemLog;

/// 19 bytes of the page's fixed part and two entries of 48.
const TWO_ENTRIES: u32 = 115;

const REFERENCE_WORDS: [(u8, u64); 5] = [
    (1, 0x43ce_147d_28c6_8f83),
    (2, 0x7312_9d90_5d10_38bf),
    (3, 0x192a_fb4d_7ef3_8b25),
    (4, 0xcfcf_4be5_dc0d_62ad),
    (5, 0xe868_7c3e_ecce_d942),
];

const SPENDING: [u8; 3] = [1, 2, 3];
const SPENT: u8 = 4;
const OTHER_PAGE: u8 = 5;

const OBJECT: &[u8] = b"meta and the body";

const _: () = assert!(Status::AttemptExhausted as u16 == 27);

fn named(last: u8) -> [u8; 32] {
    let mut key = [0; 32];
    key[..8].copy_from_slice(b"tenant-a");
    key[31] = last;
    key
}

#[derive(Debug, PartialEq, Eq)]
struct Ended {
    outcome: UploadOutcome,
    refused_begins: u64,
    granted_begins: u64,
}

pub(super) struct Turned<'t, 'w> {
    pub(super) serving: &'t mut Serving<'w>,
    pub(super) pages: StoreClient<Shared, MemLog>,
}

/// The assertion of [`Turned::invalidate`] that an INVALIDATED of another INVALIDATE than the client's fails.
pub(super) const OTHER_ANSWER: &str =
    "the INVALIDATED names another INVALIDATE than the one the client sent";

impl Turned<'_, '_> {
    fn until<R>(&mut self, what: &str, mut ended: impl FnMut(&mut Serving<'_>) -> Option<R>) -> R {
        for _ in 0..8_000 {
            if let Some(answer) = ended(self.serving) {
                return answer;
            }
            let now = self.serving.step();
            (self.serving.owner)
                .cover_pending(&mut self.pages, &mut Vec::new(), now)
                .expect("the tenure keeps its fencing");
        }
        panic!("{what} did not end");
    }

    pub(super) fn invalidate(&mut self, key: [u8; 32], high: u64) {
        let sent = (self.serving.client).invalidate(key, 0, high);
        let request = sent.expect("the link takes the INVALIDATE");
        let epoch = (self.serving.client.session_epoch()).expect("the session of the INVALIDATE");
        let answered = self.until("the INVALIDATE", |serving| {
            serving.client.take_invalidated()
        });
        assert_eq!(answered.request, request);
        let asked = Invalidated {
            request,
            key,
            low: 0,
            high,
            epoch,
        };
        assert!(
            answered == asked,
            "{OTHER_ANSWER}: {answered:?}, asked {asked:?}"
        );
    }

    fn put(&mut self, key: [u8; 32], version: u64) -> Ended {
        let before = self.serving.owner.put_report();
        let now = self.serving.step();
        let put = (self.serving.client).put(key, CacheVersion(version), now, 30_000_000);
        let id = put.expect("an upload's place");
        let body = OBJECT.len() as u32 - METADATA;
        let (mut prepared, mut supplied) = (false, false);
        let outcome = self.until("the PUT", |serving| {
            let client = &mut serving.client;
            prepared = prepared || client.prepare(id, METADATA, body, 60_000).is_ok();
            supplied = supplied || client.supply(id, 0, OBJECT).is_ok();
            client.put_outcome(id)
        });
        self.until("the PUT's retire", |serving| {
            serving.client.retire(id).then_some(())
        });
        let after = self.serving.owner.put_report();
        Ended {
            outcome,
            refused_begins: after.refused_other - before.refused_other,
            granted_begins: after.begun - before.begun,
        }
    }

    fn get(&mut self, key: [u8; 32]) -> (Fetched, Vec<u8>) {
        let (id, mut bytes) = (self.serving.send(key), Vec::new());
        let outcome = self.until("the GET", |serving| {
            collect(&mut serving.client, id, &mut bytes);
            serving.client.outcome(id)
        });
        assert!(self.serving.client.retire(id));
        (outcome, bytes)
    }
}

fn stored(world: &World, page: u16) -> CoveragePage {
    let key = Key::Page(world.shard, page);
    let read = store_client(&world.records).read::<CoveragePage>(key);
    read.expect("a stored page").value().clone()
}

fn refuses_and_publishes(world: &mut World, taken: Restarted, tenure: &str, version: u64) {
    serve(world, taken, Source::Named, |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "{tenure} loads warm");
        assert!(serving.open_suffix(&world.records), "{tenure}'s suffix");
        let pages = store_client(&world.records);
        let mut turned = Turned { serving, pages };
        if !stored(world, 1).saturated {
            assert_eq!(tenure, "C", "the page stays spent");
            for last in SPENDING {
                turned.invalidate(named(last), 1);
            }
        }
        assert!(stored(world, 1).saturated && !stored(world, 0).saturated);

        for asked in [0, 9] {
            let refused = Ended {
                outcome: UploadOutcome::Failed(Status::AttemptExhausted),
                refused_begins: 1,
                granted_begins: 0,
            };
            let ended = turned.put(named(SPENT), asked);
            assert_eq!(ended, refused, "{tenure} at version {asked}");
        }
        let published = Ended {
            outcome: UploadOutcome::Published,
            refused_begins: 0,
            granted_begins: 1,
        };
        let key = named(OTHER_PAGE);
        assert_eq!(turned.put(key, version), published, "{tenure}");
        let read = turned.get(key);
        assert_eq!(read, (Fetched::Complete, OBJECT.to_vec()), "{tenure}");
        turned.invalidate(key, version);
    });
}

#[test]
fn a_spent_page_refuses_a_put_and_the_other_page_takes_one_through_a_restart_and_a_takeover() {
    for (last, word) in REFERENCE_WORDS {
        assert_eq!(word % 2 == 0, last == OTHER_PAGE, "key {last}");
    }
    crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(TWO_ENTRIES));
    let mut world = World::new(4, false);
    world.uploads = true;
    let (taken, _) = world.takeover(c_host());
    refuses_and_publishes(&mut world, taken.expect("C's takeover"), "C", 1);
    let (restarted, _) = restart_of(&world, c_host());
    let restarted = restarted.expect("C's restart");
    refuses_and_publishes(&mut world, restarted, "C restarted", 2);
    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    refuses_and_publishes(&mut world, taken.expect("D's takeover"), "D", 3);
}
