//! The owner restarts warm repeatedly on the same volume.

use super::*;
use crate::failover::records::MAX_CHAIN;

const KEYS: u32 = 12;
const LIFE_MS: u32 = 3_600_000;
const START_ROUNDS: u64 = 40_000;
const ASK_AGAIN: u64 = 2_000;

fn object(index: u32) -> Vec<u8> {
    let mut bytes = vec![0x5A_u8; 1024];
    bytes[..4].copy_from_slice(&index.to_le_bytes());
    bytes
}

fn lab_plan() -> (Config, Plan) {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    (config, plan)
}

fn chain(volume: &Volume) -> usize {
    volume.shard().ancestry.as_slice().len()
}

fn marks(volume: &Volume) -> (Option<u64>, Option<u64>) {
    let record = volume.shard();
    let last = record.ancestry.as_slice().last();
    (
        record.checkpoint.map(|named| named.session),
        last.map(|suffix| suffix.session),
    )
}

fn log_rests(round: &Round<'_, '_>) -> bool {
    let log = round
        .storage
        .with_suffix(|log| (log.idle(), log.head(), log.durable()));
    matches!(log, Ok((true, head, durable)) if head == durable)
}

fn power_cut(round: &mut Round<'_, '_>, volume: &Volume) -> Volume {
    round.control.cut(7);
    round.stop.store(true, Ordering::Relaxed);
    volume.copied()
}

fn served_once(config: &Config, plan: &Plan) -> Volume {
    let volume = Volume::fresh(plan, config.volume_bytes);
    let (mut upload, mut next, mut cut) = (None, 0_u32, None::<Volume>);
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if cut.is_some() {
            return;
        }
        assert!(rounds < CEILING_ROUNDS, "the fresh tenure took its PUTs");
        if !opened(&volume) {
            return;
        }
        if next < KEYS {
            let bytes = object(next);
            let key = (turning_key(next), 0);
            let client = &mut round.clients[0];
            let sent = put_for(
                client,
                &mut upload,
                key,
                (bytes.as_slice(), LIFE_MS),
                round.now,
            );
            match sent.0 {
                None => {}
                Some(UploadOutcome::Published) => next += 1,
                Some(other) => panic!("the PUT of key {next} ended {other:?}"),
            }
        } else if journal_at_rest(round) {
            cut = Some(power_cut(round, &volume));
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (_, warm) = tenure(plan, config.volume_bytes, fresh, (1, true), script);
    assert!(!warm, "a fresh tenure carries no warm source");
    cut.expect("the fresh tenure was cut with its journal at rest")
}

#[derive(Debug, Clone, Copy, Default)]
struct Asked {
    get: Option<u32>,
    put: Option<u32>,
    purge: Option<u32>,
}

#[derive(Debug, Default)]
struct Seen {
    named_at: Option<u64>,
    got: Option<(Fetched, Vec<u8>, u64)>,
    put: Option<(UploadOutcome, u64)>,
    purged_at: Option<u64>,
}

fn restarted(config: &Config, plan: &Plan, volume: &mut Volume, asked: Asked) -> Seen {
    let found = marks(volume);
    let mut seen = Seen::default();
    let (mut fetch, mut upload, mut sent_at) = (None, None, None::<u64>);
    let (mut rounds, mut joined, mut cut) = (0_u64, false, None::<Volume>);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if cut.is_some() {
            return;
        }
        assert!(rounds < START_ROUNDS, "the restart ran on: {seen:?}");
        let now = marks(volume);
        joined |= now != found;
        if seen.named_at.is_none() && now.0 != found.0 {
            seen.named_at = Some(rounds);
        }
        let client = &mut round.clients[0];
        if let (Some(key), None) = (asked.get, &seen.got) {
            let answer = get(client, &mut fetch, turning_key(key), round.now);
            seen.got = answer.map(|(outcome, bytes)| (outcome, bytes, rounds));
            return;
        }
        if let (Some(key), None) = (asked.put, &seen.put) {
            let bytes = object(key);
            let key = (turning_key(key), 0);
            let sent = put_for(
                client,
                &mut upload,
                key,
                (bytes.as_slice(), LIFE_MS),
                round.now,
            );
            seen.put = sent.0.map(|outcome| (outcome, rounds));
            return;
        }
        if let (Some(key), None) = (asked.purge, seen.purged_at) {
            let key = turning_key(key);
            let due = sent_at.is_none_or(|at| rounds >= at + ASK_AGAIN);
            if due && client.invalidate(key, 0, 0).is_ok() {
                sent_at = Some(rounds);
            }
            while let Some(done) = client.take_invalidated() {
                if done.key == key {
                    seen.purged_at = Some(rounds);
                }
            }
            if seen.purged_at.is_none() {
                return;
            }
        }
        if joined && (asked.purge.is_some() || log_rests(round)) {
            cut = Some(power_cut(round, volume));
        }
    };
    let restart = (Role::Restart, &*volume);
    let (_, warm) = tenure(plan, config.volume_bytes, restart, (1, true), script);
    assert!(warm, "a restart carries a warm source");
    *volume = cut.expect("the restart ended at its power cut");
    seen
}

fn read_back(config: &Config, plan: &Plan, volume: &Volume) -> Vec<(Fetched, Vec<u8>)> {
    let (mut fetch, mut read, mut rounds) = (None, Vec::new(), 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        assert!(
            rounds < START_ROUNDS,
            "the last tenure read {} keys",
            read.len()
        );
        if read.len() == KEYS as usize {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let key = turning_key(read.len() as u32);
        if let Some(answer) = get(&mut round.clients[0], &mut fetch, key, round.now) {
            read.push(answer);
        }
    };
    let restart = (Role::Restart, volume);
    let (_, warm) = tenure(plan, config.volume_bytes, restart, (1, true), script);
    assert!(warm, "the last tenure carries a warm source");
    read
}

fn answers(read: &[(Fetched, Vec<u8>)], hidden: &[u32]) {
    for (key, (outcome, bytes)) in (0..KEYS).zip(read) {
        match (hidden.contains(&key), outcome) {
            (true, Fetched::Missing) => {}
            (false, Fetched::Complete) => assert_eq!(*bytes, object(key), "key {key}"),
            (_, other) => panic!("the GET of key {key} ended {other:?}"),
        }
    }
}

#[test]
fn nine_restarts_that_each_end_behind_an_acknowledged_invalidate_keep_each_key_hidden_past_two_full_chains()
 {
    let (config, plan) = lab_plan();
    let mut volume = served_once(&config, &plan);
    let mut chains = vec![chain(&volume)];
    let mut named = Vec::new();
    for key in 0..9 {
        let asked = Asked {
            purge: Some(key),
            ..Asked::default()
        };
        let seen = restarted(&config, &plan, &mut volume, asked);
        assert!(seen.purged_at.is_some(), "restart {key}: {seen:?}");
        named.push(seen.named_at.is_some());
        chains.push(chain(&volume));
    }
    let full: Vec<bool> = chains[..9].iter().map(|&held| held == MAX_CHAIN).collect();
    let next: Vec<usize> = (chains[..9].iter())
        .map(|&held| if held == MAX_CHAIN { 1 } else { held + 1 })
        .collect();
    assert_eq!(
        (&chains[1..], &named),
        (next.as_slice(), &full),
        "a restart adds its suffix to the record's chain, and behind a chain of {MAX_CHAIN} it names a checkpoint \
         that leaves its own suffix alone: the chains read {chains:?}"
    );
    assert!(
        full.iter().filter(|&&full| full).count() >= 2,
        "premise: the loop meets a full chain twice: {chains:?}"
    );
    let hidden: Vec<u32> = (0..9).collect();
    answers(&read_back(&config, &plan, &volume), &hidden);
}

#[test]
fn a_start_behind_a_full_chain_answers_a_hit_ahead_of_its_checkpoint_and_an_invalidate_only_behind_it()
 {
    let (config, plan) = lab_plan();
    let mut volume = served_once(&config, &plan);
    while chain(&volume) < MAX_CHAIN {
        let seen = restarted(&config, &plan, &mut volume, Asked::default());
        assert_eq!(
            seen.named_at, None,
            "a start that adds its suffix to the chain names no checkpoint"
        );
    }
    let asked = Asked {
        get: Some(10),
        put: Some(KEYS),
        purge: Some(11),
    };
    let seen = restarted(&config, &plan, &mut volume, asked);
    let named_at = seen
        .named_at
        .expect("a start behind a full chain names a checkpoint");
    let (outcome, bytes, got_at) = seen.got.expect("the GET ended");
    assert!(
        matches!(outcome, Fetched::Complete) && bytes == object(10),
        "the hit: {outcome:?}"
    );
    let (put, put_at) = seen.put.expect("the PUT ended");
    let purged_at = seen.purged_at.expect("the INVALIDATE was acknowledged");
    assert!(
        matches!(put, UploadOutcome::Failed(_)),
        "a PUT ahead of the checkpoint is refused: {put:?}"
    );
    assert!(
        got_at < named_at && put_at < named_at && named_at <= purged_at,
        "the hit at round {got_at} and the refused PUT at round {put_at} stand ahead of the checkpoint at round \
         {named_at}, and the INVALIDATE's acknowledgment at round {purged_at} behind it"
    );
    assert_eq!(
        chain(&volume),
        1,
        "the checkpoint leaves the start's own suffix"
    );
    answers(&read_back(&config, &plan, &volume), &[11]);
}
