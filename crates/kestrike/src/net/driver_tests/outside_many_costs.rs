use std::collections::HashSet;

use super::walks::spread;
use super::{Answer, OperationId, Outcome, ROUND_US, Request, SMALL, Size, Zone, zone_of};
use crate::net::driver::Refusal;
use crate::storage::owner_fixture::{Shape, residents};
use crate::storage::page_coverage::{Cover, ENTRY_LEN};
use crate::storage::seeded::SplitMix64;

impl Zone<'_, '_> {
    fn coverage_entries(&mut self) -> usize {
        let fencing = self.owner.coverage_mut().expect("a fenced coverage");
        let census = fencing.census().expect("every page is fenced");
        (0..census.pages as u16)
            .filter_map(|page| fencing.known(page))
            .map(|read| read.value().entries.len() / ENTRY_LEN)
            .sum()
    }

    fn page_job(&mut self) -> usize {
        let now = self.now();
        let (mut after, mut writes) = (None, 0);
        let fenced = "the owner keeps its fencing";
        while let Some(mut request) = self.owner.cover_begin(after, now).expect(fenced) {
            after = Some(request.page());
            loop {
                writes += 1;
                let reply = request.run(&mut self.coverage);
                match (self.owner.cover_end(reply, &mut Vec::new(), now)).expect(fenced) {
                    Cover::Next(next) => request = next,
                    _ => break,
                }
            }
        }
        writes
    }

    fn purges_of(&mut self, lists: u32, high: u64) -> (Vec<OperationId>, u32) {
        let (mut out, mut busy) = (Vec::new(), 0);
        for list in 1..=lists {
            let asked = Request::Invalidate { low: 1, high };
            match self.offer(0, list, asked, &[]) {
                Ok(id) => out.push(id),
                Err(refused) => {
                    assert_eq!(refused.cause, Refusal::Busy);
                    busy += 1;
                }
            }
        }
        (out, busy)
    }
}

const JOB_ROUNDS: u64 = 100;

#[derive(Debug, Default, Clone, Copy)]
struct Saved {
    busy: u32,
    acknowledged: u32,
    expired: u32,
    writes: usize,
    first_ms: f64,
    last_ms: f64,
    entries: usize,
    stale: usize,
    neighbour: Option<Outcome>,
}

fn saved(zone: &mut Zone<'_, '_>, lists: u32, high: u64) -> Saved {
    let mut saved = Saved::default();
    let held: Vec<u32> = (0..200.min(lists))
        .map(|at| 1 + at * lists / 200.min(lists))
        .collect();
    for list in &held {
        assert_eq!(zone.fill(1, *list, high, high), Answer::Done);
    }
    zone.pages_held = true;
    let entries = zone.coverage_entries();
    let start = zone.now();
    let (mut out, busy) = zone.purges_of(lists, high);
    saved.busy = busy;
    let mut neighbour = None;
    while !out.is_empty() {
        zone.round();
        if neighbour.is_none() && zone.owner.held_invalidations() >= out.len().min(4_096) {
            let asked = Request::Invalidate { low: 1, high: 1 };
            neighbour = Some(zone.submit(1, 1_000_000, asked, &[]));
            zone.rounds(5);
        }
        if ((zone.now() - start) / ROUND_US).is_multiple_of(JOB_ROUNDS) && neighbour.is_some() {
            saved.writes += zone.page_job();
        }
        let now = (zone.now() - start) as f64 / 1_000.0;
        out.retain(|id| match zone.take(0, *id) {
            None => true,
            Some(Answer::Done) => {
                saved.acknowledged += 1;
                if saved.acknowledged == 1 {
                    saved.first_ms = now;
                }
                saved.last_ms = now;
                false
            }
            Some(Answer::Ended(Outcome::Expired, None)) => {
                saved.expired += 1;
                false
            }
            other => panic!("{other:?}"),
        });
    }
    zone.pages_held = false;
    saved.neighbour = neighbour.map(|id| match zone.end(1, id) {
        Answer::Done => Outcome::Acknowledged,
        Answer::Ended(outcome, _) => outcome,
        other => panic!("{other:?}"),
    });
    saved.entries = zone.coverage_entries() - entries;
    saved.stale = (held.iter())
        .filter(|list| zone.get(1, **list) == Answer::Value(high))
        .count();
    saved
}

#[test]
fn outside_rows_of_a_row_in_many_lists() {
    let mut jobs = Vec::new();
    for (pages, page_cap) in [(430, 409_554), (2_400, 73_411)] {
        for lists in [1, 4, 16, 64, 256, 1_024, 4_096, 4_608, 8_192] {
            jobs.push((pages, page_cap, lists, lists.max(16)));
        }
    }
    jobs.push((430, 409_554, 64, 16));
    let rows = spread(jobs.len() as u64, |at| {
        let (pages, page_cap, lists, entries) = jobs[at as usize];
        let size = Size {
            shape: Shape {
                units: 960,
                slots: 256,
            },
            pages,
            page_cap,
            entries,
        };
        let mut row = String::new();
        zone_of(size, 0x0E01, |zone| {
            zone.purge_us = 1_000_000;
            let first = saved(zone, lists, 1);
            let second = saved(zone, lists, 2);
            row = format!(
                "LISTS {lists} entries={entries} pages={pages}: first {first:?}; second {second:?}"
            );
        });
        row
    });
    for row in rows {
        println!("{row}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    PurgeEach,
    NumberInTheName,
}

#[derive(Debug, Clone, Copy)]
struct Flow {
    form: Form,
    lists: u32,
    touched: u32,
    reads: u32,
}

#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    reads: u64,
    gets: u64,
    built: u64,
    numbers: u64,
    puts: u64,
    purges: u64,
    residents: usize,
    entries: usize,
}

const PARTS: u32 = 4;

fn flowed(flow: Flow, reads: u64, seed: u64) -> Counts {
    let mut counts = Counts::default();
    let mut draws = SplitMix64::new(0x0E03 ^ seed << 32);
    let mut draw = |below: u32| (draws.next_u64() % u64::from(below)) as u32;
    let size = Size {
        shape: Shape {
            units: 960,
            slots: 256,
        },
        ..SMALL
    };
    let mut lists = vec![1_u64; (PARTS * flow.lists) as usize];
    let mut parts = vec![1_u64; PARTS as usize];
    zone_of(size, 0x0E02 + seed, |zone| {
        for at in 0..2 * reads {
            let counted = u64::from(at >= reads);
            if draw(flow.reads) == 0 {
                let part = draw(PARTS);
                let mut touched = HashSet::new();
                while touched.len() < flow.touched as usize {
                    touched.insert(part * flow.lists + draw(flow.lists));
                }
                for list in &touched {
                    lists[*list as usize] += 1;
                    if flow.form == Form::PurgeEach {
                        zone.purge(1, 1 + *list, lists[*list as usize] - 1);
                        counts.purges += counted;
                    }
                }
                if flow.form == Form::NumberInTheName {
                    parts[part as usize] += 1;
                    zone.purge(1, 1_000_000 + part, parts[part as usize] - 1);
                    counts.purges += counted;
                }
            }
            let list = draw(PARTS * flow.lists);
            let part = list / flow.lists;
            let content = 1_000 * u64::from(list) + lists[list as usize];
            let mut name = 1 + list;
            let mut version = lists[list as usize];
            counts.reads += counted;
            if flow.form == Form::NumberInTheName {
                let number = parts[part as usize];
                counts.gets += counted;
                match zone.get(0, 1_000_000 + part) {
                    Answer::Miss => {
                        let put = zone.fill(0, 1_000_000 + part, number, number);
                        assert_eq!(put, Answer::Done);
                        counts.numbers += counted;
                        counts.puts += counted;
                    }
                    held => assert_eq!(held, Answer::Value(number)),
                }
                name = 2_000_000 + list * 100_000 + number as u32;
                version = 1;
            }
            counts.gets += counted;
            match zone.get(0, name) {
                Answer::Miss => {
                    assert_eq!(zone.fill(0, name, version, content), Answer::Done);
                    counts.built += counted;
                    counts.puts += counted;
                }
                held => assert_eq!(held, Answer::Value(content)),
            }
        }
        counts.residents = residents(zone.storage);
        counts.entries = zone.coverage_entries();
    });
    counts
}

#[test]
fn outside_rows_of_a_purge_for_each_list_against_one_number_in_their_names() {
    let reads = std::env::var("MANY_READS").map_or(500, |reads| reads.parse().unwrap());
    let mut flows = Vec::new();
    for reads in [4, 16, 64, 256] {
        for touched in [1, 4, 8, 16, 24, 48] {
            for form in [Form::PurgeEach, Form::NumberInTheName] {
                flows.push(Flow {
                    form,
                    lists: 48,
                    touched,
                    reads,
                });
            }
        }
    }
    let seeds = std::env::var("MANY_SEEDS").map_or(1, |seeds| seeds.parse().unwrap());
    let rows = spread(flows.len() as u64 * seeds, |at| {
        flowed(flows[(at / seeds) as usize], reads, at % seeds)
    });
    for (flow, rows) in flows.iter().zip(rows.chunks(seeds as usize)) {
        let of = |count: fn(&Counts) -> u64| {
            let share = |row: &Counts| 1_000.0 * count(row) as f64 / row.reads as f64;
            let mut every: Vec<_> = rows.iter().map(share).collect();
            every.sort_by(f64::total_cmp);
            let (least, most) = (every[0], every[every.len() - 1]);
            format!("{:.0} ({least:.0}..{most:.0})", every[every.len() / 2])
        };
        println!(
            "FORM {:?} lists={} touched={} reads_between_saves={}: of 1000 list reads built={} numbers={} purges={} requests={} | residents={} entries={}",
            flow.form,
            flow.lists,
            flow.touched,
            flow.reads,
            of(|row| row.built),
            of(|row| row.numbers),
            of(|row| row.purges),
            of(|row| row.gets + row.puts + row.purges),
            rows[0].residents,
            rows[0].entries,
        );
    }
}
