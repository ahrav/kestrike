use super::super::span::with_reads;
use super::*;

struct Keys(u8);

impl Drop for Keys {
    fn drop(&mut self) {
        KEYSPAN.with(|keys| keys.set(self.0));
    }
}

fn over<R>((units, keys): (u32, u8), run: impl FnOnce() -> R) -> R {
    let _before = Keys(KEYSPAN.with(|span| span.replace(keys)));
    with_reads(units, run)
}

const ROOMY: u8 = 48;

fn area() -> char {
    match SEALED.with(Cell::get) {
        true => 'S',
        false => 'W',
    }
}

fn one_host(steps: &[Step]) -> bool {
    !SEALED.with(Cell::get) || !steps.contains(&Step::TakeOver)
}

const SHAPES: [(u32, u8); 6] = [
    (1, *KEYS.end()),
    (2, *KEYS.end()),
    (4, *KEYS.end()),
    (1, ROOMY),
    (2, ROOMY),
    (4, ROOMY),
];

fn wide_causes(units: u32) -> Vec<Cause> {
    let mut causes = CAUSES.to_vec();
    causes.extend((1..units).map(Cause::ShortOf));
    causes.extend([
        Cause::Partial(1),
        Cause::Partial(8),
        Cause::LandHead,
        Cause::LandTail,
    ]);
    causes.extend((0..u64::from(units)).map(Cause::Blink));
    causes.extend((0..u64::from(units)).map(Cause::BlinkOther));
    causes
}

fn longest(ground: &Ground) -> u64 {
    let load = ground.spans.iter().take(ground.reads as usize);
    load.map(|span| span.1).max().unwrap_or(0)
}

#[test]
fn a_longer_read_length_gives_the_load_reads_of_more_than_one_unit() {
    for shape in SHAPES {
        over(shape, || {
            for seed in SEEDS_HELD {
                let ground = ground(seed, One::Fill).expect("a ground");
                let reads: Vec<(u64, u64, Class)> = (ground.spans.iter())
                    .take(ground.reads as usize)
                    .map(|(unit, units)| (*unit, *units, class_of(*unit)))
                    .collect();
                let record = shard_record(&ground.world.volume.0);
                println!(
                    "READWIDE-GROUND shape={shape:?} seed={seed} reads={} longest={} {reads:?} ledger={} checkpoint={:?} suffixes={:?}",
                    ground.reads,
                    longest(&ground),
                    ground.world.held.len(),
                    record.checkpoint,
                    record.ancestry.as_slice()
                );
                assert!(
                    shape.0 == 1 || longest(&ground) > 1,
                    "shape {shape:?} seed {seed}: no read of the load spans two units"
                );
                let units = record.checkpoint.map_or(0, |named| named.units);
                assert!(
                    shape.1 != ROOMY || units >= 3,
                    "shape {shape:?} seed {seed}: the named slot holds {units} units"
                );
            }
        });
    }
}

fn once(shape: (u32, u8), takeover: bool) {
    let family = match takeover {
        false => format!("{}1 reads={} keys={}", area(), shape.0, shape.1),
        true => format!("{}5 reads={} keys={}", area(), shape.0, shape.1),
    };
    let (counts, broken) = over(shape, || {
        swept(&family, (false, true, false), |ground| {
            (plants(ground, &wide_causes(shape.0)).into_iter())
                .map(|plant| match takeover {
                    false => vec![planted(plant), CLEAN, CLEAN, CLEAN],
                    true => vec![planted(plant), Step::TakeOver, CLEAN, CLEAN, CLEAN],
                })
                .collect()
        })
    });
    assert!(counts.live > 0 && counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

fn stays(shape: (u32, u8)) {
    let family = format!("{}3 reads={} keys={}", area(), shape.0, shape.1);
    let (counts, broken) = over(shape, || {
        swept(&family, (true, true, false), |ground| {
            (lasting(ground).into_iter())
                .flat_map(|plant| {
                    let start = planted(plant);
                    [
                        vec![start; 4],
                        vec![start, start, Step::TakeOver, start, start],
                    ]
                })
                .filter(|steps| one_host(steps))
                .collect()
        })
    });
    let _ = STAYED.with(|all| std::mem::take(&mut *all.borrow_mut()));
    assert!(counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

macro_rules! shapes {
    ($($once:ident, $behind:ident, $stays:ident: $shape:expr,)*) => {
        $(
            #[test]
            fn $once() {
                once($shape, false);
            }

            #[test]
            fn $behind() {
                once($shape, true);
            }

            #[test]
            fn $stays() {
                stays($shape);
            }
        )*
    };
}

shapes! {
    w1_reads_1_keys_12, w5_reads_1_keys_12, w3_reads_1_keys_12: SHAPES[0],
    w1_reads_2_keys_12, w5_reads_2_keys_12, w3_reads_2_keys_12: SHAPES[1],
    w1_reads_4_keys_12, w5_reads_4_keys_12, w3_reads_4_keys_12: SHAPES[2],
    w1_reads_1_keys_48, w5_reads_1_keys_48, w3_reads_1_keys_48: SHAPES[3],
    w1_reads_2_keys_48, w5_reads_2_keys_48, w3_reads_2_keys_48: SHAPES[4],
    w1_reads_4_keys_48, w5_reads_4_keys_48, w3_reads_4_keys_48: SHAPES[5],
}

const BADS: [Bad; 4] = [Bad::Failed, Bad::Short, Bad::Lying, Bad::Other(0)];

fn twice(shape: (u32, u8)) {
    let family = format!("{}6 reads={} keys={}", area(), shape.0, shape.1);
    let (counts, broken) = over(shape, || {
        swept(&family, (false, true, false), |ground| {
            let units: BTreeSet<u64> = (ground.spans.iter().take(ground.reads as usize))
                .flat_map(|span| span.0..span.0 + span.1)
                .collect();
            let mut all = Vec::new();
            for unit in units {
                for (first, second) in BADS
                    .into_iter()
                    .flat_map(|first| BADS.map(|second| (first, second)))
                    .filter(|(first, second)| first != second)
                {
                    let plant = Plant {
                        cause: Cause::Pair(first, second),
                        at: unit,
                    };
                    all.push(vec![planted(plant), CLEAN, CLEAN, CLEAN]);
                    all.push(vec![planted(plant), Step::TakeOver, CLEAN, CLEAN, CLEAN]);
                }
            }
            all.retain(|steps| one_host(steps));
            all
        })
    });
    assert!(counts.live > 0 && counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

macro_rules! twice {
    ($($name:ident: $shape:expr,)*) => {
        $(
            #[test]
            fn $name() {
                twice($shape);
            }
        )*
    };
}

twice! {
    w6_reads_1_keys_12: SHAPES[0],
    w6_reads_2_keys_12: SHAPES[1],
    w6_reads_4_keys_12: SHAPES[2],
    w6_reads_1_keys_48: SHAPES[3],
    w6_reads_2_keys_48: SHAPES[4],
    w6_reads_4_keys_48: SHAPES[5],
}

fn long_hold(starts: usize, takeover: bool) {
    let family = format!("W7 starts={starts} takeover={takeover}");
    let (counts, broken) = swept(&family, (false, true, false), |ground| {
        let units: BTreeSet<u64> = (ground.spans.iter().take(ground.reads as usize))
            .map(|span| span.0)
            .collect();
        let mut all = Vec::new();
        for unit in units {
            for cause in [
                Cause::Each(Bad::Failed),
                Cause::Each(Bad::Short),
                Cause::First(Bad::Lying),
                Cause::Second(Bad::Lying),
                Cause::First(Bad::Other(0)),
                Cause::Second(Bad::Other(0)),
            ] {
                let start = planted(Plant { cause, at: unit });
                let mut steps = vec![start; starts];
                if takeover {
                    steps.insert(starts / 2, Step::TakeOver);
                }
                steps.extend([CLEAN, CLEAN]);
                all.push(steps);
            }
        }
        all
    });
    println!("READWIDE-LONG {family} {counts:?}");
    assert!(counts.live > 0 && counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

#[test]
fn w7_twelve_held_starts_then_the_cause_goes() {
    long_hold(12, false);
}

#[test]
fn w7_forty_held_starts_then_the_cause_goes() {
    long_hold(40, false);
}

#[test]
fn w7_forty_held_starts_with_a_takeover_then_the_cause_goes() {
    long_hold(40, true);
}

struct Unsealed;

impl Drop for Unsealed {
    fn drop(&mut self) {
        SEALED.with(|sealed| sealed.set(false));
    }
}

fn sealed<R>(run: impl FnOnce() -> R) -> R {
    use crate::storage::device::BlockWrite;
    let _facts = crate::storage::volume_fixture::OneBlock::hold(BlockWrite::Sealed);
    SEALED.with(|sealed| sealed.set(true));
    let _off = Unsealed;
    run()
}

#[test]
fn a_sealed_area_gives_the_ground_a_warm_load() {
    for units in [1, 2, 4] {
        sealed(|| {
            over((units, *KEYS.end()), || {
                for seed in SEEDS_HELD {
                    let ground = ground(seed, One::Fill).expect("a ground");
                    let reads: Vec<(u64, u64, Class)> = (ground.spans.iter())
                        .take(ground.reads as usize)
                        .map(|(unit, units)| (*unit, *units, class_of(*unit)))
                        .collect();
                    let record = shard_record(&ground.world.volume.0);
                    println!(
                        "READWIDE-SEALED reads={units} seed={seed} reads={} longest={} {reads:?} ledger={} checkpoint={:?} suffixes={:?}",
                        ground.reads,
                        longest(&ground),
                        ground.world.held.len(),
                        record.checkpoint,
                        record.ancestry.as_slice()
                    );
                }
            });
        });
    }
}

macro_rules! sealed_shapes {
    ($($once:ident, $stays:ident, $twice:ident: $units:expr,)*) => {
        $(
            #[test]
            fn $once() {
                sealed(|| once(($units, *KEYS.end()), false));
            }

            #[test]
            fn $stays() {
                sealed(|| stays(($units, *KEYS.end())));
            }

            #[test]
            fn $twice() {
                sealed(|| twice(($units, *KEYS.end())));
            }
        )*
    };
}

sealed_shapes! {
    s1_reads_1, s3_reads_1, s6_reads_1: 1,
    s1_reads_2, s3_reads_2, s6_reads_2: 2,
    s1_reads_4, s3_reads_4, s6_reads_4: 4,
}

#[path = "duties_read_sets_tests.rs"]
mod sets;
