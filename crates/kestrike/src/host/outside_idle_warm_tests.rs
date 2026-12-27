//! The owner restarts warm on a churned volume and remains idle.

use super::*;

const PAYLOAD: u64 = 8192;
const KEYS: u32 = 16384;
const TENURES: usize = 14;
const LARGE: u32 = KEYS - 1;
const FILLERS: std::ops::Range<u32> = 1_000_000..1_000_015;
const PROBE: u32 = 2_000_000;
const LATE: u32 = 3_000_000;
const LIFE_MS: u32 = 3_600_000;
const SETTLE: u64 = 8_000;
const QUIET: u64 = 4_000;
const LARGE_UNITS: u64 = 63;
const FILLER_UNITS: u64 = 20;

fn object_of(index: u32) -> Vec<u8> {
    let len = match index {
        LARGE | LATE => LARGEST,
        index if FILLERS.contains(&index) => (FILLER_UNITS as usize - 1) * IO_UNIT - 64,
        _ => 1024,
    };
    let mut bytes = vec![0x5A_u8; len];
    bytes[..4].copy_from_slice(&index.to_le_bytes());
    bytes
}

#[derive(Debug, Clone, Copy, Default)]
struct Snap {
    members: usize,
    free: u64,
    low: u64,
    longest: u64,
    kept: u64,
    evicted: u64,
    units: u64,
    head: u64,
}

fn snap(round: &Round<'_, '_>) -> Snap {
    let domain = round.storage.domain_report().expect("a live storage");
    let totals = round.storage.maintain_totals();
    let head = round.storage.with_suffix(|log| log.head());
    Snap {
        members: domain.members,
        free: domain.free_units,
        low: domain.low_units,
        longest: domain.longest_run,
        kept: domain.kept_run,
        evicted: totals.evicted,
        units: totals.evicted_units,
        head: head.expect("the suffix log reads"),
    }
}

fn rested(round: &Round<'_, '_>) -> bool {
    let log = round
        .storage
        .with_suffix(|log| (log.idle(), log.head(), log.durable()));
    matches!(log, Ok((true, head, durable)) if head == durable)
}

fn beyond_one_unit(snap: &Snap) -> Option<u64> {
    PAYLOAD
        .checked_sub(snap.free)?
        .checked_sub(snap.members as u64)
}

fn pool() -> (Config, Plan) {
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: u64::from(KEYS),
        volume_bytes,
        ..configured()
    };
    let prefix = planned(&sized(1 << 30))
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + PAYLOAD) * IO_UNIT as u64);
    let plan = planned(&config).expect("the sizing plans");
    (config, plan)
}

fn built(seed: u64, fillers: bool) -> (Config, Plan, Volume, Snap) {
    let (config, plan) = pool();
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let mut stream = SplitMix64::new(seed);
    let mut scripted: std::collections::VecDeque<u32> = std::iter::once(LARGE)
        .chain(FILLERS.filter(|_| fillers))
        .collect();
    let mut stopped = Snap::default();
    for turn in 0..TENURES {
        let last = turn + 1 == TENURES;
        let named = volume.shard().checkpoint.map(|named| named.session);
        let (mut rounds, mut open, mut refused, mut rest) = (0_u64, false, 0_u32, 0_u32);
        let (mut fetch, mut upload, mut cut) = (None, None, None::<Volume>);
        let (mut reading, mut putting) = (None::<u32>, None::<(u32, Vec<u8>)>);
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            if !open && rounds % 50 == 0 {
                let record = volume.shard();
                let own = record.checkpoint.map(|named| named.session);
                open = own.is_some() && own != named && !record.ancestry.as_slice().is_empty();
            }
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            if !open || cut.is_some() {
                return;
            }
            if refused == 2 {
                if journal_at_rest(round) {
                    stopped = snap(round);
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            if rest > 0 {
                rest -= 1;
                return;
            }
            let client = &mut round.clients[0];
            if let Some((index, bytes)) = putting.as_ref() {
                let (index, key) = (*index, (turning_key(*index), 0));
                let sent = put_for(
                    client,
                    &mut upload,
                    key,
                    (bytes.as_slice(), LIFE_MS),
                    round.now,
                );
                match sent.0 {
                    None => {}
                    Some(UploadOutcome::Failed(Status::ObjectPressure)) => {
                        (refused, rest) = (refused + 1, 600);
                    }
                    Some(UploadOutcome::Published) => (refused, putting) = (0, None),
                    Some(other) => panic!("a PUT of key {index} in tenure {turn} ended {other:?}"),
                }
                return;
            }
            if last
                && reading.is_none()
                && let Some(index) = scripted.pop_front()
            {
                putting = Some((index, object_of(index)));
                return;
            }
            let index = *reading.get_or_insert_with(|| drawn_key(&mut stream, KEYS));
            match get(client, &mut fetch, turning_key(index), round.now) {
                None => return,
                Some((Fetched::Complete, _)) => {}
                Some((Fetched::Missing, _)) => putting = Some((index, object_of(index))),
                Some((other, _)) => panic!("a GET of tenure {turn} ended {other:?}"),
            }
            reading = None;
        };
        let role = if turn == 0 {
            Role::Fresh
        } else {
            Role::Restart
        };
        let (_exit, _warm) = tenure(
            &plan,
            config.volume_bytes,
            (role, &volume),
            (1, true),
            script,
        );
        volume = cut.expect("the tenure ended at its journal's bound");
    }
    assert!(
        scripted.is_empty(),
        "premise: the last tenure published each scripted PUT"
    );
    (config, plan, volume, stopped)
}

struct Idle {
    first: Snap,
    end: Snap,
    probe: Option<UploadOutcome>,
}

fn idle_tenure(config: &Config, plan: &Plan, volume: &mut Volume, probes: bool) -> Idle {
    let (mut rounds, mut seen, mut quiet) = (0_u64, 0_u64, 0_u64);
    let (mut first, mut end, mut cut) = (None::<Snap>, None::<Snap>, None::<Volume>);
    let (mut upload, mut probe) = (None, None::<UploadOutcome>);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if cut.is_some() {
            return;
        }
        let now = snap(round);
        first.get_or_insert(now);
        let flight = round
            .storage
            .domain_report()
            .expect("a live storage")
            .in_flight_units;
        quiet = if now.evicted == seen && flight == 0 {
            quiet + 1
        } else {
            0
        };
        seen = now.evicted;
        if rounds == CEILING_ROUNDS {
            round.stop.store(true, Ordering::Relaxed);
        }
        if rounds < SETTLE || (quiet < QUIET && upload.is_none()) {
            return;
        }
        if probes && probe.is_none() {
            let bytes = object_of(PROBE);
            let key = (turning_key(PROBE), 0);
            let client = &mut round.clients[0];
            probe = put_for(
                client,
                &mut upload,
                key,
                (bytes.as_slice(), LIFE_MS),
                round.now,
            )
            .0;
            return;
        }
        if rested(round) {
            end = Some(snap(round));
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let (_exit, warm) = tenure(
        plan,
        config.volume_bytes,
        (Role::Restart, &*volume),
        (1, true),
        script,
    );
    assert!(
        warm,
        "premise: the restart carries a warm source into its bring-up"
    );
    *volume = cut.expect("the idle tenure came to rest");
    Idle {
        first: first.expect("the tenure ran a round"),
        end: end.expect("the idle tenure came to rest"),
        probe,
    }
}

fn answered(config: &Config, plan: &Plan, volume: &Volume) -> (u64, u64) {
    let (mut rounds, mut index, mut own, mut other) = (0_u64, 0_u32, 0_u64, 0_u64);
    let mut fetch = None;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if rounds < 3_000 {
            return;
        }
        if index == KEYS || rounds == 2 * CEILING_ROUNDS {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let client = &mut round.clients[0];
        match get(client, &mut fetch, turning_key(index), round.now) {
            None => return,
            Some((Fetched::Complete, bytes)) if bytes == object_of(index) => own += 1,
            Some((Fetched::Missing, _)) => {}
            Some(_) => other += 1,
        }
        index += 1;
    };
    let (_exit, warm) = tenure(
        plan,
        config.volume_bytes,
        (Role::Restart, volume),
        (1, true),
        script,
    );
    assert!(
        warm && index == KEYS,
        "premise: a warm tenure answered a GET of each of {KEYS} keys"
    );
    (own, other)
}

#[test]
fn an_idle_warm_tenure_whose_free_run_covers_its_largest_resident_evicts_nothing_and_serves_each_key()
 {
    let (config, plan, mut volume, _) = built(14, false);
    let mut seen = Vec::new();
    let mut members = 0;
    for _ in 0..3 {
        let idle = idle_tenure(&config, &plan, &mut volume, false);
        let first = idle.first;
        seen.push((
            beyond_one_unit(&first),
            first.longest >= LARGE_UNITS,
            idle.end.evicted,
        ));
        members = idle.end.members as u64;
    }
    assert_eq!(
        seen,
        vec![(Some(LARGE_UNITS - 1), true, 0); 3],
        "at each load the residents take {} units beyond one each, which the object of {LARGE_UNITS} units \
         alone accounts for, the longest free run covers that object, and the idle tenure evicts nothing",
        LARGE_UNITS - 1
    );
    assert_eq!(
        answered(&config, &plan, &volume),
        (members, 0),
        "each of the {members} residents answers its own bytes behind three idle restarts"
    );
}

#[test]
fn an_idle_warm_tenure_evicts_no_more_units_than_the_run_its_load_keeps_and_takes_a_put() {
    for seed in [14, 15] {
        let (config, plan, mut volume, stopped) = built(seed, true);
        let bound = delta_blocks(&plan.layout());
        let idle = idle_tenure(&config, &plan, &mut volume, true);
        let first = idle.first;
        let scripted = LARGE_UNITS - 1 + FILLERS.len() as u64 * (FILLER_UNITS - 1);
        assert_eq!(
            (
                beyond_one_unit(&first),
                stopped.kept <= 1,
                stopped.free >= stopped.low,
                first.longest < LARGE_UNITS
            ),
            (Some(scripted), true, true, true),
            "premise: the load's residents take {scripted} units beyond one each, which the object of \
         {LARGE_UNITS} units and the {} of {FILLER_UNITS} account for; the stopped tenure kept a run of at most one \
         unit with its free units at the low-unit mark; and the load finds a longest free run of {} units",
            FILLERS.len(),
            first.longest
        );
        let blocks = idle
            .end
            .head
            .checked_sub(stopped.head)
            .expect("the suffix log's head only rises");
        assert_eq!(
            (idle.end.units <= LARGE_UNITS, blocks < bound, idle.probe),
            (true, true, Some(UploadOutcome::Published)),
            "seed {seed}: with no request the tenure behind the load evicted {} of {} residents, {} units, where its largest \
         resident takes {LARGE_UNITS}, and wrote {blocks} of its journal's {bound} blocks ahead of a PUT of one unit",
            idle.end.evicted,
            first.members,
            idle.end.units
        );
    }
}

struct Tried {
    outcome: UploadOutcome,
    /// Residents evicted from the PUT to the rest behind it.
    evicted: u64,
}

fn put_at_rest(config: &Config, plan: &Plan, volume: &Volume, puts: &[u32]) -> (Vec<Tried>, Snap) {
    let (mut rounds, mut seen, mut quiet, mut from) = (0_u64, 0_u64, 0_u64, 0_u64);
    let (mut upload, mut answered) = (None, None::<UploadOutcome>);
    let (mut tried, mut end) = (Vec::new(), None::<Snap>);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let now = snap(round);
        let flight = round
            .storage
            .domain_report()
            .expect("a live storage")
            .in_flight_units;
        quiet = if now.evicted == seen && flight == 0 {
            quiet + 1
        } else {
            0
        };
        seen = now.evicted;
        if rounds == CEILING_ROUNDS {
            round.stop.store(true, Ordering::Relaxed);
        }
        if upload.is_none() && (rounds < SETTLE || quiet < QUIET) {
            return;
        }
        if let Some(outcome) = answered.take() {
            let evicted = now.evicted - from;
            tried.push(Tried { outcome, evicted });
        }
        let Some(&index) = puts.get(tried.len()) else {
            end = Some(now);
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        if upload.is_none() {
            from = now.evicted;
        }
        let bytes = object_of(index);
        answered = put_for(
            &mut round.clients[0],
            &mut upload,
            (turning_key(index), 0),
            (bytes.as_slice(), LIFE_MS),
            round.now,
        )
        .0;
        if answered.is_some() {
            quiet = 0;
        }
    };
    let (_exit, warm) = tenure(
        plan,
        config.volume_bytes,
        (Role::Restart, volume),
        (1, true),
        script,
    );
    assert!(warm, "premise: the restart is warm");
    (tried, end.expect("the tenure came to rest behind each PUT"))
}

#[test]
fn a_large_put_refused_behind_an_idle_warm_load_costs_at_most_its_units_in_residents_at_each_try_and_a_small_put_publishes()
 {
    for seed in [14, 15] {
        let (config, plan, volume, stopped) = built(seed, true);
        let bound = delta_blocks(&plan.layout());
        let (tried, end) = put_at_rest(&config, &plan, &volume, &[LATE, LATE, LATE, PROBE]);
        let seen: Vec<_> = (tried.iter())
            .map(|tried| (tried.outcome, tried.evicted <= LARGE_UNITS))
            .collect();
        let refused = (UploadOutcome::Failed(Status::StoragePressure), true);
        let evicted: Vec<_> = tried.iter().map(|tried| tried.evicted).collect();
        assert_eq!(
            seen,
            [refused, refused, refused, (UploadOutcome::Published, true)],
            "seed {seed}: each PUT of {LARGE_UNITS} units over a longest free run of 16 is refused and costs at \
             most {LARGE_UNITS} residents, and the PUT of one unit behind them publishes: {evicted:?}"
        );
        let blocks = end.head - stopped.head;
        assert!(
            blocks < bound,
            "seed {seed}: the three refusals leave the journal short of its {bound} blocks: {blocks}"
        );
    }
}
