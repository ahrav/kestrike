//! Each mix reuses `churned`'s request stream across owner `keys_max` values.

use std::time::Instant;

use super::*;

#[derive(Default)]
struct Wide {
    tenures: u64,
    rounds: u64,
    reads: u64,
    hits: u64,
    published: u64,
    refused: [u64; 3],
    sent: [u64; 3],
    late: (u32, u32),
    most: u32,
    used: (u64, u64, u64),
    evicted: u64,
    placed: u64,
    evicted_units: u64,
    short_stages: u64,
    short_rounds: u64,
    spells: Vec<u64>,
    kept: Vec<u64>,
    other: u64,
    marks: (u64, usize, u64),
}

fn class(body: usize) -> usize {
    match body {
        0..=4032 => 0,
        241_059 | LARGEST => 2,
        _ => 1,
    }
}

fn churned_wide(
    mix: &Mix,
    (slots, fills): (u64, u32),
    pause: u32,
    (peers, each): (usize, usize),
) -> Wide {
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
    let config = sized((prefix + mix.payload) * IO_UNIT as u64);
    let plan = planned(&config).expect("the sizing plans");
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; LARGEST];
    let (mut stream, mut left) = (SplitMix64::new(mix.seed), mix.requests);
    let mut counts = Wide::default();
    counts.used.2 = 1_000;
    for turn in 0.. {
        let counted = turn >= mix.settle;
        let before = last_suffix(&volume);
        let (mut rounds, mut open, mut refused) = (0_u64, false, 0_u32);
        let mut cut = None::<Volume>;
        let mut lanes: Vec<_> = (0..peers * each)
            .map(|_| (None, None, None::<u32>, None::<u32>, 0_u32))
            .collect();
        let (mut first, mut late, mut filled) = (None::<u64>, Vec::new(), 0_u32);
        let (mut spell, mut totals) = (None::<u64>, None);
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            if !open && rounds % 50 == 0 {
                let last = last_suffix(&volume);
                open = last.is_some() && last != before;
            }
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            if !open || cut.is_some() {
                return;
            }
            let domain = round.storage.domain_report().expect("a live storage");
            if first.is_none() {
                first = Some(rounds);
                counts.marks = (
                    domain.low_units,
                    domain.min_free_slots,
                    domain.retired_limit,
                );
                if counted && turn > 0 {
                    counts.kept.push(domain.kept_run);
                }
            }
            if counted {
                counts.rounds += 1;
                let short = domain.kept_run > 0 && domain.longest_run < domain.kept_run;
                counts.short_rounds += u64::from(short);
                match (short, spell) {
                    (true, None) => spell = Some(rounds),
                    (false, Some(since)) => {
                        counts.spells.push(rounds - since);
                        spell = None;
                    }
                    _ => {}
                }
            }
            if refused >= 2 || left == 0 || filled >= fills {
                if left == 0 || journal_at_rest(round) {
                    totals = Some(round.storage.maintain_totals());
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            for (place, lane) in lanes.iter_mut().enumerate() {
                let (fetch, upload, reading, putting, rest) = lane;
                if left == 0 {
                    break;
                }
                if *rest > 0 {
                    *rest -= 1;
                    continue;
                }
                let client = &mut round.clients[place % peers];
                if let Some(index) = *putting {
                    let body = (mix.body)(index);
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
                            let used = (mix.payload - domain.free_units) * 1_000 / mix.payload;
                            if counted {
                                counts.published += 1;
                                counts.used = (
                                    counts.used.0 + used,
                                    counts.used.1 + 1,
                                    counts.used.2.min(used),
                                );
                            }
                        }
                        UploadOutcome::Failed(Status::StoragePressure) => {}
                        other if peers * each == 1 => {
                            panic!("a PUT of tenure {turn} ended {other:?}")
                        }
                        _ => counts.other += u64::from(counted),
                    }
                    if counted {
                        counts.sent[class(body)] += 1;
                        counts.refused[class(body)] +=
                            u64::from(outcome != UploadOutcome::Published);
                    }
                    if class(body) == 2 {
                        late.push((rounds, outcome != UploadOutcome::Published));
                    }
                    (refused, *putting, *rest) = (0, None, pause);
                    continue;
                }
                let index = *reading.get_or_insert_with(|| drawn_key(&mut stream, mix.keys));
                let hit = match get(client, fetch, turning_key(index), round.now) {
                    None => continue,
                    Some((Fetched::Complete, _)) => true,
                    Some((Fetched::Missing, _)) => false,
                    Some((other, _)) if peers * each == 1 => {
                        panic!("a GET of tenure {turn} ended {other:?}")
                    }
                    Some(_) => {
                        counts.other += u64::from(counted);
                        (*reading, left) = (None, left - 1);
                        continue;
                    }
                };
                (*reading, left) = (None, left - 1);
                *putting = (!hit).then_some(index);
                if hit {
                    *rest = pause;
                }
                if counted {
                    counts.reads += 1;
                    counts.hits += u64::from(hit);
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
            (peers, true),
            script,
        );
        volume = cut.expect("the tenure ended at its journal's bound or at the stream's end");
        if counted {
            counts.tenures += 1;
            let tenth = first.map_or(0, |first| first + (rounds - first) / 10);
            let behind = late.iter().filter(|(at, _)| *at >= tenth);
            let (sent, lost) = behind.fold((0, 0), |(sent, lost), (_, refused)| {
                (sent + 1, lost + u32::from(*refused))
            });
            counts.late = (counts.late.0 + sent, counts.late.1 + lost);
            counts.most = counts.most.max(lost);
            if let Some(totals) = totals {
                counts.evicted += totals.evicted;
                counts.placed += totals.placed;
                counts.evicted_units += totals.evicted_units;
                counts.short_stages += totals.short_stages;
            }
        }
        if left == 0 {
            break;
        }
    }
    counts
}

fn spread(index: u32) -> usize {
    match 1 + index as usize % 63 {
        1 => 1024,
        units => (units - 1) * IO_UNIT - 64,
    }
}

fn thousandth(index: u32) -> usize {
    if index.is_multiple_of(1000) {
        LARGEST
    } else {
        1024
    }
}

fn hundredth(index: u32) -> usize {
    if index.is_multiple_of(100) {
        LARGEST
    } else {
        1024
    }
}

fn four(index: u32) -> usize {
    [8_076, 8_192, 15_743, 241_059][index as usize % 4]
}

fn unit(_: u32) -> usize {
    1024
}

#[test]
fn outside_the_scene_under_a_slot_table_of_its_own_length() {
    let Ok(scene) = std::env::var("OUTSIDE_WINDOW_SCENE") else {
        return;
    };
    let mut parts = scene.split(',');
    let name = parts.next().expect("a mix");
    let mut number = || -> u64 {
        let part = parts.next().expect("a number");
        part.parse().expect("digits")
    };
    let (slots, requests, seed, settle) = (number(), number(), number(), number());
    let pause = number() as u32;
    let (peers, each) = (number() as usize, number() as usize);
    let mut word = |unset: u64| -> u64 {
        let part = parts.next();
        part.map_or(unset, |part| part.parse().expect("digits"))
    };
    let (payload, keys, fills) = (word(8192), word(16384) as u32, word(1_027) as u32);
    let body = match name {
        "spread" => spread as fn(u32) -> usize,
        "thousandth" => thousandth,
        "hundredth" => hundredth,
        "four" => four,
        "unit" => unit,
        other => panic!("no mix {other}"),
    };
    let mix = Mix {
        payload,
        keys,
        requests,
        seed,
        settle: settle as usize,
        body,
    };
    let start = Instant::now();
    let counts = churned_wide(&mix, (slots, fills), pause, (peers, each));
    let seconds = start.elapsed().as_secs_f64();
    let mut spells = counts.spells.clone();
    spells.sort_unstable();
    let at = |part: usize| {
        let place = (spells.len() * part / 100).min(spells.len().saturating_sub(1));
        spells.get(place).copied().unwrap_or(0)
    };
    println!(
        "OUTSIDE_SCENE mix={name} slots={slots} payload={payload} keys={keys} fills={fills} pause={pause} peers={peers} each={each} other={} requests={requests} seed={seed} settle={settle} \
         tenures={} rounds={} reads={} hits={} published={} sent={:?} refused={:?} late={:?} most={} \
         used_mean={} used_least={} evicted={} placed={} evicted_units={} short_stages={} \
         short_rounds={} spells={} spell_p50={} spell_p90={} spell_max={} spell_sum={} kept={:?} \
         marks={:?} seconds={seconds:.1}",
        counts.other,
        counts.tenures,
        counts.rounds,
        counts.reads,
        counts.hits,
        counts.published,
        counts.sent,
        counts.refused,
        counts.late,
        counts.most,
        counts.used.0 / counts.used.1.max(1),
        counts.used.2,
        counts.evicted,
        counts.placed,
        counts.evicted_units,
        counts.short_stages,
        counts.short_rounds,
        spells.len(),
        at(50),
        at(90),
        spells.last().copied().unwrap_or(0),
        spells.iter().sum::<u64>(),
        &counts.kept[..counts.kept.len().min(4)],
        counts.marks,
    );
}
