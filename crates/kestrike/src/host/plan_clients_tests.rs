//! The plan divides GET and PUT capacity among configured clients.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::Ordering;

use super::{
    AskedTwice, CLASSED_KEYS, LIMITS, PUTS as PUTS_REPORT, Peer, QUEUE, Round, SLOTS, Upload,
    Volume, configured, get, lab, object_key, planned, planned_on, put, tenure, turning_key,
};
use crate::bind::DeviceKind;
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::plan::{Plan, Refused};
use crate::host::recover::Role;
use crate::net::link::LinkEnd;
use crate::net::{
    Client, GetRefused, Outcome as Fetched, OwnerConfig, RequestId, Status, UploadOutcome,
};
use crate::storage::device::Operation;
use crate::storage::{CacheVersion, PoolKind};

pub(super) fn crowded(config: Config, count: u8) -> Config {
    let client = |peer: u8| Peer {
        principal: 11 + u32::from(peer),
        address: SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 11 + peer), 4100),
    };
    let clients: Vec<Peer> = (0..count).map(client).collect();
    Config {
        put: clients.iter().map(|client| client.principal).collect(),
        clients,
        ..config
    }
}

/// `None` selects the `ebs` plan.
fn planned_as(config: &Config, kind: Option<DeviceKind>) -> Result<Plan, Refused> {
    match kind {
        Some(kind) => planned_on(config, kind),
        None => planned(config),
    }
}

fn counts(owner: &OwnerConfig) -> [u32; 16] {
    [
        owner.caps.slots,
        owner.serve.slots,
        owner.serve.replies,
        owner.request_slots,
        owner.peer_requests,
        owner.get_reserve,
        owner.peer_get_reserve,
        owner.peer_put_reserve,
        owner.put.puts,
        owner.put.peer_puts,
        owner.put.small_puts,
        owner.put.peer_small_puts,
        owner.put.run_waiters,
        owner.follow.followers,
        owner.follow.peer_followers,
        owner.common_gets,
    ]
}

fn plans() -> [(&'static str, Config, Option<DeviceKind>); 5] {
    let stated = Config {
        volume_iops: Some(32_000),
        ..configured()
    };
    let classed = Config {
        keys_max: CLASSED_KEYS,
        ..configured()
    };
    [
        ("ebs", configured(), None),
        ("ebs at a stated rate", stated, None),
        ("nvme", configured(), Some(DeviceKind::Nvme)),
        ("hdd", configured(), Some(DeviceKind::Hdd)),
        ("hdd with small PUTs", classed, Some(DeviceKind::Hdd)),
    ]
}

#[test]
fn one_client_holds_every_get_and_each_of_two_owns_half_of_its_even_share_on_every_kind() {
    let rows: [[[u32; 16]; 2]; 5] = [
        [
            [6, 6, 12, 12, 10, 1, 1, 2, 4, 2, 0, 0, 4, 8, 4, 0],
            [8, 8, 12, 12, 4, 1, 1, 2, 4, 2, 0, 0, 4, 8, 6, 4],
        ],
        [
            [
                80, 80, 160, 160, 144, 1, 1, 16, 32, 16, 0, 0, 32, 128, 64, 0,
            ],
            [
                112, 112, 160, 160, 48, 1, 1, 16, 32, 16, 0, 0, 32, 128, 96, 64,
            ],
        ],
        [
            [
                95, 95, 191, 191, 179, 1, 1, 11, 23, 11, 0, 0, 23, 168, 84, 0,
            ],
            [
                137, 137, 191, 191, 53, 1, 1, 11, 23, 11, 0, 0, 23, 168, 126, 84,
            ],
        ],
        [
            [20, 20, 40, 40, 24, 1, 1, 16, 32, 16, 0, 0, 32, 8, 4, 0],
            [22, 22, 40, 40, 18, 1, 1, 16, 32, 16, 0, 0, 32, 8, 6, 4],
        ],
        [
            [
                132, 132, 264, 264, 136, 1, 1, 128, 256, 128, 224, 112, 256, 8, 4, 0,
            ],
            [
                134, 134, 264, 264, 130, 1, 1, 128, 256, 128, 224, 112, 256, 8, 6, 4,
            ],
        ],
    ];
    for ((name, config, kind), [alone, pair]) in plans().into_iter().zip(rows) {
        let two = planned_as(&crowded(config.clone(), 2), kind).expect("two clients plan");
        assert_eq!(counts(&two.owner), pair, "{name}: two clients");
        let one = planned_as(&crowded(config, 1), kind).expect("one client plans");
        assert_eq!(counts(&one.owner), alone, "{name}: one client");
        let same = |plan: &Plan| {
            (
                plan.shaped(),
                plan.layout(),
                plan.pools.clone(),
                plan.tick(),
            )
        };
        assert_eq!(same(&one), same(&two), "{name}");
    }
}

#[test]
fn more_clients_own_half_of_an_even_share_each_and_every_other_get_is_common() {
    let [ebs, stated, nvme, hdd, classed] = plans();
    let rows = [
        (
            &ebs,
            3,
            [7, 7, 12, 12, 2, 1, 1, 1, 4, 1, 0, 0, 4, 8, 6, 5],
            1,
        ),
        (
            &ebs,
            4,
            [6, 6, 12, 12, 2, 1, 1, 1, 4, 1, 0, 0, 4, 8, 5, 4],
            0,
        ),
        (
            &stated,
            5,
            [82, 82, 160, 160, 19, 1, 1, 6, 32, 6, 0, 0, 32, 128, 76, 63],
            2,
        ),
        (
            &stated,
            32,
            [67, 67, 160, 160, 3, 1, 1, 1, 32, 1, 0, 0, 32, 128, 66, 64],
            0,
        ),
        (
            &nvme,
            5,
            [
                104, 104, 191, 191, 21, 1, 1, 4, 23, 4, 0, 0, 23, 168, 100, 83,
            ],
            3,
        ),
        (
            &hdd,
            8,
            [5, 5, 40, 40, 5, 1, 1, 4, 32, 4, 0, 0, 32, 8, 1, 0],
            0,
        ),
        (
            &classed,
            5,
            [
                54, 54, 264, 264, 51, 1, 1, 50, 256, 50, 224, 44, 256, 8, 4, 3,
            ],
            6,
        ),
    ];
    for ((name, config, kind), clients, expected, over) in rows {
        let plan = planned_as(&crowded(config.clone(), clients), *kind);
        let plan = plan.unwrap_or_else(|refused| panic!("{name}, {clients} clients: {refused}"));
        let owner = &plan.owner;
        assert_eq!(counts(owner), expected, "{name}, {clients} clients");
        assert_eq!(
            owner.request_slots - u32::from(clients) * owner.peer_requests - owner.common_gets,
            over,
            "{name}, {clients} clients: the PUTs the division leaves over, and no GET"
        );
        let two = planned_as(&crowded(config.clone(), 2), *kind).expect("two clients plan");
        let same = |plan: &Plan| {
            (
                plan.shaped(),
                plan.layout(),
                plan.pools.clone(),
                plan.tick(),
            )
        };
        assert_eq!(same(&plan), same(&two), "{name}, {clients} clients");
    }
}

#[test]
fn a_client_past_the_places_of_the_smallest_class_is_refused_with_the_clients_key_and_the_most_clients()
 {
    const EBS: &str = "the configuration's `client.<n>` lines are the clients, and on `ebs` its `volume_iops` and \
        `volume_bytes_per_sec` set the GETs and the large PUTs";
    const KIND: &str = "the configuration's `client.<n>` lines are the clients, and the GETs and the PUTs are \
        those of the device's kind, which no key sets";
    const EACH: &str = "each client holds a place of each class, so these counts admit";
    let [ebs, stated, nvme, hdd, _] = plans();
    let rows = [
        (
            &ebs,
            4,
            format!(
                "5 clients pass the 4 large PUTs of an owner that holds 8 GETs, 4 large PUTs and 0 small \
                 PUTs: {EACH} 4 clients; {EBS}"
            ),
        ),
        (
            &stated,
            32,
            format!(
                "33 clients pass the 32 large PUTs of an owner that holds 128 GETs, 32 large PUTs and 0 \
                 small PUTs: {EACH} 32 clients; {EBS}"
            ),
        ),
        (
            &hdd,
            8,
            format!(
                "9 clients pass the 8 GETs of an owner that holds 8 GETs, 32 large PUTs and 0 small PUTs: \
                 {EACH} 8 clients; {KIND}"
            ),
        ),
    ];
    for ((name, config, kind), most, words) in rows {
        let at = |clients| planned_as(&crowded(config.clone(), clients), *kind);
        assert!(at(most).is_ok(), "{name}: {most} clients plan");
        let refused = at(most + 1).expect_err("one client more is refused");
        assert_eq!(
            (refused.keys, refused.refusal.as_str()),
            (&["client"][..], words.as_str())
        );
    }
    let (_, config, kind) = &nvme;
    let at = |clients| planned_as(&crowded(config.clone(), clients), *kind);
    let puts = |clients| at(clients).map(|plan| (plan.shaped().puts, plan.owner.put.peer_puts));
    assert_eq!(puts(23), Ok((23, 1)));
    assert_eq!(puts(32), Ok((32, 1)));
    let refused = at(33).expect_err("the 33rd client is refused");
    assert_eq!(refused.keys, ["client"]);
    let words = &refused.refusal;
    assert!(
        words.starts_with("33 clients pass the 32 large PUTs of an owner that holds "),
        "{words}"
    );
    assert!(
        words.ends_with(&format!("{EACH} 32 clients; {KIND}")),
        "{words}"
    );
}

#[test]
fn a_plan_holds_no_small_put_where_the_class_has_fewer_places_than_the_clients() {
    let small = |keys_max, clients| {
        let config = Config {
            keys_max,
            ..configured()
        };
        let plan = planned_on(&crowded(config, clients), DeviceKind::Hdd).expect("the kind plans");
        let pool = plan
            .pools
            .iter()
            .find(|pool| pool.kind == PoolKind::ReceiveSmall);
        let put = plan.owner.put;
        (
            put.small_puts,
            put.peer_small_puts,
            pool.map(|pool| pool.count),
        )
    };
    assert_eq!(small(17_344, 2), (2, 1, Some(2)));
    assert_eq!(
        small(17_344, 3),
        (0, 0, None),
        "a plan that kept 2 places for 3 clients would give each a share of none"
    );
    assert_eq!(small(65_536, 2), (96, 48, Some(96)));
    assert_eq!(small(65_536, 8), (96, 12, Some(96)));
    let full = Config {
        volume_bytes: 16 << 30,
        keys_max: 1_831_786,
        object_bytes: 4096,
        volume_iops: Some(16_000),
        ..configured()
    };
    let plan = planned(&crowded(full, 32)).expect("32 clients plan at the stated rate");
    let put = plan.owner.put;
    assert_eq!(
        (put.small_puts, put.peer_small_puts),
        (40, 1),
        "a rule that refused 28 places for 32 clients would end the plan's search for the engine budget's 40"
    );
}

fn stated(clients: u8) -> (Config, Plan) {
    let config = Config {
        volume_iops: Some(32_000),
        ..lab().0
    };
    let config = crowded(config, clients);
    LIMITS.set(Some(config.limits));
    let plan = planned(&config).expect("the clients plan at the stated rate");
    assert_eq!(
        (plan.depth(), plan.shaped().gets, plan.shaped().puts),
        (192, 128, 32)
    );
    (config, plan)
}

#[test]
#[should_panic(
    expected = "the driver keeps 20 of the 192 commands the plan asked: 9 clients pass the 8 GETs of an owner \
                that holds 8 GETs, 9 large PUTs and 0 small PUTs"
)]
fn a_start_whose_driver_keeps_too_few_commands_for_a_get_of_each_client_ends_by_name() {
    let (config, plan) = stated(9);
    assert_eq!(counts(&plan.owner)[..5], [75, 75, 160, 160, 10]);
    QUEUE.set(Some(20));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let script = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let fresh = (Role::Fresh, &volume);
    let _ = tenure(&plan, config.volume_bytes, fresh, (9, false), script);
}

fn held<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    upload: &mut Upload,
    (key, len): ([u8; 32], u32),
    now: u64,
) -> bool {
    match *upload {
        None => {
            let begun = client.put(key, CacheVersion(0), now, 2_000_000);
            *upload = begun.ok().map(|id| (id, false, 0));
            false
        }
        Some((id, false, _)) => {
            *upload = Some((id, client.prepare(id, 0, len, 60_000).is_ok(), 0));
            false
        }
        Some((id, true, _)) => client.put_first(id).is_some(),
    }
}

fn named(peer: usize, place: usize) -> [u8; 32] {
    turning_key((peer as u32) << 20 | place as u32)
}

fn held_each<'m>(
    clients: &mut [Client<'m, LinkEnd<'m>>],
    uploads: &mut [Vec<Upload>],
    (peers, places): (&[usize], usize),
    len: u32,
    now: u64,
) -> bool {
    let mut ready = true;
    for &peer in peers {
        for (place, upload) in uploads[peer].iter_mut().enumerate().take(places) {
            ready &= held(&mut clients[peer], upload, (named(peer, place), len), now);
        }
    }
    ready
}

type Fetch = Option<(RequestId, Vec<u8>)>;
type Got = Option<(Fetched, Vec<u8>)>;

fn read_each<'m>(
    clients: &mut [Client<'m, LinkEnd<'m>>],
    (gets, fetches): (&mut [Vec<Got>], &mut [Vec<Fetch>]),
    peers: &[usize],
    now: u64,
) {
    for &peer in peers {
        for (got, fetch) in gets[peer].iter_mut().zip(&mut fetches[peer]) {
            if got.is_none() {
                *got = get(&mut clients[peer], fetch, object_key(1), now);
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Crowd {
    refused: [(usize, usize); 5],
    served: [(usize, usize); 5],
    standing: usize,
}

fn five_at_once(gets_each: usize, puts_each: usize) -> Crowd {
    SLOTS.set(Some(80));
    let (config, plan) = stated(5);
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let mut uploads: Vec<Vec<Upload>> = vec![vec![None; puts_each]; 5];
    let mut fetches: Vec<Vec<Fetch>> = vec![vec![None; gets_each]; 5];
    let mut puts: Vec<Vec<Option<UploadOutcome>>> = vec![vec![None; puts_each]; 5];
    let mut gets: Vec<Vec<Got>> = vec![vec![None; gets_each]; 5];
    let (mut seed, mut step, mut rounds, mut stopped) = (None, 0, 0_u64, 0_u64);
    let (mut refused, mut standing) = ([(0, 0); 5], 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let (now, control) = (round.now, round.control);
        let clients = &mut *round.clients;
        if step == 0 {
            let seeded = put(&mut clients[0], &mut seed, (object_key(1), 0), &object, now).0;
            step += u8::from(seeded == Some(UploadOutcome::Published));
        } else if step == 1 {
            let mut settled = true;
            for (peer, client) in clients.iter_mut().enumerate() {
                for (place, upload) in uploads[peer].iter_mut().enumerate() {
                    let ended = upload.and_then(|(id, _, _)| Some((id, client.put_outcome(id)?)));
                    if let Some((id, outcome)) = ended {
                        assert!(client.retire(id));
                        (puts[peer][place], *upload) = (Some(outcome), None);
                    } else if puts[peer][place].is_none() {
                        let named = (named(peer, place), object.len() as u32);
                        settled &= held(client, upload, named, now);
                    }
                }
            }
            if settled {
                round.pace.set(u64::MAX);
                step = 2;
            }
        } else {
            read_each(clients, (&mut gets, &mut fetches), &[0, 1, 2, 3, 4], now);
            stopped += 1;
            if stopped == 300 {
                let ended = |peer: usize| {
                    let puts = puts[peer].iter().flatten().count();
                    (gets[peer].iter().flatten().count(), puts)
                };
                refused = std::array::from_fn(ended);
                standing = control.accepted(Operation::Read) - control.delivered(Operation::Read);
                round.pace.set(1);
            }
            if stopped > 300 {
                for (peer, client) in clients.iter_mut().enumerate() {
                    for (place, upload) in uploads[peer].iter_mut().enumerate() {
                        if puts[peer][place].is_none() {
                            let named = (named(peer, place), 0);
                            puts[peer][place] = put(client, upload, named, &object, now).0;
                        }
                    }
                }
                let ended = gets.iter().flatten().all(Option::is_some)
                    && puts.iter().flatten().all(Option::is_some);
                round.stop.store(ended, Ordering::Relaxed);
            }
        }
        if rounds == 40_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (5, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    let pressure = Status::RequestPressure;
    let past = |end: &&UploadOutcome| **end == UploadOutcome::Failed(pressure);
    for peer in 0..5 {
        let gets = gets[peer].iter().flatten();
        let gets = gets.filter(|(end, _)| *end == Fetched::Pressure(pressure));
        let puts = puts[peer].iter().flatten().filter(past);
        assert_eq!(
            (gets.count(), puts.count()),
            refused[peer],
            "client {peer}: each request that ended while the device stood still was refused, and none behind it"
        );
    }
    let read = (Fetched::Complete, object);
    let served = |peer: usize| {
        let gets = gets[peer].iter().flatten().filter(|got| **got == read);
        let puts = puts[peer].iter().flatten();
        let puts = puts.filter(|end| **end == UploadOutcome::Published);
        (gets.count(), puts.count())
    };
    Crowd {
        refused,
        served: std::array::from_fn(served),
        standing,
    }
}

#[test]
fn five_clients_that_ask_past_the_owner_at_once_hold_its_128_gets_and_30_puts_and_are_refused_the_rest()
 {
    let _pace = AskedTwice::held();
    assert_eq!(
        five_at_once(26, 5),
        Crowd {
            refused: [(0, 0), (0, 0), (0, 0), (0, 0), (2, 0)],
            served: [(26, 5), (26, 5), (26, 5), (26, 5), (24, 5)],
            standing: 128,
        },
        "an even share of 25 would refuse each client its 26th GET"
    );
    assert_eq!(
        five_at_once(24, 7),
        Crowd {
            refused: [(0, 1); 5],
            served: [(24, 6); 5],
            standing: 120,
        },
        "an owner that held the table's 32 PUTs alone would refuse 3 of the 35 and serve some client 7"
    );
}

#[test]
fn five_clients_hold_128_gets_and_30_puts_at_once_and_a_request_past_a_client_s_places_is_refused()
{
    const GETS: usize = 25;
    const PUTS: usize = 6;
    SLOTS.set(Some(80));
    let (config, plan) = stated(5);
    let owner = plan.owner;
    assert_eq!((owner.caps.slots, owner.peer_requests), (82, 19));
    assert_eq!((owner.put.peer_puts, owner.peer_put_reserve), (6, 6));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let len = object.len() as u32;
    let mut uploads: Vec<Vec<Upload>> = vec![vec![None; PUTS]; 5];
    let asked = |peer| if peer == 3 { GETS + 3 } else { GETS };
    let mut fetches: Vec<Vec<Fetch>> = (0..5).map(|peer| vec![None; asked(peer)]).collect();
    let mut puts: Vec<Vec<Option<UploadOutcome>>> = vec![vec![None; PUTS]; 5];
    let mut gets: Vec<Vec<Got>> = (0..5).map(|peer| vec![None; asked(peer)]).collect();
    let (mut seed, mut over_put, mut over_get) = (None, None, None);
    let (mut seventh, mut past_all) = (None, None);
    let (mut step, mut rounds, mut standing) = (0, 0_u64, 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let (now, control) = (round.now, round.control);
        let reads = control.accepted(Operation::Read) - control.delivered(Operation::Read);
        let clients = &mut *round.clients;
        let mut hold = |clients: &mut [_], peers: &[usize], places| {
            held_each(clients, &mut uploads, (peers, places), len, now)
        };
        let mut read = |clients: &mut [_], peers: &[usize]| {
            read_each(clients, (&mut gets, &mut fetches), peers, now);
        };
        match step {
            0 => {
                let seeded = put(&mut clients[0], &mut seed, (object_key(1), 0), &object, now).0;
                step += u8::from(seeded == Some(UploadOutcome::Published));
            }
            1 => step += u8::from(hold(clients, &[1], PUTS)),
            2 => {
                let client = &mut clients[1];
                let id = *over_put.get_or_insert_with(|| {
                    let begun = client.put(named(1, PUTS), CacheVersion(0), now, 2_000_000);
                    begun.expect("a session of 82 slots has room for a seventh request")
                });
                seventh = client.put_outcome(id);
                step += u8::from(seventh.is_some() && client.retire(id));
            }
            3 => {
                let ready = hold(clients, &[0, 2, 4], PUTS) & hold(clients, &[3], PUTS - 1);
                if ready {
                    round.pace.set(u64::MAX);
                    step += 1;
                }
            }
            4 => {
                read(clients, &[0, 1, 2, 3, 4]);
                standing = reads;
                step += u8::from(hold(clients, &[3], PUTS) && reads == 128);
            }
            5 => {
                let client = &mut clients[2];
                let id = *over_get.get_or_insert_with(|| {
                    let sent = client.get(object_key(1), 1 << 16, 1 << 20, now, 2_000_000);
                    sent.expect("a session of 82 slots has room beside 25 GETs and 6 PUTs")
                });
                past_all = client.outcome(id);
                if past_all.is_some() && client.retire(id) {
                    round.pace.set(1);
                    step += 1;
                }
            }
            _ => {
                read(clients, &[0, 1, 2, 3, 4]);
                for (peer, client) in clients.iter_mut().enumerate() {
                    for (place, upload) in uploads[peer].iter_mut().enumerate() {
                        if puts[peer][place].is_none() {
                            let named = (named(peer, place), 0);
                            puts[peer][place] = put(client, upload, named, &object, now).0;
                        }
                    }
                }
                let ended = gets.iter().flatten().all(Option::is_some)
                    && puts.iter().flatten().all(Option::is_some);
                if ended {
                    round.stop.store(true, Ordering::Relaxed);
                }
            }
        }
        if rounds == 40_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (5, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    let report = PUTS_REPORT
        .take()
        .expect("the tenure's owner reported its PUTs");
    assert_eq!(
        seventh,
        Some(UploadOutcome::Failed(Status::RequestPressure)),
        "step {step} of {rounds} rounds: a share that took the 2 PUTs the division leaves over admits it"
    );
    assert_eq!(report.refused_peer_share, 1, "{report:?}");
    assert_eq!(
        standing, 128,
        "step {step} of {rounds} rounds: the device holds a read of each of the owner's GETs at once"
    );
    assert_eq!(
        past_all,
        Some(Fetched::Pressure(Status::RequestPressure)),
        "step {step}: every GET place is held"
    );
    assert!(
        report.live_peak >= 30,
        "30 PUTs stand open at once: {report:?}"
    );
    let read = Some((Fetched::Complete, object));
    for peer in 0..5 {
        let complete = gets[peer].iter().filter(|got| **got == read).count();
        let published = puts[peer].iter().flatten();
        let published = published
            .filter(|end| **end == UploadOutcome::Published)
            .count();
        assert_eq!((complete, published), (asked(peer), PUTS), "client {peer}");
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Shared {
    hot: (usize, usize),
    quiet: (usize, [usize; 4]),
    past: usize,
    sent: (usize, Option<GetRefused>),
    served: [usize; 5],
    again: (usize, usize),
}

fn one_hot_client_beside_four() -> Shared {
    const HOT: usize = 76;
    const FLOOR: usize = 13;
    SLOTS.set(Some(96));
    let (config, plan) = stated(5);
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let asked = |peer| if peer == 0 { HOT + 1 } else { FLOOR };
    let mut gets: Vec<Vec<Got>> = (0..5).map(|peer| vec![None; asked(peer)]).collect();
    let mut fetches: Vec<Vec<Fetch>> = (0..5).map(|peer| vec![None; asked(peer)]).collect();
    let (mut again, mut refetches) = (vec![vec![None; HOT + 1]], vec![vec![None; HOT + 1]]);
    let (mut past, mut past_fetch, mut burst) = (vec![None], vec![None], Vec::new());
    let (mut seed, mut step, mut rounds, mut since) = (None, 0, 0_u64, 0_u64);
    let mut seen = Shared {
        hot: (0, 0),
        quiet: (0, [0; 4]),
        past: 0,
        sent: (0, None),
        served: [0; 5],
        again: (0, 0),
    };
    let read = (Fetched::Complete, object.clone());
    let refused = |gets: &[Got]| {
        let ended = gets.iter().flatten();
        let pressure = Fetched::Pressure(Status::RequestPressure);
        ended.filter(|(end, _)| *end == pressure).count()
    };
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        since += 1;
        let (now, control) = (round.now, round.control);
        let standing = control.accepted(Operation::Read) - control.delivered(Operation::Read);
        let clients = &mut *round.clients;
        match step {
            0 => {
                let seeded = put(&mut clients[0], &mut seed, (object_key(1), 0), &object, now).0;
                if seeded == Some(UploadOutcome::Published) {
                    round.pace.set(u64::MAX);
                    (step, since) = (1, 0);
                }
            }
            1 => {
                read_each(clients, (&mut gets, &mut fetches), &[0], now);
                if since == 300 {
                    seen.hot = (standing, refused(&gets[0]));
                    (step, since) = (2, 0);
                }
            }
            2 => {
                read_each(clients, (&mut gets, &mut fetches), &[1, 2, 3, 4], now);
                if since == 300 {
                    seen.quiet = (
                        standing,
                        std::array::from_fn(|peer| refused(&gets[peer + 1])),
                    );
                    (step, since) = (3, 0);
                }
            }
            3 => {
                if past[0].is_none() {
                    past[0] = get(&mut clients[1], &mut past_fetch[0], object_key(1), now);
                }
                if since == 300 {
                    seen.past = refused(&past);
                    while seen.sent.1.is_none() {
                        match clients[0].get(object_key(1), 1 << 16, 1 << 20, now, 2_000_000) {
                            Ok(id) => burst.push(id),
                            Err(refused) => seen.sent = (burst.len(), Some(refused)),
                        }
                    }
                    round.pace.set(1);
                    (step, since) = (4, 0);
                }
            }
            4 => {
                read_each(clients, (&mut gets, &mut fetches), &[0, 1, 2, 3, 4], now);
                burst.retain(|id| clients[0].outcome(*id).is_none() || !clients[0].retire(*id));
                let ended = burst.is_empty() && gets.iter().flatten().all(Option::is_some);
                if ended && standing == 0 && since > 300 {
                    round.pace.set(u64::MAX);
                    (step, since) = (5, 0);
                }
            }
            _ => {
                read_each(clients, (&mut again, &mut refetches), &[0], now);
                if since == 300 {
                    seen.again = (standing, refused(&again[0]));
                    round.pace.set(1);
                }
                let ended = since > 300 && again[0].iter().all(Option::is_some);
                round.stop.store(ended, Ordering::Relaxed);
            }
        }
        if rounds == 40_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (5, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped, "step {step} of {rounds} rounds");
    seen.served = std::array::from_fn(|peer| {
        let ended = gets[peer].iter().flatten();
        ended.filter(|got| **got == read).count()
    });
    seen
}

#[test]
fn one_hot_client_of_five_holds_its_floor_and_the_rest_and_a_quiet_one_finds_its_whole_floor() {
    assert_eq!(
        one_hot_client_beside_four(),
        Shared {
            hot: (76, 1),
            quiet: (128, [0; 4]),
            past: 1,
            sent: (6, Some(GetRefused::RequestPressure)),
            served: [76, 13, 13, 13, 13],
            again: (76, 1),
        },
        "an even split of the 128 GETs holds 25 of the hot client's, and one count of 128 leaves the four \
         quiet clients 51 of their 52"
    );
}
