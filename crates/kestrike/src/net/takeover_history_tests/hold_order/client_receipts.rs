//! What each client GET receives of a warm load at the cap of a coverage page, over two fault-free takeovers.
//!
//! Tenure A's named checkpoint holds objects 1 to 4, of which 1 and 2 lie on one coverage page and 3 and 4 on the
//! other. C takes the shard over, loads that checkpoint warm, answers a GET of each object, and acknowledges
//! INVALIDATEs of 84 or 85 distinct keys on the page of 1 and 2, none of them an object's key. D takes the shard over
//! and loads the same checkpoint. A stored page takes 19 bytes and 48 for each entry and is bounded at 4096, so it
//! holds 84 entries: 19 + 84 * 48 = 4051, and one more is 4099. C's last INVALIDATE has a page write of its own, so
//! that write alone takes the page from 84 entries past the cap.
//!
//! Each GET is asserted by its own terminal and its own bytes. A count of the GETs that completed, or a list of them,
//! would not do: it reads the same where a GET times out in the place of a miss, and where a GET gets another
//! object's bytes. Nothing here says why D's owner misses. The world records its events as it does for every history,
//! and no case hands them to an oracle.

use super::*;
use crate::failover::records::{CoveragePage, PageFormat};
use crate::storage::page_coverage::{Entry, decode_entries};

/// The tenures of C and D: the shard's generation 3, and two epochs more for each takeover.
const C: Tenure = Tenure { g: 3, a: 10 };
const D: Tenure = Tenure { g: 3, a: 12 };
/// C's session, which its fence wrote on every page: `g * 2^32 + a`.
const C_SESSION: u64 = 3 * (1 << 32) + 10;
/// The INVALIDATEs held ahead of one run of the page writes, at most.
const BATCH: usize = 64;

/// What one GET gave its client: the terminal, and the bytes it surfaced.
type Received = (GetEnd, Vec<u8>);

/// The end of a GET that the owner decided as `outcome`.
fn by_owner(outcome: Fetched) -> GetEnd {
    GetEnd {
        outcome,
        decided_by: Decider::Owner,
        sent: true,
    }
}

/// Object `n`'s seeded bytes, whole: 4 of metadata and 40 of body.
fn whole(n: u8) -> Received {
    let bytes = content(n, first(n));
    assert_eq!(bytes.len(), 44, "premise: object {n}");
    (by_owner(Fetched::Complete), bytes)
}

/// The owner's miss, with no byte.
fn nothing() -> Received {
    (by_owner(Fetched::Missing), Vec::new())
}

/// One GET of each of objects 1 to 4, each asked behind the end of the one before it.
fn four_gets(world: &mut World, serving: &mut Serving<'_>) -> [Received; 4] {
    [1, 2, 3, 4].map(|n| {
        let mut get = serving.ask(n, &[first(n)]);
        let end = serving.finish(world, &mut get);
        (end, get.bytes)
    })
}

/// The stored coverage page of objects 1 and 2, with its entries sorted.
fn stored_page(world: &World) -> (CoveragePage, Vec<Entry>) {
    let mut client = store_client(&world.records);
    let read = client.read::<CoveragePage>(world.page_key(1));
    let page = read.expect("a stored page").value().clone();
    let mut entries = decode_entries(&page.entries).expect("entries that decode");
    entries.sort_unstable();
    (page, entries)
}

/// `tenure`'s load committed warm from A's checkpoint.
fn loaded(world: &World, serving: &Serving<'_>, outcome: MetadataOutcome, tenure: Tenure) {
    let opened = (outcome, serving.tenure, serving.owner.warm_committed());
    assert_eq!(opened, (MetadataOutcome::Open, tenure, true), "premise");
    let named = Some(world.a.named);
    assert_eq!(serving.restores, named, "premise: A's checkpoint");
}

/// Holds `requests` and runs their page writes. Returns every entry that the writes acknowledged, sorted, an entry
/// acknowledged twice as two.
fn receipts(world: &World, serving: &mut Serving<'_>, requests: &[Entry]) -> Vec<Entry> {
    for (key, interval) in requests {
        hold(serving, key, *interval);
    }
    let mut acknowledged = Vec::new();
    for _ in 0..64 {
        let now = serving.step();
        let mut client = store_client(&world.records);
        (serving.owner)
            .cover_pending(&mut client, &mut acknowledged, now)
            .expect("premise: C keeps its fencing");
        if serving.owner.held_invalidations() == 0 {
            break;
        }
    }
    acknowledged.sort_unstable();
    acknowledged
}

/// C acknowledges INVALIDATEs of `keys` distinct keys on the page of objects 1 and 2, the last by a write of its own,
/// and D loads behind it. Returns what D's four GETs received. `saturated` is the state that C's last write leaves
/// the stored page in; ahead of that write the page holds every entry before it.
fn behind(keys: u64, saturated: bool) -> [Received; 4] {
    let mut world = World::new(4, false);
    let shares = |n: &u8| world.page_key(*n) == world.page_key(1);
    let on_page: Vec<u8> = (1..=4).filter(shares).collect();
    assert_eq!(on_page, [1, 2], "premise: the objects of the page");
    serve_taken(&mut world, c_host(), |world, serving, outcome| {
        loaded(world, serving, outcome, C);
        let served = four_gets(world, serving);
        assert_eq!(served, [1, 2, 3, 4].map(whole), "C serves every object");

        let pages = restart_tests::shard_now(&world.records).pages;
        let own = page_of(&object_key(1), pages);
        let requests = (0..keys).map(|i| (other_key(i, pages, own), interval()));
        let mut requests: Vec<Entry> = requests.collect();
        requests.sort_unstable();
        let distinct: BTreeSet<[u8; 32]> = requests.iter().map(|(key, _)| *key).collect();
        assert_eq!(distinct.len() as u64, keys, "premise: distinct keys");
        let (last, ahead) = requests.split_last().expect("premise: a last INVALIDATE");
        for batch in ahead.chunks(BATCH) {
            let receipts = receipts(world, serving, batch);
            assert_eq!(receipts, batch, "one receipt for each request");
        }
        let (page, entries) = stored_page(world);
        let state = (page.fence, page.saturated, page.format);
        assert_eq!(state, (C_SESSION, false, PageFormat::Hashed), "ahead");
        assert_eq!(entries, ahead, "ahead of the last write");

        let receipt = receipts(world, serving, &[*last]);
        assert_eq!(receipt, [*last], "one receipt for the last request");
        let (page, entries) = stored_page(world);
        let state = (page.fence, page.saturated, page.format);
        assert_eq!(state, (C_SESSION, saturated, PageFormat::Hashed), "behind");
        let held: &[Entry] = if saturated { &[] } else { &requests };
        assert_eq!(entries, held, "behind the last write");
    });
    world.designate_fresh();
    serve_taken(&mut world, d_host(), |world, serving, outcome| {
        loaded(world, serving, outcome, D);
        four_gets(world, serving)
    })
}

/// The page holds 84 entries and reads unsaturated: each of D's GETs receives its object's seeded bytes whole.
#[test]
fn a_page_filled_to_its_cap_leaves_every_get_of_the_next_tenure_its_whole_object() {
    assert_eq!(behind(84, false), [1, 2, 3, 4].map(whole));
}

/// The 85th entry saturates the page, which then excludes every version of every key on it: D's owner answers the
/// GETs of objects 1 and 2 with its miss and no byte, and the GETs of objects 3 and 4, off the page, receive their
/// own seeded bytes whole.
#[test]
fn a_page_one_entry_past_its_cap_costs_the_next_tenure_s_clients_the_objects_on_it_and_no_other() {
    let received = behind(85, true);
    assert_eq!(received, [nothing(), nothing(), whole(3), whole(4)]);
}
