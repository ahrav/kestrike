//! What markers cost: the entries of the coverage's pages for the rows that a service makes, and the hits and reads of
//! the store under a flood of names that never exist.

use super::walks::spread;
use super::{Answer, KEY, NONE, Outcome, SMALL, Shape, Size, Status, Zone, zone, zone_of};
use crate::storage::owner_fixture::residents;
use crate::storage::page_coverage::ENTRY_LEN;
use crate::storage::seeded::SplitMix64;

impl Zone<'_, '_> {
    /// The entries of the coverage's pages, and its saturated pages.
    fn coverage_held(&mut self) -> (usize, usize) {
        let fencing = self.owner.coverage_mut().expect("a fenced coverage");
        let census = fencing.census().expect("every page is fenced");
        let entries = (0..census.pages as u16)
            .filter_map(|page| fencing.known(page))
            .map(|read| read.value().entries.len() / ENTRY_LEN)
            .sum();
        (entries, census.saturated)
    }
}

/// The entries that one row takes over its life, by the way in which a service purges it.
#[test]
fn outside_rows_of_the_entries_of_one_row() {
    for (what, purges) in [
        ("made, by the guide", &[][..]),
        ("made, version 0 purged", &[(0, 0)]),
        (
            "made and changed 3 times, by the guide",
            &[(1, 1), (1, 2), (1, 3)],
        ),
        ("the same from version 0", &[(0, 0), (0, 1), (0, 2), (0, 3)]),
        (
            "version 0 purged once, then by the guide",
            &[(0, 0), (1, 1), (1, 2), (1, 3)],
        ),
        (
            "rows from 2, made and changed 3 times",
            &[(1, 1), (1, 2), (1, 3), (1, 4)],
        ),
    ] {
        zone(0x0D07, |zone| {
            for (low, high) in purges {
                zone.purge_from(0, KEY, *low, *high);
            }
            println!("ENTRIES {what}: {}", zone.coverage_held().0);
        });
    }
}

/// A service that purges version 0 of each row that it makes, and changes none, on 64 pages of 84 entries: how many of
/// its next 1,000 new rows take a put.
#[test]
fn outside_rows_of_a_purge_for_each_row_made() {
    let room = 64 * ((4_096 - 19) / 48);
    let percents = [0_u32, 50, 75, 90, 100, 110];
    let rows = spread(percents.len() as u64, |at| {
        let percent = percents[at as usize];
        let mut row = String::new();
        zone_of(SMALL, 0x0D08, |zone| {
            let made = room * percent / 100;
            for name in 1..=made {
                zone.purge_from(0, name, 0, 0);
            }
            let (entries, saturated) = zone.coverage_held();
            let (mut taken, mut refused) = (0, 0);
            for name in 1_000_001..=1_001_000 {
                zone.purge_from(0, name, 0, 0);
                match zone.fill(1, name, 1, 1) {
                    Answer::Done => taken += 1,
                    Answer::Ended(
                        Outcome::Failed,
                        Some(Status::AttemptExhausted | Status::Contended),
                    ) => refused += 1,
                    other => panic!("{other:?}"),
                }
            }
            row = format!(
                "MADE room={room} rows_made={made} ({percent} %) entries={entries} saturated={saturated} of 64; the next 1000 rows made: taken={taken} refused={refused}"
            );
        });
        row
    });
    for row in rows {
        println!("{row}");
    }
}

/// What a service keeps for a name that its store does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keeps {
    Nothing,
    /// A marker that lives this many gets of the service.
    Marker(u64),
}

/// The names that a service asks for: `real` rows under a popularity of 1 over the rank, and `absent` names, each as
/// likely as the next, for `share` of 1,000 gets. No `absent` names stands for names that are asked for once.
#[derive(Debug, Clone, Copy)]
struct Flood {
    real: u32,
    absent: u32,
    share: u64,
    keeps: Keeps,
    size: Size,
    len: usize,
}

/// The gets, the reads of the store and what stood at the end, behind a warm-up of as many gets.
#[derive(Debug, Clone, Copy, Default)]
struct Read {
    real: u32,
    real_missed: u32,
    absent: u32,
    absent_missed: u32,
    residents: usize,
}

/// One get's time on the storage's clock.
const STEP_NS: u64 = 10_000_000;

fn flooded(flood: Flood, gets: u32, seed: u64) -> Read {
    let mut read = Read::default();
    let weights: Vec<f64> = (1..=flood.real)
        .scan(0.0, |sum, rank| {
            *sum += 1.0 / f64::from(rank);
            Some(*sum)
        })
        .collect();
    let total = weights[weights.len() - 1];
    let mut draws = SplitMix64::new(0x0D0A ^ seed << 32);
    let mut once = 0;
    zone_of(flood.size, 0x0D0B + seed, |zone| {
        zone.len = flood.len;
        for at in 0..2 * gets {
            zone.ahead_ns += STEP_NS;
            let counts = u32::from(at >= gets);
            if draws.next_u64() % 1_000 < flood.share {
                let name = match flood.absent {
                    0 => {
                        once += 1;
                        once
                    }
                    absent => (draws.next_u64() % u64::from(absent)) as u32,
                };
                read.absent += counts;
                let missed = match flood.keeps {
                    Keeps::Nothing => true,
                    Keeps::Marker(gets) => {
                        zone.life_ms = u32::try_from(gets * STEP_NS / 1_000_000).expect("a life");
                        zone.asked(10_000_000 + name, NONE) == Answer::Miss
                    }
                };
                read.absent_missed += counts * u32::from(missed);
            } else {
                let point = (draws.next_u64() >> 11) as f64 / (1_u64 << 53) as f64 * total;
                let name = weights.partition_point(|sum| *sum < point) as u32 + 1;
                zone.life_ms = 500_000_000;
                let missed = zone.asked(name, 1) == Answer::Miss;
                read.real += counts;
                read.real_missed += counts * u32::from(missed);
            }
        }
        read.residents = residents(zone.storage);
    });
    read
}

const LONG: u64 = 40_000_000;

/// The volume of the flood: 256 objects by its slots.
const FULL: Size = Size {
    shape: Shape {
        units: 960,
        slots: 256,
    },
    ..SMALL
};

/// The hits of the real rows and the reads of the store, with a marker for each absent name, with one that lives some
/// gets, and with none.
#[test]
fn outside_rows_of_a_flood_of_absent_names() {
    let seeds: u64 = std::env::var("ABSENT_SEEDS").map_or(1, |seeds| seeds.parse().unwrap());
    let gets: u32 = std::env::var("ABSENT_GETS").map_or(1_000, |gets| gets.parse().unwrap());
    let mut jobs = Vec::new();
    for share in [10, 100, 300, 500, 900] {
        for absent in [0, 16_384, 4_096, 2_048, 1_024, 512, 256, 64] {
            for keeps in [
                Keeps::Nothing,
                Keeps::Marker(LONG),
                Keeps::Marker(1_024),
                Keeps::Marker(128),
            ] {
                if keeps == Keeps::Nothing && absent != 0 {
                    continue;
                }
                let flood = Flood {
                    real: 1_024,
                    absent,
                    share,
                    keeps,
                    size: FULL,
                    len: 4_000,
                };
                jobs.extend((0..seeds).map(|seed| (flood, seed)));
            }
        }
    }
    let rows = spread(jobs.len() as u64, |at| {
        let (flood, seed) = jobs[at as usize];
        flooded(flood, gets, seed)
    });
    for (jobs, rows) in jobs.chunks(seeds as usize).zip(rows.chunks(seeds as usize)) {
        let (flood, _) = jobs[0];
        let per_mille = |part: fn(&Read) -> u32, whole: fn(&Read) -> u32| {
            let mut every: Vec<_> = (rows.iter())
                .map(|row| 1_000.0 * f64::from(part(row)) / f64::from(whole(row).max(1)))
                .collect();
            every.sort_by(f64::total_cmp);
            let middle = every[every.len() / 2];
            format!(
                "{middle:.0} ({:.0}..{:.0})",
                every[0],
                every[every.len() - 1]
            )
        };
        println!(
            "FLOOD share={} absent={} {:?}: missed of 1000 real gets {}; missed of 1000 absent gets {}; store reads of 1000 gets {}; residents={}",
            flood.share,
            flood.absent,
            flood.keeps,
            per_mille(|row| row.real_missed, |row| row.real),
            per_mille(|row| row.absent_missed, |row| row.absent),
            per_mille(
                |row| row.real_missed + row.absent_missed,
                |row| row.real + row.absent
            ),
            rows[0].residents,
        );
    }
}
