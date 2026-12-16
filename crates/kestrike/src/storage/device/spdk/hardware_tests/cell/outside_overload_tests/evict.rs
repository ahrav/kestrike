//! Each scene loads residents, gets each resident selected by `Hit` once, then fills fresh keys until storage evicts a key or reports `placeable_units < low_units`. The scene reports eviction counts after the get round, the rest, and each churn phase of fresh fills and gets.

use super::*;

const GETS_A_FILL: u64 = 19;

const DIP_LIMIT: u64 = 4096;

const QUIET_POLLS: u64 = 4096;

const SCATTER: u64 = 48_271;

#[derive(Debug, Clone, Copy)]
enum Hit {
    PerThousand(u64),
    EveryKey(u64),
    AnyKey,
    Skewed(u64),
}

impl Hit {
    fn takes(self, key: u64) -> bool {
        match self {
            Self::PerThousand(share) => SplitMix64::new(SEED ^ key).next_u64() % 1000 < share,
            Self::EveryKey(step) => key.is_multiple_of(step),
            Self::AnyKey | Self::Skewed(_) => false,
        }
    }

    fn fresh_fills(self) -> bool {
        !matches!(self, Self::Skewed(_))
    }
}

#[derive(Debug, Clone, Copy)]
struct Scene {
    name: &'static str,
    residents: u64,
    resident_classes: &'static [usize],
    churn_classes: &'static [usize],
    low_units: u64,
    hit: Hit,
    churn: u64,
    parts: u64,
    admitted: Admitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Admitted {
    EbsClasses,
    SmallClass,
    EbsAndTwoExtents,
}

impl Scene {
    fn class_of(&self, key: u64) -> usize {
        match key < self.residents {
            true => self.resident_classes[key as usize % self.resident_classes.len()],
            false => self.churn_classes[key as usize % self.churn_classes.len()],
        }
    }

    fn shape(&self) -> Shape {
        let classes = match self.admitted {
            Admitted::EbsClasses => ebs_classes(),
            Admitted::SmallClass => vec![ebs_classes()[0]],
            Admitted::EbsAndTwoExtents => {
                let mut classes = ebs_classes();
                classes.push(Class {
                    metadata: 48,
                    body: 300_000,
                });
                classes
            }
        };
        let held: u64 = (0..self.residents)
            .map(|key| charged(&classes[self.class_of(key)]))
            .sum();
        let largest = classes.iter().map(charged).max().unwrap_or(0);
        let mut shape = Shape {
            bytes: 1 << 30,
            keys: self.residents + self.churn + DIP_LIMIT + 64,
            classes,
            concurrency: SEALED_CONCURRENCY,
            record: None,
            cpus: None,
        };
        let prefix = shape.layout().expect("a layout").units * IO_UNIT as u64;
        let free = self.low_units * IO_UNIT as u64 + largest;
        shape.bytes = (prefix + held + free).next_multiple_of(1 << 20);
        shape
    }

    fn get(&self, key: u64, offset_us: Option<u64>) -> Row {
        row(Op::Get, (key, 1), self.class_of(key), offset_us)
    }

    fn fill(&self, key: u64, offset_us: Option<u64>) -> Row {
        row(Op::Fill, (key, 1), self.class_of(key), offset_us)
    }
}

struct Picker {
    hot: Vec<u64>,
    turn: usize,
    draws: SplitMix64,
}

impl Picker {
    fn new(scene: &Scene) -> Self {
        Self {
            hot: (0..scene.residents)
                .filter(|key| scene.hit.takes(*key))
                .collect(),
            turn: 0,
            draws: SplitMix64::new(SEED),
        }
    }

    fn pick(&mut self, scene: &Scene, filled: u64) -> Option<u64> {
        if matches!(scene.hit, Hit::AnyKey) {
            return Some(self.draws.below(filled));
        }
        if let Hit::Skewed(population) = scene.hit {
            let unit = (self.draws.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
            let rank = ((population as f64).powf(unit) as u64).clamp(1, population) - 1;
            return Some(rank * SCATTER % population);
        }
        let key = self.hot.get(self.turn % self.hot.len().max(1)).copied();
        self.turn += 1;
        key
    }
}

#[derive(Clone, Copy)]
struct Seen {
    victims: u64,
    units: u64,
}

fn seen(watched: &Watched<'_, '_, '_>) -> Seen {
    let totals = watched.storage.maintain_totals();
    Seen {
        victims: totals.evicted,
        units: totals.evicted_units,
    }
}

#[derive(Default)]
struct Churned {
    fills: u64,
    refused: u64,
    hits: u64,
    misses: u64,
    victims: u64,
    members_read: (u64, u64),
    least: usize,
    most: usize,
}

fn told(
    scene: &Scene,
    phase: &str,
    watched: &Watched<'_, '_, '_>,
    (load, before): (Option<&Load>, &Seen),
) -> Churned {
    let now = seen(watched);
    let domain = watched.domain().expect("watermarks");
    let count = |op, outcome| load.map_or(0, |load| load.tally.count(op, outcome));
    let part = Churned {
        fills: count(Op::Fill, Outcome::Acked),
        refused: count(Op::Fill, Outcome::Refused),
        hits: count(Op::Get, Outcome::Hit),
        misses: count(Op::Get, Outcome::Miss),
        victims: now.victims - before.victims,
        members_read: watched.members_read,
        least: watched.least_members,
        most: watched.most_members,
    };
    println!(
        "EVICT case={} phase={phase} fills_acked={} fills_refused={} gets_hit={} gets_miss={} polls={} victims={} victim_units={} victims_total={} members={} least_members={} most_members={} free_units={} placeable_units={} longest_run={} low_units={} causes={}",
        scene.name,
        part.fills,
        part.refused,
        part.hits,
        part.misses,
        watched.polls,
        part.victims,
        now.units - before.units,
        now.victims,
        domain.members,
        part.least,
        part.most,
        domain.free_units,
        domain.placeable_units,
        domain.longest_run,
        domain.low_units,
        watched.causes(),
    );
    part
}

fn rested(watched: &mut Watched<'_, '_, '_>) {
    let mut ended = Vec::new();
    let (mut still, mut last) = (0, seen(watched).victims);
    while still < QUIET_POLLS {
        watched.poll();
        watched.settle(&mut ended);
        let now = seen(watched).victims;
        still = if now == last { still + 1 } else { 0 };
        last = now;
        assert!(watched.polls < 4_000_000, "eviction went on");
    }
}

fn dipped(scene: &Scene, watched: &mut Watched<'_, '_, '_>, next: &mut u64) -> u64 {
    let start = seen(watched).victims;
    let mut fills = 0;
    let above = |watched: &Watched<'_, '_, '_>| {
        let domain = watched.domain().expect("watermarks");
        domain.placeable_units >= domain.low_units && seen(watched).victims == start
    };
    while fills < DIP_LIMIT && above(watched) {
        let request = scene.fill(*next, None).request;
        let outcome = one(watched, *next, request);
        assert_eq!(outcome, Outcome::Acked, "key {next}");
        (*next, fills) = (*next + 1, fills + 1);
    }
    fills
}

fn churn_rows(scene: &Scene, picker: &mut Picker, (first, count): (u64, u64)) -> Vec<Row> {
    let mut rows = Vec::new();
    let fill_us = 1_000_000 / SEALED_FILLS_PER_S;
    for at in 0..count {
        let begin = at * fill_us;
        let fresh = scene.hit.fresh_fills();
        if fresh {
            rows.push(scene.fill(first + at, Some(begin)));
        }
        for get in 0..GETS_A_FILL + u64::from(!fresh) {
            let offset = begin + (get + 1) * fill_us / (GETS_A_FILL + 1);
            let key = picker.pick(scene, first + at);
            rows.extend(key.map(|key| scene.get(key, Some(offset))));
        }
    }
    rows
}

fn played(scene: Scene) {
    let shape = scene.shape();
    with_owner(&shape, marks(scene.low_units, 256), |watched| {
        watched.ops.maintain_work = GENEROUS;
        let named = |phase: &str| format!("{}-{phase}", scene.name);
        let before = seen(watched);
        let load: Vec<Row> = (0..scene.residents)
            .map(|key| scene.fill(key, None))
            .collect();
        let ended = loaded(watched, &named("load"), &load, false, 8);
        told(&scene, "load", watched, (Some(&ended), &before));

        let mut picker = Picker::new(&scene);
        let marking: Vec<Row> = (picker.hot.iter())
            .map(|key| scene.get(*key, None))
            .collect();
        let before = seen(watched);
        let ended = loaded(watched, &named("mark"), &marking, false, 8);
        told(&scene, "mark", watched, (Some(&ended), &before));

        let mut next = scene.residents;
        watched.rebased();
        let before = seen(watched);
        let fills = dipped(&scene, watched, &mut next);
        println!("EVICT case={} dip_fills={fills}", scene.name);
        told(&scene, "dip", watched, (None, &before));

        let gets_per_s = SEALED_FILLS_PER_S * GETS_A_FILL;
        let drain: Vec<Row> = (0..scene.residents as usize)
            .filter_map(|at| {
                let key = picker.pick(&scene, next)?;
                Some(scene.get(key, offset(at, Some(gets_per_s))))
            })
            .collect();
        let before = seen(watched);
        let ended = loaded(watched, &named("drain"), &drain, true, 64);
        told(&scene, "drain", watched, (Some(&ended), &before));
        watched.rebased();
        let before = seen(watched);
        rested(watched);
        told(&scene, "rest", watched, (None, &before));

        let mut all = Churned {
            least: usize::MAX,
            ..Churned::default()
        };
        let part = scene.churn / scene.parts;
        for at in 0..scene.parts {
            let rows = churn_rows(&scene, &mut picker, (next, part));
            next += part;
            let before = seen(watched);
            let ended = loaded(watched, &named("churn"), &rows, true, 64);
            let told = told(
                &scene,
                &format!("churn-{at}"),
                watched,
                (Some(&ended), &before),
            );
            all.fills += told.fills;
            all.refused += told.refused;
            all.hits += told.hits;
            all.misses += told.misses;
            all.victims += told.victims;
            all.members_read.0 += told.members_read.0;
            all.members_read.1 += told.members_read.1;
            all.least = all.least.min(told.least);
            all.most = all.most.max(told.most);
        }
        println!(
            "EVICT case={} phase=churn-all fills_acked={} fills_refused={} gets_hit={} gets_miss={} victims={} mean_members={} least_members={} most_members={}",
            scene.name,
            all.fills,
            all.refused,
            all.hits,
            all.misses,
            all.victims,
            all.members_read.0 / all.members_read.1.max(1),
            all.least,
            all.most,
        );
        watched.rebased();
        let before = seen(watched);
        rested(watched);
        told(&scene, "last-rest", watched, (None, &before));
    });
}

const MIX: &[usize] = &[0, 1, 2, 3];
const SMALL: &[usize] = &[0];
const LARGE: &[usize] = &[2];
const RARE: &[usize] = &{
    let mut classes = [0; 100];
    classes[0] = 2;
    classes
};

fn scenes() -> Vec<Scene> {
    let scene =
        |name, (residents, classes): (u64, &'static [usize]), low_units, hit, churn| Scene {
            name,
            residents,
            resident_classes: classes,
            churn_classes: classes,
            low_units,
            hit,
            churn,
            parts: churn / 200,
            admitted: Admitted::EbsClasses,
        };
    let (mix, small, rare) = ((4000, MIX), (20_000, SMALL), (20_000, RARE));
    let wide = (200_000, SMALL);
    let (none, third, half) = (
        Hit::PerThousand(0),
        Hit::PerThousand(300),
        Hit::PerThousand(500),
    );
    vec![
        scene("mix-h0", mix, 1024, none, 2000),
        scene("mix-h300", mix, 1024, third, 2000),
        scene("small-h0", small, 1024, none, 2000),
        scene("small-h100", small, 1024, Hit::PerThousand(100), 2000),
        scene("small-h200", small, 1024, Hit::PerThousand(200), 2000),
        scene("small-h300", small, 1024, third, 2000),
        scene("small-h500", small, 1024, half, 2000),
        scene("small-every19", small, 1024, Hit::EveryKey(19), 2000),
        scene("small-low3068-h300", small, 3068, third, 2000),
        scene("long-mix-h300", mix, 1024, third, 12_000),
        scene("long-small-h0", small, 1024, none, 60_000),
        scene("long-small-h300", small, 1024, third, 60_000),
        scene("long-small-h500", small, 1024, half, 60_000),
        scene("long-small-every19", small, 1024, Hit::EveryKey(19), 60_000),
        scene("long-small-any", small, 1024, Hit::AnyKey, 60_000),
        scene("long-rare-h300", rare, 1024, third, 60_000),
        Scene {
            admitted: Admitted::SmallClass,
            ..scene("long-small-h300-cap-small", small, 1024, third, 60_000)
        },
        Scene {
            admitted: Admitted::EbsAndTwoExtents,
            ..scene("two-extents-small-h0", small, 1024, none, 2000)
        },
        Scene {
            admitted: Admitted::EbsAndTwoExtents,
            ..scene("two-extents-small-h300", small, 1024, third, 2000)
        },
        scene("wide-small-h300", wide, 1024, third, 2000),
        scene("wide-small-h500", wide, 1024, half, 2000),
        scene("wide-skew-small", wide, 1024, Hit::Skewed(800_000), 300_000),
        Scene {
            admitted: Admitted::SmallClass,
            ..scene(
                "wide-skew-small-cap-small",
                wide,
                1024,
                Hit::Skewed(800_000),
                300_000,
            )
        },
        scene("skew-small", small, 1024, Hit::Skewed(80_000), 60_000),
        Scene {
            admitted: Admitted::SmallClass,
            ..scene(
                "skew-small-cap-small",
                small,
                1024,
                Hit::Skewed(80_000),
                60_000,
            )
        },
        scene("skew-mix", mix, 1024, Hit::Skewed(16_000), 60_000),
        Scene {
            churn_classes: LARGE,
            ..scene("large-on-small-h0", small, 1024, none, 600)
        },
        Scene {
            churn_classes: LARGE,
            ..scene("large-on-small-h300", small, 1024, third, 600)
        },
        Scene {
            churn_classes: LARGE,
            ..scene(
                "large-on-small-every19",
                small,
                1024,
                Hit::EveryKey(19),
                600,
            )
        },
    ]
}

#[test]
fn outside_flood_counts_the_victims_of_a_dip_under_the_watermark() {
    if !asked() {
        return;
    }
    let wanted = std::env::var("OUTSIDE_FLOOD_SCENE").ok();
    for scene in scenes() {
        if (wanted.as_ref()).is_none_or(|wanted| scene.name == wanted.as_str()) {
            played(scene);
        }
    }
}

struct Dip {
    fills: u64,
    victims: u64,
    marked: u64,
    unmarked: u64,
    hits_behind: u64,
}

fn dip(hit: Hit) -> Dip {
    let scene = Scene {
        name: "assert-dip",
        residents: 2000,
        resident_classes: SMALL,
        churn_classes: SMALL,
        low_units: 1024,
        hit,
        churn: 0,
        parts: 1,
        admitted: Admitted::EbsClasses,
    };
    with_owner(&scene.shape(), marks(scene.low_units, 256), |watched| {
        watched.ops.maintain_work = GENEROUS;
        let load: Vec<Row> = (0..scene.residents)
            .map(|key| scene.fill(key, None))
            .collect();
        let ended = loaded(watched, "assert-dip-load", &load, false, 8);
        assert_eq!(ended.tally.count(Op::Fill, Outcome::Acked), scene.residents);
        assert_eq!(seen(watched).victims, 0, "the load stays above the mark");
        let picker = Picker::new(&scene);
        let marking: Vec<Row> = (picker.hot.iter())
            .map(|key| scene.get(*key, None))
            .collect();
        let marked = loaded(watched, "assert-dip-mark", &marking, false, 8);
        assert_eq!(
            marked.tally.count(Op::Get, Outcome::Hit),
            marking.len() as u64
        );
        let mut next = scene.residents;
        let fills = dipped(&scene, watched, &mut next);
        rested(watched);
        let behind = loaded(watched, "assert-dip-gets", &marking, false, 8);
        Dip {
            fills,
            victims: seen(watched).victims,
            marked: marking.len() as u64,
            unmarked: scene.residents - marking.len() as u64,
            hits_behind: behind.tally.count(Op::Get, Outcome::Hit),
        }
    })
}

#[test]
fn a_dip_of_one_charge_under_the_mark_evicts_twenty_small_residents_where_none_was_hit() {
    let dip = dip(Hit::PerThousand(0));
    assert!(dip.fills > 0);
    assert_eq!(dip.victims, 20);
}

#[test]
fn a_dip_of_one_charge_under_the_mark_evicts_every_unhit_small_resident_where_one_in_19_was_hit() {
    let dip = dip(Hit::EveryKey(19));
    assert_eq!(dip.marked, 106);
    assert!(dip.victims >= dip.unmarked, "{} victims", dip.victims);
    assert!(
        dip.victims <= dip.unmarked + dip.fills,
        "{} victims",
        dip.victims
    );
    assert_eq!(dip.hits_behind, dip.marked);
}
