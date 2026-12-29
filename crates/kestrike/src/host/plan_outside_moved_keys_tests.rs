//! A key's object stands at one owner of the plan while the service places the key at another, which acknowledges
//! the purge of the object's version. The first owner restarts behind a power cut, and the service places the key
//! there again.

use std::sync::atomic::Ordering;

use super::{
    CEILING_ROUNDS, Fetched, Round, UploadOutcome, Volume, get, journal_at_rest, lab, object_key,
    opened, planned, put_for, six_keys, tenure, turning_key,
};
use crate::host::Exit;
use crate::host::recover::Role;

const LIFE_MS: u32 = 7_200_000;

/// What the service asks of an owner in one tenure behind its open: a put of version 1, a purge of version 1.
struct Asked {
    put: bool,
    purge: bool,
}

/// A first tenure of an owner on a volume of its own under `asked`, ended by a power cut with its journal at rest.
fn first_tenure(asked: &Asked, object: &[u8]) -> Volume {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let key = object_key(1);
    let (mut upload, mut put, mut sent, mut purged) = (None, None, None, false);
    let (mut rounds, mut waited, mut cut) = (0_u64, 0_u32, None::<Volume>);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        assert!(
            rounds < 2 * CEILING_ROUNDS,
            "the tenure takes the service's requests"
        );
        if cut.is_some() || !opened(&volume) {
            return;
        }
        let now = round.now;
        if asked.put && put.is_none() {
            let client = &mut round.clients[0];
            (put, _) = put_for(client, &mut upload, (key, 1), (object, LIFE_MS), now);
            return;
        }
        if asked.purge && !purged {
            let client = &mut round.clients[0];
            while let Some(answer) = client.take_invalidated() {
                purged |= (answer.key, answer.high) == (key, 1);
            }
            if sent.is_none_or(|sent| rounds >= sent + 2_000) && !purged {
                sent = client.invalidate(key, 1, 1).is_ok().then_some(rounds);
            }
            return;
        }
        waited += 1;
        if journal_at_rest(round) || waited == 1_000 {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    tenure(
        &plan,
        config.volume_bytes,
        (Role::Fresh, &volume),
        (1, true),
        script,
    );
    assert_eq!(put.is_some(), asked.put);
    assert!(put.is_none_or(|put| put == UploadOutcome::Published));
    assert_eq!(purged, asked.purge, "the owner acknowledges the purge");
    cut.expect("the power was cut")
}

/// What the first owner answers for the key behind its warm restart.
fn returned(volume: &Volume) -> (Fetched, Vec<u8>) {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let (mut fetch, mut fetched) = (None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        if fetched.is_none() {
            fetched = get(&mut round.clients[0], &mut fetch, object_key(1), round.now);
        }
        if fetched.is_some() {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let held = (Role::Restart, volume);
    let (exit, warm) = tenure(&plan, config.volume_bytes, held, (1, true), script);
    assert_eq!((exit, warm), (Exit::Stopped, true), "the restart is warm");
    fetched.expect("the GET ended")
}

/// The answer of the owner before the change, where the purge was acknowledged at the owner behind it and, with
/// `both`, at the owner before it.
fn behind_a_restart(both: bool) -> (Fetched, Vec<u8>) {
    let object = vec![0x01_u8; 8192];
    let before = first_tenure(
        &Asked {
            put: true,
            purge: both,
        },
        &object,
    );
    first_tenure(
        &Asked {
            put: false,
            purge: true,
        },
        &object,
    );
    returned(&before)
}

#[test]
fn outside_a_restart_of_the_owner_before_answers_no_version_purged_at_the_owner_behind() {
    let (ended, bytes) = behind_a_restart(false);
    assert_eq!(
        (ended, bytes.len()),
        (Fetched::Missing, 0),
        "version 1 was purged at the owner that holds the key"
    );
}

#[test]
fn outside_a_restart_of_the_owner_before_answers_no_version_purged_at_both() {
    assert_eq!(behind_a_restart(true), (Fetched::Missing, Vec::new()));
}

/// The PUTs of new keys that an owner of the lab's plan publishes in two seconds behind its journal's open, from two
/// clients that keep each of their places busy, over a device that answers once every `pace` rounds. Returns the
/// published, the refused, the microseconds and the blocks.
fn filled(pace: u64, body: usize) -> (u64, u64, u64, u64) {
    let (config, plan) = lab();
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let each = plan.owner.put.peer_puts as usize;
    let object = vec![0x5A_u8; body];
    let mut uploads = vec![vec![None; each]; 2];
    let mut named = vec![vec![0_u32; each]; 2];
    let (mut next, mut published, mut refused) = (0_u32, 0_u64, 0_u64);
    let (mut began, mut ended, mut blocks) = (None::<(u64, u64)>, 0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        let head = (round.storage).with_suffix(|log| log.is_open().then(|| log.head()));
        let Ok(Some(head)) = head else { return };
        round.pace.set(pace);
        let (from, first) = *began.get_or_insert((round.now, head));
        (ended, blocks) = (round.now - from, head - first);
        if ended >= 2_000_000 {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (place, upload) in uploads[peer].iter_mut().enumerate() {
                if upload.is_none() {
                    next += 1;
                    named[peer][place] = next;
                }
                let key = (turning_key(named[peer][place]), 1);
                match put_for(client, upload, key, (&object, LIFE_MS), round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => published += 1,
                    Some(_) => refused += 1,
                }
            }
        }
    };
    tenure(
        &plan,
        config.volume_bytes,
        (Role::Fresh, &volume),
        (2, true),
        script,
    );
    (published, refused, ended, blocks)
}

#[test]
fn outside_rows_of_the_fill_rate() {
    let (config, plan) = lab();
    println!(
        "PLAN keys={} volume={} object={} puts={} each={}",
        config.keys_max,
        config.volume_bytes,
        config.object_bytes,
        plan.owner.put.puts,
        plan.owner.put.peer_puts
    );
    for body in [2_048, 4_096, 20_000] {
        for pace in [1, 5, 10, 50, 100] {
            let (published, refused, us, blocks) = filled(pace, body);
            println!(
                "FILL body={body} device_us={} published={published} refused={refused} us={us} blocks={blocks}",
                pace * 100
            );
        }
    }
}
