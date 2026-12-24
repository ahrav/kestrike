use super::*;

const PAST: u64 = 5;

const SHARDS: u64 = 26;

const LIES: [Bad; 2] = [Bad::Lying, Bad::Other(0)];

fn small(numbers: u64, most: u32) -> Vec<u64> {
    let mut all = Vec::new();
    for a in 0..numbers {
        all.push(1 << a);
        for b in a + 1..numbers {
            all.push(1 << a | 1 << b);
            for c in b + 1..numbers {
                all.push(1 << a | 1 << b | 1 << c);
            }
        }
    }
    all.retain(|mask: &u64| mask.count_ones() <= most);
    all
}

#[derive(Debug, Default, Clone, Copy)]
struct Ends {
    served: u64,
    held: u64,
    dropped: u64,
    kept: u64,
    other: u64,
    alike: u64,
}

type Series = (u32, Vec<Step>);

fn sets_swept(
    family: &str,
    deep: bool,
    series: impl Fn(&Ground) -> Vec<Series>,
) -> (Counts, Vec<String>) {
    let (mut total, mut broken) = (Counts::default(), Vec::new());
    for (seed, kind) in SEEDS_HELD
        .into_iter()
        .flat_map(|seed| KINDS.map(|kind| (seed, kind)))
    {
        let Some(ground) = ground_behind(seed, kind, TAIL) else {
            println!("READSETS-SKIP {family} {kind:?} seed={seed}");
            continue;
        };
        let mut counts = Counts::default();
        let mut ends: BTreeMap<u32, Ends> = BTreeMap::new();
        let mut breaks = 0;
        for (size, steps) in series(&ground) {
            let mut one = Counts::default();
            let said = tell(&ground, &steps, (false, deep, false), &mut one);
            let end = ends.entry(size).or_default();
            let planted = steps.iter().filter(|step| step.plant().is_some()).count() as u64;
            let clean = one.starts - planted;
            end.alike += u64::from(one.alike > 0);
            if one.dropped > 0 {
                end.dropped += 1;
            } else if one.held > 0 {
                end.held += 1;
            } else if one.rootless > 0 {
                end.kept += 1;
            } else if one.live == planted + clean {
                end.served += 1;
            } else {
                end.other += 1;
            }
            for what in said {
                breaks += 1;
                broken.push(format!("{family} {kind:?} seed {seed} {steps:?} :: {what}"));
            }
            counts.add(&one);
        }
        println!(
            "READSETS {family} {kind:?} seed={seed} reads={} breaks={breaks} {counts:?}",
            ground.reads
        );
        for (size, end) in &ends {
            println!("READSETS-ENDS {family} {kind:?} seed={seed} size={size} {end:?}");
        }
        total.add(&counts);
    }
    let mut properties: BTreeMap<&str, u64> = BTreeMap::new();
    for what in &broken {
        let named = ["P1", "P2", "P3", "P4", "P5", "P6"]
            .into_iter()
            .find(|name| what.contains(&format!(": {name}: ")));
        *properties.entry(named.unwrap_or("other")).or_default() += 1;
    }
    println!("READSETS-PROPERTIES {family} {properties:?} {total:?}");
    broken.sort_by_key(String::len);
    for what in broken.iter().take(16) {
        println!("READSETS-BREAK {what}");
    }
    (total, broken)
}

fn every(shape: (u32, u8), shard: u64) {
    let family = format!("{}E reads={} shard={shard:02}", area(), shape.0);
    let (counts, broken) = over(shape, || {
        sets_swept(&family, false, |ground| {
            let mut all = Vec::new();
            for mask in (1..1u64 << ground.reads).filter(|mask| mask % SHARDS == shard) {
                let inside = (shape.0 > 1).then_some(Cause::Inside);
                let lies = LIES.map(Cause::Set).into_iter();
                for cause in lies.chain([Cause::Unlike]).chain(inside) {
                    let steps = vec![planted(Plant { cause, at: mask }), CLEAN, CLEAN, CLEAN];
                    all.push((mask.count_ones(), steps));
                }
            }
            all
        })
    });
    assert!(counts.series > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

fn few(shape: (u32, u8)) {
    let family = format!("{}M reads={}", area(), shape.0);
    let (counts, broken) = over(shape, || {
        sets_swept(&family, true, |ground| {
            let mut all = Vec::new();
            for mask in small(ground.reads + PAST, 3) {
                let size = mask.count_ones();
                let inside = (shape.0 > 1).then_some(Cause::Inside);
                let bads = BADS.map(Cause::Set).into_iter();
                for cause in bads.chain([Cause::Unlike]).chain(inside) {
                    let start = planted(Plant { cause, at: mask });
                    all.push((size, vec![start, CLEAN, CLEAN, CLEAN]));
                    if size <= 2 {
                        all.push((size, vec![start, Step::TakeOver, CLEAN, CLEAN, CLEAN]));
                        all.push((size, vec![start, start, CLEAN, CLEAN]));
                    }
                }
            }
            all.retain(|(_, steps)| one_host(steps));
            all
        })
    });
    assert!(counts.live > 0 && counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

fn mixed(shape: (u32, u8)) {
    let family = format!("{}X reads={}", area(), shape.0);
    let (counts, broken) = over(shape, || {
        sets_swept(&family, true, |ground| {
            let numbers = ground.reads + PAST;
            let mut all = Vec::new();
            for (a, b) in (0..numbers).flat_map(|a| (a + 1..numbers).map(move |b| (a, b))) {
                for (first, second) in BADS
                    .into_iter()
                    .flat_map(|first| BADS.map(|second| (first, second)))
                    .filter(|(first, second)| first != second)
                {
                    let plant = Plant {
                        cause: Cause::Two(first, second),
                        at: a | b << 8,
                    };
                    all.push((2, vec![planted(plant), CLEAN, CLEAN, CLEAN]));
                }
            }
            all
        })
    });
    assert!(counts.live > 0 && counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

const ONE: (u32, u8) = (1, *KEYS.end());

const FOUR: (u32, u8) = (4, *KEYS.end());

#[test]
fn few_wrong_reads_of_one_start_at_one_unit() {
    few(ONE);
}

#[test]
fn few_wrong_reads_of_one_start_at_four_units() {
    few(FOUR);
}

#[test]
fn few_wrong_reads_of_one_start_on_a_sealed_area() {
    sealed(|| few(ONE));
}

#[test]
fn two_kinds_of_wrong_read_in_one_start_at_one_unit() {
    mixed(ONE);
}

#[test]
fn two_kinds_of_wrong_read_in_one_start_at_four_units() {
    mixed(FOUR);
}

#[test]
fn two_kinds_of_wrong_read_in_one_start_on_a_sealed_area() {
    sealed(|| mixed(ONE));
}

#[test]
fn every_subset_of_wrong_reads_at_four_units() {
    for shard in 0..SHARDS {
        every(FOUR, shard);
    }
}

macro_rules! every {
    ($run:expr; $($name:ident: $shard:expr,)*) => {
        $(
            #[test]
            fn $name() {
                $run($shard);
            }
        )*
    };
}

every! {
    |shard| every(ONE, shard);
    every_subset_00: 0, every_subset_01: 1, every_subset_02: 2, every_subset_03: 3, every_subset_04: 4,
    every_subset_05: 5, every_subset_06: 6, every_subset_07: 7, every_subset_08: 8, every_subset_09: 9,
    every_subset_10: 10, every_subset_11: 11, every_subset_12: 12, every_subset_13: 13, every_subset_14: 14,
    every_subset_15: 15, every_subset_16: 16, every_subset_17: 17, every_subset_18: 18, every_subset_19: 19,
    every_subset_20: 20, every_subset_21: 21, every_subset_22: 22, every_subset_23: 23, every_subset_24: 24,
    every_subset_25: 25,
}

every! {
    |shard| sealed(|| every(ONE, shard));
    every_sealed_subset_00: 0, every_sealed_subset_01: 1, every_sealed_subset_02: 2, every_sealed_subset_03: 3,
    every_sealed_subset_04: 4, every_sealed_subset_05: 5, every_sealed_subset_06: 6, every_sealed_subset_07: 7,
    every_sealed_subset_08: 8, every_sealed_subset_09: 9, every_sealed_subset_10: 10, every_sealed_subset_11: 11,
    every_sealed_subset_12: 12, every_sealed_subset_13: 13, every_sealed_subset_14: 14, every_sealed_subset_15: 15,
    every_sealed_subset_16: 16, every_sealed_subset_17: 17, every_sealed_subset_18: 18, every_sealed_subset_19: 19,
    every_sealed_subset_20: 20, every_sealed_subset_21: 21, every_sealed_subset_22: 22, every_sealed_subset_23: 23,
    every_sealed_subset_24: 24, every_sealed_subset_25: 25,
}

fn pairs(shape: (u32, u8)) {
    over(shape, || {
        for seed in SEEDS_HELD {
            let ground = ground(seed, One::Fill).expect("a ground");
            let reads = ground.reads;
            let mut ends: BTreeMap<String, u64> = BTreeMap::new();
            let mut broken = Vec::new();
            for (a, b) in (0..reads).flat_map(|a| (a + 1..reads).map(move |b| (a, b))) {
                for cause in BADS.map(Cause::Set).into_iter().chain([Cause::Unlike]) {
                    let plant = Plant {
                        cause,
                        at: 1 << a | 1 << b,
                    };
                    let steps = vec![planted(plant), CLEAN, CLEAN, CLEAN];
                    let mut one = Counts::default();
                    broken.extend(tell(&ground, &steps, (false, true, false), &mut one));
                    let end = match (one.dropped, one.held, one.alike) {
                        (0, 0, _) => "serves",
                        (0, _, _) => "holds",
                        (_, _, 0) => "drops",
                        _ => "drops alike",
                    };
                    let class = |read: u64| {
                        let (unit, _) = ground.spans[read as usize];
                        format!("{:?}", class_of(unit))
                    };
                    let kind = format!("{cause:?}");
                    let key = format!("{} {} + {} {end}", kind, class(a), class(b));
                    *ends.entry(key).or_default() += 1;
                }
            }
            for (key, series) in &ends {
                println!(
                    "READSETS-PAIRS {} reads={} seed={seed} {series} {key}",
                    area(),
                    shape.0
                );
            }
            assert_eq!(broken, Vec::<String>::new());
        }
    });
}

#[test]
fn every_pair_of_wrong_reads_by_the_areas_of_its_two_reads() {
    pairs(ONE);
    pairs(FOUR);
    sealed(|| pairs(ONE));
}
