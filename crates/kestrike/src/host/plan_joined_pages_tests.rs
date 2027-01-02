use std::sync::atomic::Ordering;

use super::{
    AskedTwice, CHECKED, Captured, DeviceKind, Plan, Round, SLOTS, SOURCES, Upload, Volume, WINDOW,
    configured, cpus, created, first_generation, fresh_tests, mapped, media, nvme_facts, put,
    shared_table, single, single_reach_tenure_on, turning_key, volume_record,
};
use crate::bind::NvmeBinding;
use crate::failover::records::{Reach, VolumeRecord};
use crate::host::Exit;
use crate::host::config::Config;
use crate::net::UploadOutcome;
use crate::net::owner_tests::OWNER;
use crate::storage::{IO_UNIT, Operation};

const DRIVE: u64 = 50 << 30;

fn drive() -> Config {
    Config {
        endpoint: OWNER.endpoint,
        keys_max: 102_400,
        volume_bytes: DRIVE,
        ..configured()
    }
}

#[derive(Debug, Default)]
struct Load {
    published: u64,
    refused: u64,
    commands: Vec<(u64, u64, u32)>,
}

fn fills(sizes: &[usize], pace: u64, rounds: u64) -> Load {
    fills_from(None, sizes, pace, rounds, |_| Some(0))
}

fn fills_from(
    range: Option<&str>,
    sizes: &[usize],
    pace: u64,
    rounds: u64,
    begins: impl Fn(u32) -> Option<u64>,
) -> Load {
    let config = drive();
    let drive = mapped(DeviceKind::Nvme);
    let bound = NvmeBinding {
        volume: range.map_or_else(|| drive.volume.clone(), str::to_owned),
        ..drive
    };
    let plan = Plan::of(&config, cpus(), Some(&bound))
        .map(AskedTwice::paced)
        .expect("the configuration plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let payload = plan.layout().units * IO_UNIT as u64;
    let each = plan.owner.put.peer_puts;
    SLOTS.set(Some(each));
    WINDOW.set(Some(4));
    SOURCES.set(Some(2 * each));
    let object = vec![0x5A_u8; sizes.iter().copied().max().expect("a size")];
    let mut uploads: Vec<(Upload, Option<u32>)> = vec![(None, None); sizes.len()];
    let (mut load, mut next, mut at) = (Load::default(), 0_u32, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        at += 1;
        round.pace.set(pace);
        for event in &round.control.capture().events {
            if let Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } = event
                && device.start() >= payload
            {
                let unit = device.start() / IO_UNIT as u64;
                let units = device.byte_len() / IO_UNIT as u32;
                load.commands.push((at, unit, units));
            }
        }
        round.control.clear_capture();
        if at == rounds {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (lane, (upload, name)) in uploads.iter_mut().enumerate() {
            if name.is_none() && begins(next).is_none_or(|begins| at < begins) {
                continue;
            }
            let client = &mut round.clients[lane % 2];
            let name_of = *name.get_or_insert_with(|| {
                next += 1;
                next
            });
            let key = (turning_key(name_of), 0);
            let Some(outcome) = put(client, upload, key, &object[..sizes[lane]], round.now).0
            else {
                continue;
            };
            *name = None;
            match outcome {
                UploadOutcome::Published => load.published += 1,
                _ => load.refused += 1,
            }
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let exit = single_reach_tenure_on(device, &plan, config.volume_bytes, &volume, script);
    SLOTS.set(None);
    WINDOW.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    load
}

#[test]
fn of_256_offered_puts_of_1_000_bytes_the_32_in_flight_join_three_pages_a_command() {
    let load = fills(&[1_000; 256], 4, 4_000);
    let pages: u64 = load
        .commands
        .iter()
        .map(|command| u64::from(command.2))
        .sum();
    let commands = load.commands.len() as u64;
    assert!(
        load.published > 10_000 && load.refused == 0,
        "{} {}",
        load.published,
        load.refused
    );
    assert!(
        commands > 0 && pages >= 3 * commands,
        "{pages} pages in {commands} commands"
    );
    assert!(
        pages >= load.published,
        "premise: the capture holds a page for each PUT: {pages} for {}",
        load.published
    );
}

#[test]
fn a_lone_fill_of_one_page_reaches_the_device_in_the_round_that_one_of_two_pages_does() {
    let [one, two] = [1_000, 4_096].map(|bytes| fills(&[bytes], 1, 400));
    let rounds = |load: &Load| {
        load.commands
            .iter()
            .map(|command| command.0)
            .collect::<Vec<_>>()
    };
    assert!(one.published > 20, "{one:?}");
    assert_eq!(
        (one.commands.len() as u64, two.commands.len() as u64),
        (one.published, two.published),
        "premise: the capture holds one write for each PUT: {one:?} {two:?}"
    );
    assert!(two.commands.iter().all(|command| command.2 == 2), "{two:?}");
    assert_eq!(rounds(&one), rounds(&two));
    assert!(one.commands.iter().all(|command| command.2 == 1), "{one:?}");
}

#[test]
fn one_turn_joins_more_pages_than_the_eight_commands_its_puts_may_submit() {
    let load = fills(&[1_000; 256], 1, 400);
    let longest = load.commands.iter().map(|command| command.2).max();
    assert!(longest > Some(8), "{longest:?}");
}

#[test]
fn a_fill_that_comes_in_the_turn_in_which_a_held_page_leaves_goes_with_that_page() {
    let commands = |fifth: Option<u64>| {
        let load = fills_from(None, &[1_000; 5], 64, 1_000, |next| match next {
            0..4 => Some(200 + 8 * u64::from(next)),
            4 => fifth,
            _ => None,
        });
        let fills = 4 + u64::from(fifth.is_some());
        assert_eq!((load.published, load.refused), (fills, 0), "{load:?}");
        let sent = load.commands.iter().map(|command| (command.0, command.2));
        sent.collect::<Vec<_>>()
    };
    for checked in [false, true] {
        CHECKED.set(checked);
        let four = commands(None);
        assert_eq!(four[..3], [(203, 1), (211, 1), (219, 1)], "{checked}");
        let [(left, 1)] = four[3..] else {
            panic!("the fourth fill's page waits for one of the three commands: {four:?}");
        };
        assert!(left > 227, "{four:?}");
        for early in 0..4 {
            let sent = commands(Some(left - 3 - early));
            let joined = [(203, 1), (211, 1), (219, 1), (left, 2)];
            assert_eq!(sent, joined, "a checking thread stands: {checked}, {early}");
        }
        assert_eq!(commands(Some(left - 2)).len(), 5, "{checked}");
    }
    CHECKED.set(false);
}

#[test]
fn an_owner_of_one_of_four_ranges_holds_a_lone_page_for_a_round_and_not_until_its_slow_command_ends()
 {
    let first_three = |range| {
        let load = fills_from(range, &[1_000; 6], 64, 1_000, |next| {
            (next < 6).then(|| 200 + 8 * u64::from(next))
        });
        assert_eq!(
            (load.published, load.refused),
            (6, 0),
            "{range:?}: {load:?}"
        );
        [0, 1, 2].map(|at| load.commands[at].0)
    };
    assert_eq!(first_three(None), [203, 211, 219]);
    assert_eq!(first_three(Some("vol-0123456789abcd43")), [203, 212, 220]);
}
