use std::collections::BTreeMap;

use super::*;
use crate::net::SessionState;

fn knob(name: &str, default: u64) -> u64 {
    env_knob(name, default)
}

fn pace_key(n: u64) -> [u8; 32] {
    let mut key = [0x50_u8; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

fn pace_bytes(n: u64, len: usize) -> Vec<u8> {
    (0..len as u64)
        .map(|at| at.wrapping_mul(31).wrapping_add(n) as u8)
        .collect()
}

fn put_fast<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    upload: &mut Upload,
    (key, version): ([u8; 32], u64),
    (object, ttl_ms): (&[u8], u32),
    now: u64,
) -> Option<UploadOutcome> {
    match *upload {
        None => {
            if let Ok(id) = client.put(key, CacheVersion(version), now, 2_000_000) {
                *upload = Some((id, false, 0));
            }
        }
        Some((id, prepared, mut supplied)) => {
            if supplied == u32::MAX {
                if client.retire(id) {
                    *upload = None;
                } else {
                    RETIRE_WAITS.set(RETIRE_WAITS.get() + 1);
                }
            } else if let Some(outcome) = client.put_outcome(id) {
                let _abandoned = outcome == UploadOutcome::Unknown && client.abandon(id);
                if client.retire(id) {
                    *upload = None;
                } else {
                    RETIRE_WAITS.set(RETIRE_WAITS.get() + 1);
                    *upload = Some((id, prepared, u32::MAX));
                }
                return Some(outcome);
            } else if !prepared {
                let prepared = client.prepare(id, 0, object.len() as u32, ttl_ms);
                assert!(matches!(prepared, Ok(()) | Err(PrepareRefused::Phase)));
                *upload = Some((id, prepared.is_ok(), 0));
            } else {
                let mut pieces = object.chunks(FRAGMENT_LEN as usize).skip(supplied as usize);
                let most = env_knob("PC_SUPPLY", u64::MAX);
                let mut given = 0;
                while given < most
                    && let Some(piece) = pieces.next()
                    && client.supply(id, supplied, piece).is_ok()
                {
                    supplied += 1;
                    given += 1;
                }
                *upload = Some((id, true, supplied));
            }
        }
    }
    None
}

thread_local! {
    static RETIRE_WAITS: Cell<u64> = const { Cell::new(0) };
}

#[derive(Default)]
struct Going {
    upload: Upload,
    key: u64,
    object: Vec<u8>,
    busy: bool,
    begun: u64,
    rest: u64,
}

fn spread(samples: &[u32]) -> String {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    if n == 0 {
        return "n=0".to_owned();
    }
    let pick = |q: usize| sorted[(n - 1) * q / 1000];
    let sum: u64 = sorted.iter().map(|&v| u64::from(v)).sum();
    format!(
        "n={n} mean={} p10={} p50={} p90={} p99={} max={}",
        sum / n as u64,
        pick(100),
        pick(500),
        pick(900),
        pick(990),
        sorted[n - 1]
    )
}

#[test]
fn fills_at_the_pace_of_a_drive() {
    let units = knob("PC_UNITS", 262_144);
    let keys = knob("PC_KEYS", 65_536);
    let size = knob("PC_SIZE", 253_888) as usize;
    let (size_other, mix) = (
        knob("PC_SIZE2", 0) as usize,
        knob("PC_SIZE2_EVERY", 2).max(1),
    );
    let size_of = move |key: u64| {
        if size_other > 0 && key % mix == mix - 1 {
            size_other
        } else {
            size
        }
    };
    let each = knob("PC_EACH", 2) as usize;
    let mut fills = knob("PC_FILLS", 600);
    let pace = knob("PC_PACE", 1).max(1);
    let serving = knob("PC_DUTIES", 1) > 0;
    let (limit, walled) = (knob("PC_ROUNDS", 2_000_000), knob("PC_WALL", 0) > 0);
    let ttl = 86_400_000_u32;
    let again = knob("PC_AGAIN", 0);
    let one = knob("PC_ONE", 0) > 0;
    let verify = knob("PC_VERIFY", 0) > 0;
    let mut kept = Vec::<u64>::new();
    let (mut verify_at, mut present, mut gone) = (0_usize, 0_u64, 0_u64);
    let mut place = std::collections::HashMap::<u64, usize>::new();
    let mut read_age = [[0_u64; 24]; 2];
    type Fetch = Option<(RequestId, Vec<u8>)>;
    let mut fetches: [(Fetch, Option<u64>); 2] = [(None, None), (None, None)];
    SLOTS.set(Some(knob("PC_SLOTS", 6) as u32));
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: keys,
        object_bytes: 253_888,
        volume_bytes,
        ..configured()
    };
    let prefix = planned_on(&sized(knob("PC_PLAN_BYTES", 1 << 32)), DeviceKind::Nvme)
        .expect("the keys plan")
        .layout()
        .units;
    let volume_bytes = (prefix + units) * IO_UNIT as u64;
    let plan = planned_on(&sized(volume_bytes), DeviceKind::Nvme).expect("the sizing plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(volume_bytes),
        registry: shared_table(Vec::new()),
    };
    println!(
        "PPLAN units={units} keys={keys} volume={volume_bytes} prefix={prefix} size={size} each={each} fills={fills} \
         pace={pace} duties={serving}"
    );
    let mut going: Vec<Vec<Going>> = (0..2)
        .map(|_| (0..each).map(|_| Going::default()).collect())
        .collect();
    let (mut started, mut published, mut bytes) = (0_u64, 0_u64, 0_u64);
    let mut refused = BTreeMap::<String, u64>::new();
    let (mut rounds, mut first_pub, mut last_pub, mut fill_rounds) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut first_bad = None::<(u64, u64, u64, String)>;
    let (mut is_open, mut last_head, mut blocks, mut open_at) = (false, 0_u64, 0_u64, 0_u64);
    let (mut base, mut seen) = (None::<crate::net::PutReport>, None::<crate::net::PutReport>);
    let (mut base_blocks, mut room_first) = (0_u64, 0_usize);
    let mut in_round = [0_u64; 9];
    let (mut wall, mut stream_on) = (Vec::<u32>::new(), false);
    let (mut by_peer, mut fill_spread) = ([0_u64; 2], Vec::<u32>::new());
    let (mut turn_sum, mut mux_sum, mut disk_sum, mut turns) = (0_u64, 0_u64, 0_u64, 0_u64);
    let (mut room_zero, mut room_low) = (0_u64, usize::MAX);
    let mut serve_base = 0_u64;
    let (span_most, quiet) = (knob("PC_SPAN", u64::MAX), knob("PC_QUIET", u64::MAX));
    let (bucket, verify_last) = (
        knob("PC_BUCKET", 10_000).max(1),
        knob("PC_VERIFY_LAST", u64::MAX),
    );
    let (margin, gap_floor) = (knob("PC_MARGIN", SUFFIX.margin), knob("PC_GAP", 20));
    let mut secs = Vec::<String>::new();
    let (mut sec_at, mut sec_pub, mut sec_bad, mut sec_blocks, mut sec_due, mut sec_hand) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let (mut gap_most, mut gap_at, mut gaps, mut at_last) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut caps = Vec::<(u64, u64, u64, u64)>::new();
    let (mut cap_last, mut due_from, mut due_spans) = (0_u64, None::<u64>, Vec::<u32>::new());
    let (mut settled, mut journal) = (0_u64, [0_u64; 6]);
    let mut first_refused = BTreeMap::<String, (u64, u64)>::new();
    let (mut roll_due_at, mut duty) = (None::<u64>, (false, false, 0_u64, 0_u64));
    let (mut ended_by, mut verify_from) = ("fills", None::<usize>);
    let (mut due_log, mut end_quiet) = (Vec::<(u64, u64, u64)>::new(), 0_u64);
    let (mut maint_wall, mut own_wall) = (Vec::<u32>::new(), Vec::<u32>::new());
    let mut maint_prev = [0_u64; 24];
    let mut backlog = (0_u64, 0_u64, 0_u64, u64::MAX);
    let hits_each = knob("PC_HITS", 0) as usize;
    let hits_over = knob("PC_HITS_OVER", 256).max(1) as usize;
    let (skew, mut draw) = (knob("PC_SKEW", 0), 0x9E37_79B9_7F4A_7C15_u64);
    let refill_on = knob("PC_REFILL", 0) > 0;
    let mut refill = std::collections::VecDeque::<u64>::new();
    let mut reread = std::collections::VecDeque::<(usize, u64)>::new();
    let mut tries = std::collections::HashMap::<u64, u32>::new();
    let mut refilled_keys = std::collections::HashSet::<u64>::new();
    let (mut refilled, mut tried) = (0_u64, [0_u64; 9]);
    let (after, after_every) = (
        knob("PC_AFTER", 0),
        knob("PC_AFTER_EVERY", 4).max(1) as usize,
    );
    let (mut kept_at, mut after_next, mut after_delay) =
        (Vec::<u64>::new(), 0_usize, Vec::<u32>::new());
    type Hit = (Option<(RequestId, Vec<u8>)>, Option<(u64, u64, usize)>);
    let mut hit_flights: Vec<Vec<Hit>> = (0..2)
        .map(|_| (0..hits_each).map(|_| (None, None)).collect())
        .collect();
    let (mut hit_next, mut hit_done, mut hit_gone) = (0_u64, 0_u64, 0_u64);
    let (mut sec_hit, mut sec_gone, mut hit_age) = (0_u64, 0_u64, [[0_u64; 6]; 2]);
    let (mut hit_rounds, mut hit_other) = (Vec::<u32>::new(), BTreeMap::<String, u64>::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        if stream_on {
            turn_sum += TURN_LAST.get();
            mux_sum += MUX_LAST.get();
            disk_sum += DISK_LAST.get();
            turns += 1;
            let room = ROOM_LAST.get();
            room_low = room_low.min(room);
            room_zero += u64::from(room == 0);
        }
        if walled && stream_on {
            wall.push(TURN_LAST.get().min(u64::from(u32::MAX)) as u32);
            maint_wall.push(MAINT_LAST.get().min(u64::from(u32::MAX)) as u32);
            let own = TURN_LAST
                .get()
                .saturating_sub(MUX_LAST.get() + DISK_LAST.get());
            own_wall.push(own.min(u64::from(u32::MAX)) as u32);
        }
        rounds += 1;
        if rounds == 1 {
            round.pace.set(pace);
        }
        let at = round.now / ROUND_US;
        at_last = at;
        duty = DUTY_SEEN.get();
        if duty.0 && roll_due_at.is_none() {
            roll_due_at = Some(at);
        }
        let report = PUT_SEEN.with(|seen| *seen.borrow());
        let read = round.storage.with_suffix(|log| {
            let ends = [
                log.head(),
                log.reserved(),
                log.capacity(),
                log.bound(),
                log.durable(),
            ];
            let dues = (log.publication_due(margin), log.handoff_due(margin));
            (log.is_open(), ends, dues)
        });
        let (mut due, mut hand) = (false, false);
        if let Ok(Some((queued, bound))) = round.storage.with_suffix(|log| {
            log.backlog(|| None)
                .map(|queue| (queue.blocks, queue.limit))
        }) {
            backlog = (queued, backlog.1.max(queued), bound, backlog.3.min(queued));
        }
        if let Ok((open, [head, reserved, capacity, bound, durable], dues)) = read {
            if open && !is_open {
                (last_head, open_at, cap_last) = (head, at, capacity);
                journal[0] = head;
            }
            is_open = open;
            if open && head > last_head {
                blocks += head - last_head;
                sec_blocks += head - last_head;
                last_head = head;
            }
            if open {
                (due, hand) = dues;
                if capacity > cap_last {
                    if caps.len() < 64 {
                        caps.push((at, cap_last, capacity, head));
                    }
                    cap_last = capacity;
                }
                if due && due_from.is_none() {
                    due_from = Some(at);
                }
                if !due && let Some(from) = due_from.take() {
                    due_spans.push((at - from) as u32);
                    settled += 1;
                    if due_log.len() < 64 {
                        due_log.push((from, at, head));
                    }
                }
                journal[1..].copy_from_slice(&[head, reserved, capacity, bound, durable]);
            }
        }
        if rounds > limit {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let ready = !serving || is_open;
        let (mut idle, mut now_published) = (true, 0_usize);
        for (peer, (client, slots)) in round.clients.iter_mut().zip(going.iter_mut()).enumerate() {
            if one && peer > 0 {
                continue;
            }
            if !ready || client.state() != SessionState::Active {
                idle = false;
                continue;
            }
            for slot in slots.iter_mut() {
                if !slot.busy {
                    if slot.upload.is_some() {
                        let named = (pace_key(slot.key), 1);
                        let lived = (slot.object.as_slice(), ttl);
                        let _ = put_fast(client, &mut slot.upload, named, lived, round.now);
                        idle = false;
                        continue;
                    }
                    if started >= fills || at < slot.rest {
                        continue;
                    }
                    if let Some(key) = refill.pop_front() {
                        (slot.key, slot.busy, slot.begun) = (key, true, at);
                        refilled += 1;
                    } else {
                        (slot.key, slot.busy, slot.begun) = (started, true, at);
                        started += 1;
                    }
                    slot.object = pace_bytes(slot.key, size_of(slot.key));
                }
                idle = false;
                let named = (pace_key(slot.key), 1);
                let lived = (slot.object.as_slice(), ttl);
                let Some(outcome) = put_fast(client, &mut slot.upload, named, lived, round.now)
                else {
                    continue;
                };
                slot.busy = false;
                if outcome == UploadOutcome::Published {
                    if published > 0 {
                        let gap = at - last_pub;
                        if gap > gap_most {
                            (gap_most, gap_at) = (gap, at);
                        }
                        gaps += u64::from(gap > gap_floor);
                    }
                    if published == 0 {
                        (first_pub, base, base_blocks) = (at, report, blocks);
                        sec_at = at;
                        room_first = round.write_room;
                        serve_base = SERVE_SEEN.get().0;
                    }
                    published += 1;
                    sec_pub += 1;
                    kept.push(slot.key);
                    kept_at.push(at);
                    if tries.contains_key(&slot.key) {
                        reread.push_back((kept.len() - 1, at + after));
                    }
                    by_peer[peer.min(1)] += 1;
                    fill_spread.push((at - slot.begun) as u32);
                    now_published += 1;
                    bytes += size_of(slot.key) as u64;
                    (last_pub, seen) = (at, report);
                    fill_rounds += at - slot.begun;
                } else {
                    let name = match outcome {
                        UploadOutcome::Failed(status) => format!("{status:?}"),
                        other => format!("{other:?}"),
                    };
                    if first_bad.is_none() {
                        first_bad = Some((published, at, blocks, name.clone()));
                    }
                    sec_bad += 1;
                    first_refused.entry(name.clone()).or_insert((at, published));
                    *refused.entry(name).or_default() += 1;
                    slot.rest = at + again;
                }
            }
        }
        if hits_each > 0 && published > 64 {
            let starting = started < fills;
            for (client, flights) in round.clients.iter_mut().zip(hit_flights.iter_mut()) {
                if client.state() != SessionState::Active {
                    continue;
                }
                for (fetch, wanted) in flights.iter_mut() {
                    if wanted.is_none() {
                        if !starting {
                            continue;
                        }
                        let index = if after > 0 {
                            while after_next < kept.len()
                                && refilled_keys.contains(&kept[after_next])
                            {
                                after_next += 1;
                            }
                            if reread.front().is_some_and(|(_, due)| *due <= at) {
                                reread.pop_front().map_or(0, |(index, _)| index)
                            } else {
                                if after_next >= kept.len() || kept_at[after_next] + after > at {
                                    continue;
                                }
                                after_next += after_every;
                                after_delay.push((at - kept_at[after_next - after_every]) as u32);
                                after_next - after_every
                            }
                        } else if skew > 0 {
                            draw ^= draw << 13;
                            draw ^= draw >> 7;
                            draw ^= draw << 17;
                            let len = kept.len();
                            let share = (draw >> 11) as f64 / (1_u64 << 53) as f64;
                            let cubed =
                                ((len as f64 * share * share * share) as usize).min(len - 1);
                            let even = ((len as f64 * share) as usize).min(len - 1);
                            match skew {
                                1 => len - 1 - cubed,
                                2 => cubed,
                                _ if (draw >> 3) % 5 != 0 => even - even % 16,
                                _ => even,
                            }
                        } else {
                            hit_next += 1;
                            let back = (hit_next * 7919) % (kept.len().min(hits_over) as u64);
                            kept.len() - 1 - back as usize
                        };
                        *wanted = Some((kept[index], at, index));
                    }
                    let Some((key, begun, index)) = *wanted else {
                        continue;
                    };
                    let Some((ended, read)) = get(client, fetch, pace_key(key), round.now) else {
                        continue;
                    };
                    *wanted = None;
                    let bin = match kept.len() - 1 - index {
                        0..=63 => 0,
                        64..=127 => 1,
                        128..=255 => 2,
                        256..=511 => 3,
                        512..=1023 => 4,
                        _ => 5,
                    };
                    match ended {
                        Fetched::Complete => {
                            assert!(
                                read == pace_bytes(key, size_of(key)),
                                "the bytes of hit {key}"
                            );
                            hit_done += 1;
                            sec_hit += 1;
                            hit_age[0][bin] += 1;
                            if let Some(count) = tries.remove(&key) {
                                tried[(count as usize).min(8)] += 1;
                            }
                            hit_rounds.push((at - begun) as u32);
                        }
                        Fetched::Missing => {
                            hit_gone += 1;
                            sec_gone += 1;
                            hit_age[1][bin] += 1;
                            if refill_on && after > 0 {
                                *tries.entry(key).or_default() += 1;
                                refilled_keys.insert(key);
                                refill.push_back(key);
                            }
                        }
                        other => *hit_other.entry(format!("{other:?}")).or_default() += 1,
                    }
                }
                if flights.iter().any(|(_, wanted)| wanted.is_some()) {
                    idle = false;
                }
            }
        }
        if started < fills && published > 0 {
            if at.saturating_sub(first_pub) >= span_most {
                (fills, ended_by, end_quiet) = (started, "span", at - last_pub);
            } else if at.saturating_sub(last_pub) >= quiet {
                (fills, ended_by, end_quiet) = (started, "quiet", at - last_pub);
            }
        }
        if published > 0 {
            sec_due += u64::from(due);
            sec_hand += u64::from(hand);
            if at >= sec_at + bucket && secs.len() < 700 {
                let domain = round.storage.domain_report().expect("a live storage");
                if hits_each > 0 {
                    secs.push(format!(
                        "PHB at={at} done={sec_hit} gone={sec_gone} run_at={} run={} kept={}",
                        domain.longest_at, domain.longest_run, domain.kept_run
                    ));
                    (sec_hit, sec_gone) = (0, 0);
                }
                secs.push(format!(
                    "PSEC t={} at={at} published={sec_pub} refused={sec_bad} bytes_a_round={} blocks={sec_blocks} \
                     due={sec_due} handoff={sec_hand} head={} capacity={} roll_due={} roll_active={} members={} \
                     free={} longest={} retired={}",
                    secs.len(),
                    sec_pub * size as u64 / bucket,
                    journal[1],
                    journal[3],
                    duty.0,
                    duty.1,
                    domain.members,
                    domain.free_units,
                    domain.longest_run,
                    domain.retired_units
                ));
                (sec_at, sec_pub, sec_bad, sec_blocks, sec_due, sec_hand) = (at, 0, 0, 0, 0, 0);
                let seen: [u64; 24] = std::array::from_fn(crate::xt::read);
                let d = |at: usize| seen[at] - maint_prev[at];
                secs.push(format!(
                    "PMT at={at} calls={} rested={} evicted={} expired={} suffix_refused={} contended={} more_work={} \
                     stopped={} headroom_visited={} headroom_open={} reclaim_open={} held={} unpublished={} \
                     stale={} low={} free={} claimable={} in_flight_units={} retired={} retired_limit={} \
                     pending_mark={} placeable={} escrow={} in_flight={} backlog_last={} backlog_least={} \
                     backlog_most={} backlog_bound={}",
                    d(0),
                    d(1),
                    d(2),
                    d(3),
                    d(4),
                    d(5),
                    d(6),
                    d(7),
                    d(8),
                    d(9),
                    d(10),
                    d(11),
                    d(12),
                    d(13),
                    seen[14],
                    seen[15],
                    seen[16],
                    seen[17],
                    seen[18],
                    seen[19],
                    seen[20],
                    seen[21],
                    seen[22],
                    seen[23],
                    backlog.0,
                    backlog.3,
                    backlog.1,
                    backlog.2
                ));
                maint_prev = seen;
                backlog = (backlog.0, 0, backlog.2, u64::MAX);
            }
        }
        stream_on = ready && published > 0 && !idle;
        if stream_on {
            in_round[now_published.min(8)] += 1;
        }
        if idle && started >= fills && verify {
            if verify_from.is_none() {
                verify_at = kept.len().saturating_sub(verify_last as usize);
                verify_from = Some(verify_at);
                place = kept
                    .iter()
                    .enumerate()
                    .map(|(at, key)| (*key, at))
                    .collect();
            }
            for (client, (fetch, wanted)) in round.clients.iter_mut().zip(fetches.iter_mut()) {
                if client.state() != SessionState::Active {
                    continue;
                }
                if wanted.is_none() && verify_at < kept.len() {
                    *wanted = Some(kept[verify_at]);
                    verify_at += 1;
                }
                let Some(key) = *wanted else { continue };
                let Some((ended, read)) = get(client, fetch, pace_key(key), round.now) else {
                    continue;
                };
                *wanted = None;
                let bin = ((kept.len() - 1 - place[&key]) / 128).min(23);
                match ended {
                    Fetched::Complete => {
                        assert!(
                            read == pace_bytes(key, size_of(key)),
                            "the bytes of fill {key}"
                        );
                        present += 1;
                        read_age[0][bin] += 1;
                    }
                    Fetched::Missing => {
                        gone += 1;
                        read_age[1][bin] += 1;
                    }
                    other => panic!("a GET of fill {key} ended {other:?}"),
                }
            }
            let rests = fetches.iter().all(|(_, wanted)| wanted.is_none());
            if rests && verify_at == kept.len() {
                round.stop.store(true, Ordering::Relaxed);
            }
        } else if idle && started >= fills {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(volume_bytes));
    let exit = pace_tenure(device, &plan, volume_bytes, &volume, script, serving);
    let span = last_pub.saturating_sub(first_pub).max(1);
    if verify {
        println!(
            "PREAD present={present} gone={gone} of={}",
            kept.len() - verify_from.unwrap_or(0)
        );
        println!("PAGE present={:?} gone={:?}", read_age[0], read_age[1]);
    }
    println!(
        "PSTOP ended_by={ended_by} at_end={at_last} gap_most={gap_most} gap_at={gap_at} gaps={gaps} end_quiet={} \
         first_refused={first_refused:?} refused_bytes={} roll_due_at={roll_due_at:?} roll_due={} roll_active={} \
         capture_refused={} capture_abandoned={}",
        end_quiet,
        refused.values().sum::<u64>() * size as u64,
        duty.0,
        duty.1,
        duty.2,
        duty.3
    );
    println!(
        "PJRN start={} head={} reserved={} capacity={} bound={} durable={} settled={settled} due_spans=[{}]",
        journal[0],
        journal[1],
        journal[2],
        journal[3],
        journal[4],
        journal[5],
        spread(&due_spans)
    );
    for (at, from, to, head) in &caps {
        println!(
            "PCAP at={at} since_first_pub={} from={from} to={to} head={head}",
            at.saturating_sub(first_pub)
        );
    }
    for (from, to, head) in &due_log {
        println!(
            "PDUE from={from} to={to} rounds={} since_first_pub={} head={head}",
            to - from,
            from.saturating_sub(first_pub)
        );
    }
    for line in &secs {
        println!("{line}");
    }
    println!(
        "PMAINT minimum={} work={}",
        MAINTAIN_SEEN.get().0,
        MAINTAIN_SEEN.get().1
    );
    let gap_bound = knob("PC_EXPECT_GAP_MAX", u64::MAX);
    assert!(
        gap_most <= gap_bound,
        "the fills stopped for {gap_most} rounds at round {gap_at}, where {gap_bound} at the most are expected"
    );
    let storage_bound = knob("PC_EXPECT_STORAGE_MAX", u64::MAX);
    let pressed = refused.get("StoragePressure").copied().unwrap_or(0);
    assert!(
        pressed <= storage_bound,
        "{pressed} PUTs were refused StoragePressure beside {published} published, where {storage_bound} at the \
         most are expected"
    );
    let quiet_bound = knob("PC_EXPECT_END_QUIET_MAX", u64::MAX);
    assert!(
        end_quiet <= quiet_bound,
        "no fill was published in the last {end_quiet} rounds of the stream ({ended_by}), where {quiet_bound} at \
         the most are expected"
    );
    let moved = published.saturating_sub(1) * size as u64;
    println!(
        "PSUM size={size} each={each} started={started} published={published} refused={refused:?} exit={exit:?} \
         rounds={rounds} open_at={open_at} first_pub={first_pub} last_pub={last_pub} span={span} bytes={bytes} \
         bytes_a_round={} mb_s={} fills_s={} rounds_a_fill={} blocks={blocks} blocks_span={} first_bad={first_bad:?} \
         room_first={room_first} room_low={room_low} room_zero={room_zero} in_round={in_round:?} \
         by_peer={by_peer:?} fill_rounds=[{}] retire_waits={} dropped_replies={} reply_high={} reply_cap={}",
        moved / span,
        moved * 10_000 / span / 1_000_000,
        published.saturating_sub(1) * 10_000 / span,
        fill_rounds.checked_div(published).unwrap_or(0),
        blocks - base_blocks,
        spread(&fill_spread),
        RETIRE_WAITS.get(),
        SERVE_SEEN.get().0 - serve_base,
        SERVE_SEEN.get().1,
        SERVE_SEEN.get().2
    );
    if turns > 0 && moved > 0 {
        let own = turn_sum.saturating_sub(mux_sum + disk_sum);
        println!(
            "PTIME turns={turns} turn_ns={turn_sum} mux_ns={mux_sum} disk_ns={disk_sum} own_ns={own} moved={moved} \
             turn_ps_a_byte={} own_ps_a_byte={} turn_mean_ns={} own_mean_ns={}",
            turn_sum.saturating_mul(1000) / moved,
            own.saturating_mul(1000) / moved,
            turn_sum / turns,
            own / turns
        );
    }
    if let (Some(base), Some(seen)) = (base, seen) {
        let fills = (seen.published - base.published).max(1);
        println!(
            "PPUT live_peak={} begun={} refused_live={} refused_global={} refused_peer={} refused_fill_slots={} \
             reserve_refused={} published={} write_commands={} command_waits={} receive_waits={} order_waits={} \
             place_waits={} run_waits={} prepare_us_a_fill={} ready_us_a_fill={} published_us_a_fill={} \
             refused_lane={} refused_other={} reserve_payload={} reserve_retired={} reserve_clean={} \
             failed_receive={} failed_publish={} failed_timed_out={} failed_other={}",
            seen.live_peak,
            seen.begun - base.begun,
            seen.refused_live - base.refused_live,
            seen.refused_global_cap - base.refused_global_cap,
            seen.refused_peer_share - base.refused_peer_share,
            seen.refused_fill_slots - base.refused_fill_slots,
            seen.reserve_refused - base.reserve_refused,
            seen.published - base.published,
            seen.write_commands - base.write_commands,
            seen.command_waits - base.command_waits,
            seen.receive_waits - base.receive_waits,
            seen.order_waits - base.order_waits,
            seen.place_waits - base.place_waits,
            seen.run_waits - base.run_waits,
            (seen.begin_to_prepare_us - base.begin_to_prepare_us) / fills,
            (seen.begin_to_ready_us - base.begin_to_ready_us) / fills,
            (seen.ready_to_published_us - base.ready_to_published_us) / fills,
            seen.refused_lane_guard - base.refused_lane_guard,
            seen.refused_other - base.refused_other,
            seen.reserve_refused_payload - base.reserve_refused_payload,
            seen.reserve_refused_retired - base.reserve_refused_retired,
            seen.reserve_refused_clean_reserve - base.reserve_refused_clean_reserve,
            seen.failed_receive - base.failed_receive,
            seen.failed_publish - base.failed_publish,
            seen.failed_timed_out - base.failed_timed_out,
            seen.failed_other - base.failed_other
        );
    }
    if walled {
        println!("PWALL {}", spread(&wall));
        println!("POWN {}", spread(&own_wall));
        println!("PMWALL {}", spread(&maint_wall));
    }
    if hits_each > 0 {
        println!(
            "PHIT each={hits_each} done={hit_done} gone={hit_gone} other={hit_other:?} rounds=[{}]",
            spread(&hit_rounds)
        );
        println!("PHAGE done={:?} gone={:?}", hit_age[0], hit_age[1]);
        if refill_on {
            println!(
                "PREFILL refilled={refilled} keys={} hit_behind_refills={tried:?} open={} most={} queued={}",
                refilled_keys.len(),
                tries.len(),
                tries.values().max().copied().unwrap_or(0),
                refill.len() + reread.len()
            );
        }
        if after > 0 {
            println!(
                "PAFTER after={after} every={after_every} asked={} delay=[{}]",
                after_delay.len(),
                spread(&after_delay)
            );
        }
        let gone_most = knob("PC_EXPECT_GONE_MAX", u64::MAX);
        assert!(
            hit_gone <= gone_most,
            "{hit_gone} GETs of the 256 newest published keys found their key gone beside {hit_done} that hit, \
             where {gone_most} at the most are expected"
        );
    }
    let dropped = SERVE_SEEN.get().0 - serve_base;
    let most = knob("PC_EXPECT_DROPS_MAX", u64::MAX);
    assert!(
        dropped <= most,
        "the owner dropped {dropped} replies at a full ring of {} entries, where {most} at the most are expected",
        SERVE_SEEN.get().2
    );
}
