//! At one, two, and five lifetimes, the test requires that fewer than 20 of 1,000 live-object evictions occur while an expired object remains in the full table.

use std::collections::{HashMap, VecDeque};

use super::*;
use crate::storage::{MaintainDue, MaintainReport, WorkBudget};

const KEYS: u64 = 65_536;

const SECOND_NS: u64 = 1_000_000_000;

const RATE: u64 = 64;

const CALLS: usize = 16;

/// `beside_an_ended_one` counts how many of 1,000 living objects were evicted while at least one expired object remained resident.
fn beside_an_ended_one(kind: DeviceKind, lives: &[u64]) -> usize {
    let sized = |volume_bytes| Config {
        keys_max: KEYS,
        volume_bytes,
        ..configured()
    };
    let prefix = planned_on(&sized(1 << 30), kind).expect("the keys plan");
    let units = prefix.layout().units + 2 * KEYS + 200_000;
    let plan = planned_on(&sized(units * IO_UNIT as u64), kind).expect("the sizing plans");
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    let caps = plan.owner(&storage).expect("the plan's owner");
    let least = storage.maintain_minimum();
    let work = || WorkBudget::new(1 << 16);
    let mut ends_at = vec![u64::MAX; plan.storage.volume().slot_count];
    let (mut ending, mut ended) = (HashMap::<u64, i64>::new(), 0_i64);
    let mut stream = SplitMix64::new(0x695);
    let mut last = VecDeque::new();
    let (mut second, mut need) = (0, true);
    for fill in 0..5 * KEYS {
        let now = SECOND_NS + fill * (SECOND_NS / RATE);
        set_clock(&storage, &[Some(now)]);
        while second < now / SECOND_NS {
            second += 1;
            ended += ending.remove(&second).unwrap_or(0);
        }
        let life = lives[stream.below(lives.len() as u64) as usize];
        let deadline = match life {
            0 => u64::MAX,
            life => now + life * SECOND_NS,
        };
        let Ok(reserved) = storage.reserve(Some(4), Some(4_096), &mut work()) else {
            panic!("fill {fill} finds no room");
        };
        let Ok(completed) = reserved.complete(numbered(fill), deadline, &mut work()) else {
            panic!("object {fill} binds");
        };
        let slot = completed.id().slot().0;
        assert!(completed.publish(4, &mut work()).is_ok());
        ends_at[slot] = deadline / SECOND_NS;
        *ending.entry(ends_at[slot]).or_default() += 1;
        for _ in 0..CALLS {
            let (mut report, mut left) = (MaintainReport::default(), Vec::new());
            let mut steps = WorkBudget::new(caps.maintain_steps(least, need));
            let called = storage.maintain_into(&mut steps, &mut report, |member| {
                left.push(member.allocation.slot().0);
            });
            assert_eq!(called, Ok(None));
            need = crate::net::OwnerConfig::need(&report).unwrap_or(need);
            for slot in left {
                if ends_at[slot] <= second {
                    ended -= 1;
                    continue;
                }
                *ending.entry(ends_at[slot]).or_default() -= 1;
                last.push_back(ended > 0);
                if last.len() > 1_000 {
                    last.pop_front();
                }
            }
            if !report.more_work || storage.maintain_due() != MaintainDue::Now {
                break;
            }
        }
    }
    assert_eq!(storage.expired_in_place(), usize::try_from(ended).ok());
    assert_eq!(last.len(), 1_000, "premise: living objects leave");
    last.iter().filter(|beside| **beside).count()
}

#[test]
fn fewer_than_20_of_1_000_evicted_living_objects_leave_beside_an_ended_one_at_one_two_and_five_lifetimes()
 {
    let kinds = [DeviceKind::Ebs, DeviceKind::Nvme];
    let lives: [&[u64]; 3] = [&[60, 0], &[60, 600, 0], &[30, 60, 120, 300, 600, 0, 0]];
    let read = super::on_threads([0, 1, 2, 3, 4, 5], |cell: usize| {
        let (kind, lives) = (kinds[cell / 3], lives[cell % 3]);
        beside_an_ended_one(kind, lives)
    });
    assert!(
        read.iter().all(|beside| *beside < 20),
        "of 1,000 on `ebs` and then on `nvme`, at one, two and five lifetimes: {read:?}"
    );
}

#[test]
fn a_warm_owner_makes_room_from_restored_objects_that_ended_and_serves_each_living_one() {
    const RESTORED: u32 = 240;
    const NEW: u32 = 64;
    const LIFE_MS: u32 = 60_000;
    const ENDED_US: u64 = 62_000_000;
    let config = Config {
        volume_bytes: 1 << 26,
        keys_max: 256,
        object_bytes: 8_128,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 8_128];
    let lives_on = |n: u32| n % 8 == 7;
    let mut laid = 0;
    let mut upload = None;
    let fill = &mut |round: &mut Round<'_, '_>| {
        if laid == RESTORED {
            let read = round.storage.with_suffix(|log| (log.head(), log.durable()));
            if read.is_ok_and(|(head, durable)| head == durable) {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let life_ms = if lives_on(laid) { 86_400_000 } else { LIFE_MS };
        let named = (turning_key(laid), 0);
        let client = &mut round.clients[0];
        match put_for(client, &mut upload, named, (&object, life_ms), round.now).0 {
            None => {}
            Some(UploadOutcome::Published) => laid += 1,
            Some(other) => panic!("object {laid} ended {other:?}"),
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, true), fill);
    assert_eq!(exit, Exit::Stopped);
    let (mut sent, mut upload, mut fetch, mut read) = (0, None, None, 0);
    let mut restored = None;
    let mut counts = None;
    let serve = &mut |round: &mut Round<'_, '_>| {
        restored.get_or_insert_with(|| {
            let domain = round.storage.domain_report().expect("a live storage");
            (domain.members, round.storage.expired_in_place())
        });
        if round.now < ENDED_US {
            return;
        }
        if sent < NEW {
            let named = (turning_key(RESTORED + sent), 0);
            let client = &mut round.clients[0];
            match put_for(client, &mut upload, named, (&object, 86_400_000), round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => sent += 1,
                Some(other) => panic!("new object {sent} ended {other:?}"),
            }
            return;
        }
        while read < RESTORED && !lives_on(read) {
            read += 1;
        }
        if read < RESTORED {
            let got = get(
                &mut round.clients[1],
                &mut fetch,
                turning_key(read),
                round.now,
            );
            if let Some((outcome, _)) = got {
                assert_eq!(outcome, Fetched::Complete, "living object {read}");
                read += 1;
            }
            return;
        }
        let totals = round.storage.maintain_totals();
        counts = Some((totals.expired, totals.evicted));
        round.stop.store(true, Ordering::Relaxed);
    };
    let restart = (Role::Restart, &volume);
    let (exit, warm) = tenure(&plan, config.volume_bytes, restart, (2, true), serve);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    assert_eq!(
        restored,
        Some((RESTORED as usize, Some(0))),
        "premise: the load restores each object with its lifetime ahead"
    );
    let (expired, evicted) = counts.expect("the tenure read its counts");
    assert_eq!(evicted, 0, "{expired} ended objects left");
    assert!(expired > 0, "premise: the new objects need room");
}
