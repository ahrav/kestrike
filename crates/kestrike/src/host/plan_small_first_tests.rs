//! The tests fill an `nvme` owner's volume with small objects of equal size, read their keys, then issue PUTs of
//! four sizes.

use std::sync::atomic::Ordering;

use super::{
    DeviceKind, Round, SLOTS, SOURCES, Upload, Volume, WINDOW, configured, created,
    first_generation, fresh_tests, media, nvme_facts, planned_on, put, shared_table, single,
    single_reach_tenure_on, turning_key, volume_record,
};
use crate::failover::records::{Reach, VolumeRecord};
use crate::host::Exit;
use crate::host::config::Config;
use crate::net::link::LinkEnd;
use crate::net::owner_tests::OWNER;
use crate::net::{Client, Outcome as Fetched, RequestId, UploadOutcome};
use crate::storage::IO_UNIT;
use crate::storage::seeded::SplitMix64;

/// The slot table holds `KEYS` keys. GETs sample the most recent `KEYS` key indexes assigned to PUTs.
const KEYS: u64 = 25_600;

/// The PUT lanes of each client.
const PUTS: usize = 11;

/// After [`EVICTIONS`] evictions, new PUTs cycle through these byte sizes by key index.
const SIZES: [usize; 4] = [8_076, 8_192, 15_743, 241_059];

/// After `EVICTIONS` evictions, new PUTs switch from the first size to [`SIZES`].
const EVICTIONS: u64 = 6_400;

/// One measured second spans `SECOND` rounds.
const SECOND: u64 = 10_000;

/// The measurement window spans `SECONDS` seconds after [`EVICTIONS`] evictions.
const SECONDS: usize = 2;

/// `Second` counts PUT completions by [`SIZES`] index and outcome: published or refused.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Second {
    published: [u64; 4],
    refused: [u64; 4],
}

struct Laying {
    upload: Upload,
    /// The open PUT's key index and byte count, with its [`SIZES`] index when it started after [`EVICTIONS`]
    /// evictions.
    key: Option<(u32, usize, Option<usize>)>,
}

struct Reading {
    fetch: Option<(RequestId, Option<Fetched>)>,
    key: Option<u32>,
}

/// Advances one round of a GET of `key` on `fetch`. Returns the GET's outcome in the round the client holds it
/// and retires its request, which leaves `fetch` empty.
fn fetched<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    fetch: &mut Option<(RequestId, Option<Fetched>)>,
    key: [u8; 32],
    now: u64,
) -> Option<Fetched> {
    let Some((id, ended)) = fetch else {
        let sent = client.get(key, 1 << 16, 1 << 20, now, 2_000_000);
        *fetch = sent.ok().map(|id| (id, None));
        return None;
    };
    while client.take(*id).is_some() {}
    if ended.is_none() {
        *ended = client.outcome(*id);
    }
    if ended.is_none() || !client.retire(*id) {
        return None;
    }
    fetch.take().and_then(|(_, ended)| ended)
}

/// Runs a fresh `nvme` owner tenure with `units` payload units and [`KEYS`] keys. Returns per-second PUT
/// completion counts by [`SIZES`] index and outcome for up to [`SECONDS`] seconds after [`EVICTIONS`] evictions.
///
/// Two clients hold [`PUTS`] PUT lanes and `gets` GET lanes each. Each PUT names the next unused key index. A
/// PUT that starts before the storage has counted [`EVICTIONS`] evictions carries `first` bytes, and a PUT
/// that starts from that round on carries one of [`SIZES`] by its key index. A GET reads a key drawn evenly
/// among the last [`KEYS`] indexes the PUTs took. The tenure stops at the second second's end, or at 100,000
/// rounds with fewer seconds returned.
fn four_sizes_behind(first: usize, units: u64, gets: usize) -> Vec<Second> {
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: KEYS,
        volume_bytes,
        ..configured()
    };
    let prefix = planned_on(&sized(1 << 34), DeviceKind::Nvme)
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + units) * IO_UNIT as u64);
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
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
    SLOTS.set(Some((gets + PUTS) as u32));
    WINDOW.set(Some(4));
    SOURCES.set(Some(4 * PUTS as u32));
    let object = vec![0x5A_u8; SIZES[3]];
    let mut stream = SplitMix64::new(14);
    let lane = |_| Laying {
        upload: None,
        key: None,
    };
    let mut laying: Vec<Laying> = (0..2 * PUTS).map(lane).collect();
    let lane = |_| Reading {
        fetch: None,
        key: None,
    };
    let mut reading: Vec<Reading> = (0..2 * gets).map(lane).collect();
    let (mut rounds, mut next, mut switched) = (0_u64, 0_u32, None::<u64>);
    let (mut seconds, mut current) = (Vec::new(), Second::default());
    // The GETs that ended whole ahead of the switch, and all that ended by then.
    let mut read = (0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if switched.is_none() && round.storage.maintain_totals().evicted >= EVICTIONS {
            switched = Some(rounds);
        }
        if switched.is_some_and(|at| rounds > at && (rounds - at).is_multiple_of(SECOND)) {
            seconds.push(std::mem::take(&mut current));
        }
        if seconds.len() == SECONDS || rounds == 10 * SECOND {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (place, lane) in laying.iter_mut().enumerate() {
            let client = &mut round.clients[place % 2];
            let (index, bytes, class) = *lane.key.get_or_insert_with(|| {
                next += 1;
                let class = (next - 1) as usize % SIZES.len();
                match switched {
                    Some(_) => (next - 1, SIZES[class], Some(class)),
                    None => (next - 1, first, None),
                }
            });
            let key = (turning_key(index), 0);
            let Some(outcome) = put(client, &mut lane.upload, key, &object[..bytes], round.now).0
            else {
                continue;
            };
            lane.key = None;
            match (class, outcome) {
                (Some(class), UploadOutcome::Published) => current.published[class] += 1,
                (Some(class), _) => current.refused[class] += 1,
                (None, _) => {}
            }
        }
        for (place, lane) in reading.iter_mut().enumerate() {
            let client = &mut round.clients[place % 2];
            let laid = u64::from(next).min(KEYS);
            let index = *lane
                .key
                .get_or_insert_with(|| next - 1 - stream.below(laid) as u32);
            if let Some(end) = fetched(client, &mut lane.fetch, turning_key(index), round.now) {
                lane.key = None;
                if switched.is_none() {
                    read.0 += u64::from(end == Fetched::Complete);
                    read.1 += 1;
                }
            }
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let exit = single_reach_tenure_on(device, &plan, config.volume_bytes, &volume, script);
    SLOTS.set(None);
    WINDOW.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    println!("reads ahead of the switch: {read:?}");
    assert!(
        gets == 0 || (read.0 >= units / 4 && 2 * read.0 >= read.1),
        "premise: the objects of the one size were read ahead of the switch, {} of {} GETs whole",
        read.0,
        read.1
    );
    seconds
}

fn publishes_every_fill_behind_the_first_second(seconds: &[Second]) {
    assert_eq!(
        seconds.len(),
        SECONDS,
        "the tenure holds two seconds of the four sizes behind the pool's {EVICTIONS} evictions"
    );
    let (published, refused) = (seconds[0].published, seconds[0].refused);
    assert_eq!(refused[..3], [0; 3], "the first second: {seconds:?}");
    assert!(
        refused[3] * 100 <= 15 * (published[3] + refused[3]),
        "the first second refuses at most 15 in a hundred of its largest fills: {seconds:?}"
    );
    for (at, second) in seconds.iter().enumerate().skip(1) {
        assert_eq!(second.refused, [0; 4], "second {}: {seconds:?}", at + 1);
    }
    let last: u64 = seconds[SECONDS - 1].published.iter().sum();
    assert!(last >= 10_000, "the second second: {seconds:?}");
}

/// One-unit objects fill 25,000 payload units with four GET lanes per client.
#[test]
fn four_sizes_behind_one_unit_objects_whose_keys_were_read_are_each_published_from_their_second_second_on()
 {
    publishes_every_fill_behind_the_first_second(&four_sizes_behind(1_024, 25_000, 4));
}
