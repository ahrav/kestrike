//! The probe measures the share of each complete band whose units qualify and the longest run outside that share. A zero span selects marked units; positive spans select units by charged writes since the resident's last recorded read, in thousandths of `payload`.

use std::collections::HashMap;
use std::time::Instant;

use super::*;
use crate::storage::owner_fixture::outside_band_map;

const WIDTHS: [u64; 4] = [63, 126, 256, 1024];

const SPANS: [u64; 5] = [0, 250, 500, 750, 1000];

const GRID: usize = 40;

struct Law {
    hot: u32,
    cold: u32,
    share: u64,
    body: fn(u32) -> usize,
}

struct Bands {
    samples: u64,
    units: [u64; 4],
    curve: [u64; GRID],
    shares: Vec<Vec<u32>>,
    runs: Vec<Vec<u32>>,
    charges: HashMap<usize, u32>,
    guessed: u64,
}

fn draw(stream: &mut SplitMix64, law: &Law) -> u32 {
    if law.share == 0 {
        return drawn_key(stream, law.cold);
    }
    if stream.below(1000) < law.share {
        stream.below(u64::from(law.hot)) as u32
    } else {
        law.hot + stream.below(u64::from(law.cold)) as u32
    }
}

fn part(sorted: &[u32], of: usize) -> u32 {
    let place = (sorted.len() * of / 100).min(sorted.len().saturating_sub(1));
    sorted.get(place).copied().unwrap_or(0)
}

fn sample(
    bands: &mut Bands,
    map: &[(u64, u64, u32, bool, u64)],
    (known, hit, fills): (&HashMap<u64, u32>, &HashMap<u32, usize>, &[u32]),
    law: &Law,
    payload: u64,
) {
    for &(print, _, len, _, _) in map {
        if let Some(&index) = known.get(&print) {
            bands.charges.insert((law.body)(index), len);
        }
    }
    let mut before = Vec::with_capacity(fills.len() + 1);
    let mut written = 0_u64;
    for &index in fills {
        before.push(written);
        let body = (law.body)(index);
        let charge = bands.charges.get(&body).copied();
        bands.guessed += u64::from(charge.is_none());
        written += u64::from(charge.unwrap_or(body.div_ceil(IO_UNIT) as u32 + 1));
    }
    before.push(written);
    bands.samples += 1;
    let mut age = vec![u32::MAX; payload as usize];
    let mut marked = vec![false; payload as usize];
    for &(print, start, len, mark, _) in map {
        let wide = u64::from(len);
        let index = known.get(&print).copied();
        bands.units[0] += wide;
        bands.units[2] += wide * u64::from(mark);
        bands.units[3] += wide * u64::from(index.is_none());
        let warm = index.is_some_and(|index| law.share > 0 && index < law.hot);
        bands.units[1] += wide * u64::from(warm);
        let since = index.and_then(|index| hit.get(&index)).map(|&at| {
            let apart = (written - before[at]) * 1000 / payload;
            apart.min(u64::from(u32::MAX - 1)) as u32
        });
        for unit in start..(start + wide).min(payload) {
            marked[unit as usize] = mark;
            age[unit as usize] = since.unwrap_or(u32::MAX);
        }
    }
    for (place, sum) in bands.curve.iter_mut().enumerate() {
        let bound = (place as u32 + 1) * 50;
        *sum += age.iter().filter(|&&since| since <= bound).count() as u64;
    }
    for (first, &span) in SPANS.iter().enumerate() {
        for (second, &width) in WIDTHS.iter().enumerate() {
            let place = first * WIDTHS.len() + second;
            for band in 0..payload / width {
                let (mut kept, mut run, mut longest) = (0_u32, 0_u32, 0_u32);
                for unit in (band * width) as usize..((band + 1) * width) as usize {
                    let stays = match span {
                        0 => marked[unit],
                        _ => u64::from(age[unit]) <= span,
                    };
                    if stays {
                        (kept, run) = (kept + 1, 0);
                    } else {
                        run += 1;
                        longest = longest.max(run);
                    }
                }
                bands.shares[place].push(kept * 1000 / width as u32);
                bands.runs[place].push(longest);
            }
        }
    }
}
fn banded(
    law: &Law,
    (payload, requests, seed): (u64, u64, u64),
    (settle, every, span): (usize, usize, u32),
    slots: u64,
) -> (Bands, [u64; 6]) {
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: slots,
        volume_bytes,
        ..configured()
    };
    let prefix = planned(&sized(1 << 34))
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + payload) * IO_UNIT as u64);
    let plan = planned(&config).expect("the sizing plans");
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; LARGEST];
    let (mut stream, mut left) = (SplitMix64::new(seed), requests);
    let places = SPANS.len() * WIDTHS.len();
    let mut bands = Bands {
        samples: 0,
        units: [0; 4],
        curve: [0; GRID],
        shares: vec![Vec::new(); places],
        runs: vec![Vec::new(); places],
        charges: HashMap::new(),
        guessed: 0,
    };
    let mut counts = [0_u64; 6];
    let (mut known, mut hit) = (HashMap::<u64, u32>::new(), HashMap::<u32, usize>::new());
    let mut fills = Vec::<u32>::new();
    for turn in 0.. {
        let counted = turn >= settle;
        let before = last_suffix(&volume);
        let (mut rounds, mut open, mut refused) = (0_u64, false, 0_u32);
        let mut cut = None::<Volume>;
        let mut lanes = [(None, None, None::<u32>, None::<u32>, 0_u32)];
        let mut filled = 0_u32;
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            if !open && rounds.is_multiple_of(50) {
                let last = last_suffix(&volume);
                open = last.is_some() && last != before;
            }
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            if !open || cut.is_some() {
                return;
            }
            if refused >= 2 || left == 0 || filled >= span {
                if left == 0 || journal_at_rest(round) {
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            for lane in lanes.iter_mut() {
                let (fetch, upload, reading, putting, rest) = lane;
                if *rest > 0 {
                    *rest -= 1;
                    continue;
                }
                let client = &mut round.clients[0];
                if let Some(index) = *putting {
                    let body = (law.body)(index);
                    let key = (turning_key(index), 0);
                    let Some(outcome) = put(client, upload, key, &object[..body], round.now).0
                    else {
                        continue;
                    };
                    match outcome {
                        UploadOutcome::Failed(Status::ObjectPressure) => {
                            (refused, *rest) = (refused + 1, 600);
                            continue;
                        }
                        UploadOutcome::Published => {
                            filled += 1;
                            hit.remove(&index);
                            fills.push(index);
                            counts[2] += u64::from(counted);
                            if counted && fills.len().is_multiple_of(every) {
                                let map = outside_band_map(round.storage);
                                sample(&mut bands, &map, (&known, &hit, &fills), law, payload);
                            }
                        }
                        UploadOutcome::Failed(Status::StoragePressure) => {
                            counts[3] += u64::from(counted);
                        }
                        other => panic!("a PUT of tenure {turn} ended {other:?}"),
                    }
                    (refused, *putting) = (0, None);
                    continue;
                }
                let index = *reading.get_or_insert_with(|| draw(&mut stream, law));
                let found = match get(client, fetch, turning_key(index), round.now) {
                    None => continue,
                    Some((Fetched::Complete, _)) => true,
                    Some((Fetched::Missing, _)) => false,
                    Some((other, _)) => panic!("a GET of tenure {turn} ended {other:?}"),
                };
                (*reading, left) = (None, left - 1);
                *putting = (!found).then_some(index);
                if found {
                    hit.insert(index, fills.len());
                } else if let Some(route) = round.storage.route(&turning_key(index)) {
                    known.entry(route.fingerprint()).or_insert(index);
                }
                let warm = law.share > 0 && index < law.hot;
                if counted {
                    counts[0] += 1;
                    counts[1] += u64::from(found);
                    counts[4] += u64::from(warm);
                    counts[5] += u64::from(warm && found);
                }
            }
        };
        let role = match turn {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        tenure(
            &plan,
            config.volume_bytes,
            (role, &volume),
            (1, true),
            script,
        );
        volume = cut.expect("the tenure ended at its journal's bound or at the stream's end");
        if left == 0 {
            break;
        }
    }
    (bands, counts)
}

fn spread_units(index: u32) -> usize {
    match 1 + index as usize % 63 {
        1 => 1024,
        units => (units - 1) * IO_UNIT - 64,
    }
}

fn one_unit(_: u32) -> usize {
    1024
}

#[test]
fn outside_the_share_of_a_band_that_was_read_within_a_span_of_writes() {
    let Ok(scene) = std::env::var("OUTSIDE_BAND_SCENE") else {
        return;
    };
    let mut parts = scene.split(',');
    let name = parts.next().expect("a mix");
    let mut number = || -> u64 {
        let part = parts.next().expect("a number");
        part.parse().expect("digits")
    };
    let (slots, payload, requests, seed) = (number(), number(), number(), number());
    let (settle, every) = (number() as usize, number() as usize);
    let (share, hot, cold) = (number(), number() as u32, number() as u32);
    let tenure = parts
        .next()
        .map_or(1_027, |word| word.parse().expect("digits"));
    let body = match name {
        "spread" => spread_units as fn(u32) -> usize,
        "unit" => one_unit,
        other => panic!("no mix {other}"),
    };
    let law = Law {
        hot,
        cold,
        share,
        body,
    };
    let start = Instant::now();
    let (bands, counts) = banded(
        &law,
        (payload, requests, seed),
        (settle, every, tenure),
        slots,
    );
    let seconds = start.elapsed().as_secs_f64();
    let whole = bands.samples.max(1) * payload;
    let charges = bands.charges.values();
    println!(
        "OUTSIDE_BAND mix={name} slots={slots} payload={payload} requests={requests} seed={seed} settle={settle} \
         every={every} share={share} hot={hot} cold={cold} reads={} hits={} published={} refused={} hot_reads={} \
         hot_hits={} samples={} resident={} hot_units={} marked={} unmatched={} charges={} least={} most={} \
         guessed={} seconds={seconds:.1}",
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        counts[4],
        counts[5],
        bands.samples,
        bands.units[0] * 1000 / whole,
        bands.units[1] * 1000 / whole,
        bands.units[2] * 1000 / whole,
        bands.units[3] * 1000 / whole,
        bands.charges.len(),
        charges.clone().min().copied().unwrap_or(0),
        charges.max().copied().unwrap_or(0),
        bands.guessed,
    );
    let curve: Vec<u64> = bands.curve.iter().map(|sum| sum * 1000 / whole).collect();
    println!("OUTSIDE_BAND_CURVE seed={seed} step=50 {curve:?}");
    for (first, span) in SPANS.iter().enumerate() {
        for (second, width) in WIDTHS.iter().enumerate() {
            let place = first * WIDTHS.len() + second;
            let (mut shares, mut runs) = (bands.shares[place].clone(), bands.runs[place].clone());
            shares.sort_unstable();
            runs.sort_unstable();
            let count = shares.len().max(1) as u64;
            let mean = shares.iter().map(|&share| u64::from(share)).sum::<u64>() / count;
            let none = shares.iter().filter(|&&share| share == 0).count();
            let high = shares.iter().filter(|&&share| share >= 900).count();
            let fit = runs.iter().filter(|&&run| run >= 63).count();
            println!(
                "OUTSIDE_BAND_ROW seed={seed} span={span} width={width} bands={} mean={mean} p25={} p50={} p75={} \
                 none={none} high={high} run_p25={} run_p50={} run_p75={} run63={fit}",
                shares.len(),
                part(&shares, 25),
                part(&shares, 50),
                part(&shares, 75),
                part(&runs, 25),
                part(&runs, 50),
                part(&runs, 75),
            );
        }
    }
}
