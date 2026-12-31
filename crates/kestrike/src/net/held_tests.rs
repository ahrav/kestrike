use std::num::NonZeroU16;

use super::PeerId;
use super::held::HeldPairs;
use super::owner::INVALIDATIONS;
use super::serve::Asker;
use crate::storage::CacheVersion;
use crate::storage::page_coverage::{Entry, Interval, Placed, keys_on};
use crate::storage::seeded::SplitMix64;

const PEERS: u16 = 70;
const PAGES: u64 = 6;
/// The page count of the shard whose pages 0, 300, and so on to 1,500 the case holds its entries on.
const COUNT: NonZeroU16 = NonZeroU16::new(1501).unwrap();
/// The keys the case draws for one page.
const KEYS: u64 = 24;

#[derive(Clone, Copy)]
struct Held {
    page: u16,
    entry: Entry,
    asker: Asker,
    removed: bool,
}

#[derive(Default)]
struct Model {
    on_pages: Vec<Held>,
    flights: Vec<(u16, Vec<Entry>)>,
    ended: Vec<Held>,
    kept: Vec<Held>,
}

impl Model {
    fn len(&self) -> usize {
        self.on_pages.len() + self.ended.len() + self.kept.len()
    }

    fn removed(&self) -> impl Iterator<Item = &Held> {
        self.on_pages.iter().filter(|held| held.removed)
    }

    fn unremoved(&self) -> Vec<Entry> {
        let mut waiting: Vec<_> = (self.on_pages.iter())
            .filter(|held| !held.removed)
            .collect();
        waiting.sort_by_key(|held| held.page);
        distinct(waiting.iter().map(|held| held.entry))
    }

    fn next_page(&self, after: Option<u16>, waiting: &[u16]) -> Option<u16> {
        let free = |page: &u16| {
            after.is_none_or(|after| *page > after)
                && !waiting.contains(page)
                && !self.flights.iter().any(|(flying, _)| flying == page)
        };
        self.removed().map(|held| held.page).filter(free).min()
    }

    fn kept_of(&self, peer: u16) -> Vec<u64> {
        let of = self.kept.iter().filter(|held| held.asker.peer.0 == peer);
        of.map(|held| held.asker.request).collect()
    }
}

/// [`KEYS`] keys on each of the case's pages, in page order: a held entry carries the page of its key, so the
/// case draws keys of the pages it names.
fn keys() -> Vec<Vec<[u8; 32]>> {
    let on = |page: u64| keys_on(page as u16 * 300, COUNT).take(KEYS as usize);
    (0..PAGES).map(|page| on(page).collect()).collect()
}

fn entry(keys: &[Vec<[u8; 32]>], page: u16, n: u64) -> Entry {
    let key = keys[usize::from(page / 300)][n as usize];
    let high = CacheVersion(3 + n % 3);
    (key, Interval::new(CacheVersion(3), high).unwrap())
}

fn distinct(entries: impl Iterator<Item = Entry>) -> Vec<Entry> {
    let mut seen = Vec::new();
    for entry in entries {
        if !seen.contains(&entry) {
            seen.push(entry);
        }
    }
    seen
}

#[test]
fn the_index_by_page_ends_the_pairs_that_a_walk_of_every_pair_ends() {
    let keys = keys();
    for seed in 0..64 {
        let mut rng = SplitMix64::new(seed);
        let mut below = |n: u64| rng.next_u64() % n;
        let (mut pairs, mut model) = (HeldPairs::new(PEERS), Model::default());
        for request in 0..4_000_u64 {
            let page = below(PAGES) as u16 * 300;
            match below(18) {
                0..=8 if model.len() < INVALIDATIONS => {
                    let mut held = Held {
                        page,
                        entry: entry(&keys, page, below(KEYS)),
                        asker: Asker {
                            peer: PeerId(below(u64::from(PEERS)) as u16),
                            epoch: 1,
                            request,
                            sequence: request,
                        },
                        removed: below(3) != 0,
                    };
                    let twin = pairs.find(page, |pair| pair.placed.entry() == held.entry);
                    let equal = |other: &Held| other.page == page && other.entry == held.entry;
                    let first = model.on_pages.iter().find(|other| equal(other));
                    assert_eq!(twin.is_some(), first.is_some());
                    let placed = Placed::new(held.entry, COUNT);
                    assert_eq!(placed.page(), page, "the key was drawn for the page");
                    pairs.hold(&placed, Some(held.asker), twin, held.removed);
                    held.removed = first.map_or(held.removed, |first| first.removed);
                    model.on_pages.push(held);
                }
                9 => {
                    let after = (below(2) == 0).then_some(page);
                    let waiting = [below(PAGES) as u16 * 300];
                    let next = pairs.next_page(after, &waiting);
                    assert_eq!(next, model.next_page(after, &waiting), "seed {seed}");
                    if let Some(next) = next {
                        let on = model.removed().filter(|held| held.page == next);
                        let carried = distinct(on.map(|held| held.entry));
                        let (entries, count) = pairs.carry(next);
                        assert_eq!(entries.entries(), carried, "each entry once");
                        pairs.fly(next, count);
                        model.flights.push((next, carried));
                    }
                }
                10 | 11 => {
                    let Some(at) = model.flights.iter().position(|(on, _)| *on == page) else {
                        assert!(!pairs.flying(page));
                        continue;
                    };
                    let (_, carried) = model.flights.remove(at);
                    if below(4) == 0 {
                        pairs.land(page);
                        continue;
                    }
                    let all = below(4) == 0;
                    pairs.commit(page, all);
                    let ends = |held: &Held| {
                        held.removed && held.page == page && (all || carried.contains(&held.entry))
                    };
                    let (ended, left) = model.on_pages.iter().partition(|held| ends(held));
                    model.on_pages = left;
                    let mut ended: Vec<Held> = ended;
                    let order = distinct(ended.iter().map(|held| held.entry));
                    ended.sort_by_key(|held| order.iter().position(|entry| *entry == held.entry));
                    model.ended.extend(ended);
                }
                12 | 13 => {
                    for _ in 0..below(12) {
                        let Some((place, pair)) = pairs.next_ended() else {
                            assert!(model.ended.is_empty() && !pairs.owes());
                            break;
                        };
                        let asker = pair.asker.expect("each pair has an asker");
                        let entry = pair.placed.entry();
                        let at = (model.ended.iter())
                            .position(|held| held.asker.request == asker.request)
                            .expect("a committed write covers the pair");
                        assert_eq!(model.ended[0].entry, entry, "in held order");
                        let held = model.ended.remove(at);
                        if below(2) == 0 {
                            pairs.keep(place, asker.peer);
                            model.kept.push(held);
                        } else {
                            pairs.release(place);
                        }
                    }
                }
                14 => {
                    let full = below(u64::from(PEERS)) as u16;
                    let mut taken = Vec::new();
                    pairs.offer(|asker, _| {
                        let takes = asker.peer.0 != full && taken.len() < 20;
                        if takes {
                            taken.push(asker.request);
                        }
                        takes
                    });
                    for request in taken {
                        let of = |held: &Held| held.asker.request == request;
                        let at = model.kept.iter().position(of).expect("a kept answer");
                        let peer = model.kept[at].asker.peer.0;
                        assert_eq!(model.kept_of(peer)[0], request, "in offer order");
                        model.kept.remove(at);
                    }
                }
                15 | 16 => {
                    let waiting = model.unremoved();
                    let (mut at, skipped) = (0, below(3) as usize);
                    for entry in waiting.iter().take(skipped) {
                        let (skips, count) = pairs.unremoved_at(at).expect("a waiting entry");
                        assert_eq!(skips, *entry, "seed {seed}");
                        at += count;
                    }
                    let next = pairs.unremoved_at(at);
                    let entry = waiting.get(skipped).copied();
                    assert_eq!(next.map(|(entry, _)| entry), entry, "seed {seed}");
                    let Some((entry, count)) = next else {
                        continue;
                    };
                    let removed = below(4) != 0;
                    pairs.end_unremoved((at, count), removed);
                    let (mut moved, left): (Vec<Held>, _) =
                        (model.on_pages.iter()).partition(|held| held.entry == entry);
                    assert_eq!(
                        moved.len(),
                        count,
                        "seed {seed}: the entry's repeats go with it"
                    );
                    model.on_pages = left;
                    if removed {
                        moved.iter_mut().for_each(|held| held.removed = true);
                        model.on_pages.extend(moved);
                    }
                }
                _ if below(40) == 0 => {
                    pairs.drop_waiting();
                    pairs.land_all();
                    model.on_pages.clear();
                    model.flights.clear();
                }
                _ => {
                    let peer = below(u64::from(PEERS)) as u16;
                    pairs.retire(PeerId(peer));
                    model.kept.retain(|held| held.asker.peer.0 != peer);
                }
            }
            assert_eq!(
                (
                    pairs.waiting(),
                    pairs.waiting() + pairs.unremoved(),
                    pairs.len()
                ),
                (model.removed().count(), model.on_pages.len(), model.len()),
                "seed {seed} at step {request}"
            );
            let mut kept: Vec<u64> = (0..PEERS).flat_map(|peer| model.kept_of(peer)).collect();
            assert_eq!(
                (pairs.kept().iter())
                    .map(|(asker, _)| asker.request)
                    .collect::<Vec<_>>(),
                std::mem::take(&mut kept),
                "seed {seed} at step {request}"
            );
        }
    }
}
