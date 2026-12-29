//! What each way back costs the service: page writes and entries of its purges, a page that fills, and the objects
//! that nobody asks for again.

use std::collections::VecDeque;

use super::{
    Answer, KEY, OperationId, Outcome, Request, SMALL, Size, Status, Zone, name_key, value, zone,
    zone_of,
};
use crate::storage::owner_fixture::Shape;
use crate::storage::page_coverage::{Cover, ENTRY_LEN, page_of};
use crate::storage::seeded::SplitMix64;

impl Zone<'_, '_> {
    /// The entries of the coverage's pages, its saturated pages and the bytes of its largest one.
    fn coverage_held(&mut self) -> (usize, usize, usize) {
        let fencing = self.owner.coverage_mut().expect("a fenced coverage");
        let census = fencing.census().expect("every page is fenced");
        let entries = (0..census.pages as u16)
            .filter_map(|page| fencing.known(page))
            .map(|read| read.value().entries.len() / ENTRY_LEN)
            .sum();
        (entries, census.saturated, census.largest)
    }

    /// One page job of the owner, one write for each page and its next write where more than one write's entries are
    /// held: the page writes, and the entries of the pages they wrote.
    fn page_job(&mut self) -> (u64, u64) {
        let now = self.now();
        let (mut after, mut writes, mut entries) = (None, 0, 0);
        let fenced = "the owner keeps its fencing";
        while let Some(mut request) = self.owner.cover_begin(after, now).expect(fenced) {
            let page = request.page();
            after = Some(page);
            loop {
                writes += 1;
                let reply = request.run(&mut self.coverage);
                let ended = self.owner.cover_end(reply, &mut Vec::new(), now);
                let fencing = self.owner.coverage_mut().expect("a fenced coverage");
                let known = fencing.known(page).expect("a fenced page");
                entries += (known.value().entries.len() / ENTRY_LEN) as u64;
                match ended.expect(fenced) {
                    Cover::Next(next) => request = next,
                    _ => break,
                }
            }
        }
        (writes, entries)
    }

    /// Whether the purge ended, which only its receipt does here.
    fn taken(&mut self, host: usize, id: OperationId) -> bool {
        match self.take(host, id) {
            Some(answer) => {
                assert_eq!(answer, Answer::Done);
                true
            }
            None => false,
        }
    }

    fn purge_of(&mut self, host: usize, name: u32, high: u64) -> OperationId {
        self.submit(host, name, Request::Invalidate { low: 1, high }, &[])
    }

    fn page_of_name(name: u32, pages: u16) -> u16 {
        let pages = std::num::NonZeroU16::new(pages).expect("a page");
        page_of(&name_key(name), pages)
    }
}

/// What a sweep of `names` through `high` took: its page jobs, its page writes, and the entries of the pages written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Swept {
    jobs: u64,
    writes: u64,
    entries: u64,
}

/// Purges each of `names` 1 through `high`, with at most `most` under way. The owner's page job comes once every
/// purge under way stands at the owner, so a page's write carries all that it can.
fn sweep(zone: &mut Zone<'_, '_>, names: &[u32], high: u64, most: usize) -> Swept {
    zone.pages_held = true;
    let mut swept = Swept::default();
    let mut names = names.iter().copied();
    let mut out: VecDeque<OperationId> = VecDeque::new();
    loop {
        while out.len() < most
            && let Some(name) = names.next()
        {
            out.push_back(zone.purge_of(0, name, high));
        }
        if out.is_empty() {
            break;
        }
        // The owner holds a purge until its page is written, and answers one of a full page at once.
        for _ in 0..10_000 {
            let ended: Vec<_> = (out.iter().copied())
                .filter(|id| zone.taken(0, *id))
                .collect();
            out.retain(|id| !ended.contains(id));
            if zone.owner.held_invalidations() == out.len() {
                break;
            }
            zone.round();
        }
        assert_eq!(
            zone.owner.held_invalidations(),
            out.len(),
            "the owner holds each purge"
        );
        // A write carries 64 entries of its page, and the rest of them wait for the next job.
        while zone.owner.held_invalidations() > 0 {
            let (writes, entries) = zone.page_job();
            swept.jobs += 1;
            swept.writes += writes;
            swept.entries += entries;
        }
        while let Some(id) = out.pop_front() {
            assert_eq!(zone.end(0, id), Answer::Done);
        }
    }
    zone.pages_held = false;
    swept
}

/// The page writes of a purge of every key, drawn by lot and one page behind the other, and of a second sweep.
#[test]
fn outside_rows_of_a_purge_of_every_key() {
    let keys: u32 = std::env::var("STORE_KEYS").map_or(2_048, |keys| keys.parse().unwrap());
    for (pages, page_cap) in [(430, 409_554), (2_400, 73_411)] {
        for by_page in [false, true] {
            let size = Size {
                pages,
                page_cap,
                entries: 4_096,
                ..SMALL
            };
            zone_of(size, 0x0C06, |zone| {
                let mut names: Vec<u32> = (1..=keys).collect();
                if by_page {
                    names.sort_by_key(|name| Zone::page_of_name(*name, pages));
                }
                let first = sweep(zone, &names, 1 << 40, 4_096);
                let held = zone.coverage_held();
                let second = sweep(zone, &names, 1 << 41, 4_096);
                println!(
                    "SWEEP keys={keys} pages={pages} by_page={by_page} first={first:?} held={held:?} second={second:?} held={:?}",
                    zone.coverage_held()
                );
                assert_eq!(
                    held.0,
                    zone.coverage_held().0,
                    "a second sweep takes no entry"
                );
            });
        }
    }
}

/// A service with more keys than the coverage has room for purges each of them once. Then puts of keys that no purge
/// ever named.
#[test]
fn outside_rows_of_a_purge_of_more_keys_than_the_pages_hold() {
    let size = Size {
        entries: 512,
        ..SMALL
    };
    let room = 64 * ((4_096 - 19) / 48);
    for percent in [50, 75, 90, 100, 110, 125] {
        zone_of(size, 0x0C07, |zone| {
            let keys = room * percent / 100;
            let names: Vec<u32> = (1..=keys).collect();
            sweep(zone, &names, 1 << 40, 512);
            let (entries, saturated, _) = zone.coverage_held();
            let mut ends = [0_u32; 3];
            for other in 1..=1_000 {
                let answer = zone.fill(1, 1_000_000 + other, 1, value(1, 1));
                let at = match answer {
                    Answer::Done => 0,
                    Answer::Ended(Outcome::Failed, Some(Status::AttemptExhausted)) => 1,
                    Answer::Ended(Outcome::Failed, Some(Status::Contended)) => 2,
                    other => panic!("{other:?}"),
                };
                ends[at] += 1;
            }
            println!(
                "ROOM room={room} purged={keys} ({percent} %) entries={entries} saturated={saturated} of 64; 1000 puts of other keys: published={} status27={} status3={}",
                ends[0], ends[1], ends[2]
            );
        });
    }
}

/// A start far above the highest version, and a second one: the entries it takes, and what each step answers.
#[test]
fn outside_a_start_far_above_takes_no_entry_and_no_put_below_it() {
    zone(0x0C08, |zone| {
        for version in 1..=5 {
            if version > 1 {
                zone.purge(0, KEY, version - 1);
            }
            assert_eq!(zone.fill(0, KEY, version, value(0, version)), Answer::Done);
        }
        assert_eq!(zone.coverage_held().0, 1);
        let refused = Answer::Ended(Outcome::Failed, Some(Status::Contended));
        // A start by the clock: the seconds since 1970, each with room for 2^20 saves of the key.
        for (day, start) in [(1, 1_800_000_000 << 20), (2, 1_800_003_600 << 20)] {
            zone.purge(1, KEY, start - 1);
            assert_eq!(
                zone.get(0, KEY),
                Answer::Miss,
                "nothing of the history before stands"
            );
            assert_eq!(zone.fill(0, KEY, start - 1, value(day - 1, 9)), refused);
            assert_eq!(zone.fill(0, KEY, start, value(0, 2)), Answer::Done);
            zone.purge(0, KEY, start);
            assert_eq!(zone.fill(1, KEY, start + 1, value(day, 3)), Answer::Done);
            assert_eq!(zone.get(0, KEY), Answer::Value(value(day, 3)));
            assert_eq!(zone.coverage_held().0, 1, "one entry, however wide");
        }
    });
}

/// How the service's names stand behind the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    /// The owner's volume was empty.
    Empty,
    /// New names, beside the old objects that nobody asks for again.
    Renamed,
    /// The old names, whose objects each reader refuses once and puts anew.
    Replaced,
    /// The old names and objects, one in twenty of which changed and was purged.
    Purged,
}

/// `most` gets of `names` names under a popularity that falls as 1 over the rank, each miss filled. The gets behind the
/// moment are the same for every way back, drawn from `seed`.
fn asked(zone: &mut Zone<'_, '_>, after: After, (names, most): (u32, u32), seed: u64) -> u32 {
    let new = |name: u32| {
        if after == After::Renamed {
            1_000_000 + name
        } else {
            name
        }
    };
    let weights: Vec<f64> = (1..=names)
        .scan(0.0, |sum, rank| {
            *sum += 1.0 / f64::from(rank);
            Some(*sum)
        })
        .collect();
    let total = weights[weights.len() - 1];
    let mut before = SplitMix64::new(0x0C0A);
    let mut behind = SplitMix64::new(0x0C0C ^ seed << 32);
    let draw = |draws: &mut SplitMix64| {
        let at = (draws.next_u64() >> 11) as f64 / (1_u64 << 53) as f64 * total;
        weights.partition_point(|sum| *sum < at) as u32 + 1
    };
    if after != After::Empty {
        for _ in 0..4 * names {
            let name = draw(&mut before);
            if zone.get(0, name) == Answer::Miss {
                assert_eq!(zone.fill(0, name, 1, value(0, 1)), Answer::Done);
            }
        }
    }
    let start = 1 << 40;
    if after == After::Purged {
        for name in (1..=names).filter(|name| name % 20 == 0) {
            zone.purge(1, name, start - 1);
        }
    }
    let mut hits = 0;
    for _ in 0..most {
        let name = new(draw(&mut behind));
        let taken = match zone.get(0, name) {
            Answer::Value(read) => after == After::Purged || read == value(1, 1),
            _ => false,
        };
        hits += u32::from(taken);
        if !taken {
            assert_eq!(zone.fill(0, name, start, value(1, 1)), Answer::Done);
        }
    }
    hits
}

/// The hits of a service behind each way back, on a volume that is full of what stood before, and how many of the old
/// objects still stand.
#[test]
fn outside_rows_of_the_hits_behind_each_way_back() {
    let size = Size {
        shape: Shape {
            units: 960,
            slots: 256,
        },
        ..SMALL
    };
    let seeds: u64 = std::env::var("STORE_SEEDS").map_or(1, |seeds| seeds.parse().unwrap());
    for names in [200, 1_000] {
        for after in [After::Empty, After::Renamed, After::Replaced, After::Purged] {
            for most in [names / 4, names / 2, names, 4 * names] {
                let (mut every, mut dead) = (Vec::new(), Vec::new());
                for seed in 0..seeds {
                    zone_of(size, 0x0C09 + seed, |zone| {
                        let hits = asked(zone, after, (names, most), seed);
                        every.push(hits);
                        if after == After::Renamed {
                            let old = (1..=names).filter(|name| zone.get(1, *name) != Answer::Miss);
                            dead.push(old.count());
                        }
                    });
                }
                println!("HITS names={names} {after:?} gets={most}: {every:?} dead={dead:?}");
            }
        }
    }
}
