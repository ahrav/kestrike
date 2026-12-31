//! The plan divides GET and PUT capacity among configured clients.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::Ordering;

use super::{
    AskedTwice, CLASSED_KEYS, LIMITS, PUTS as PUTS_REPORT, Peer, QUEUE, ROUND_US, Round, SLOTS,
    SOURCES, Upload, Volume, configured, cpus, get, hdd_puts, lab, mapped, object_key, planned,
    planned_on, put, standing, tenure, turning_key, uploads,
};
use crate::bind::DeviceKind;
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::plan::{FULL_UPLOADS, Plan, Refused, lowered};
use crate::host::recover::Role;
use crate::net::link::LinkEnd;
use crate::net::{
    Client, GetRefused, Outcome as Fetched, OwnerConfig, RequestId, Status, UploadOutcome,
};
use crate::storage::device::Operation;
use crate::storage::{AttachShape, CacheVersion, DriverGrant, PUTS_MAX, PoolKind, ReportShare};

const _: () = match AttachShape::facts(DeviceKind::Ebs).puts_all {
    Some(all) => assert!(FULL_UPLOADS <= all - PUTS_MAX),
    None => panic!(),
};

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
    let all = hdd_puts();
    let small = (all - 32) / 2;
    let own = 16 + small;
    let rows: [[[u32; 16]; 2]; 5] = [
        [
            [10, 10, 12, 12, 10, 1, 1, 2, 4, 2, 0, 0, 4, 8, 8, 0],
            [8, 8, 12, 12, 4, 1, 1, 2, 4, 2, 0, 0, 4, 8, 6, 4],
        ],
        [
            [
                144, 144, 160, 160, 144, 1, 1, 16, 32, 16, 0, 0, 32, 128, 128, 0,
            ],
            [
                112, 112, 160, 160, 48, 1, 1, 16, 32, 16, 0, 0, 32, 128, 96, 64,
            ],
        ],
        [
            [
                179, 179, 191, 191, 179, 1, 1, 11, 23, 11, 0, 0, 23, 168, 168, 0,
            ],
            [
                137, 137, 191, 191, 53, 1, 1, 11, 23, 11, 0, 0, 23, 168, 126, 84,
            ],
        ],
        [
            [24, 24, 40, 40, 24, 1, 1, 16, 32, 16, 0, 0, 32, 8, 8, 0],
            [22, 22, 40, 40, 18, 1, 1, 16, 32, 16, 0, 0, 32, 8, 6, 4],
        ],
        [
            [
                8 + own,
                8 + own,
                8 + all,
                8 + all,
                8 + own,
                1,
                1,
                own,
                all,
                own,
                all - 32,
                small,
                all,
                8,
                8,
                0,
            ],
            [
                6 + own,
                6 + own,
                8 + all,
                8 + all,
                2 + own,
                1,
                1,
                own,
                all,
                own,
                all - 32,
                small,
                all,
                8,
                6,
                4,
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
fn an_owner_s_ready_states_a_client_s_uploads_on_each_kind_that_takes_fragments_ahead() {
    for ((name, config, kind), ahead) in plans().into_iter().zip([3, 17, 12, 0, 0]) {
        let plan = planned_as(&crowded(config, 2), kind).expect("two clients plan");
        assert_eq!(plan.owner.put.ahead, ahead, "{name}");
    }
    let (_, config, kind) = plans()[2].clone();
    let plan = planned_as(&crowded(config, 16), kind).expect("sixteen clients plan");
    assert_eq!(plan.owner.put.ahead, 2, "nvme at one upload a client");
}

#[test]
fn an_owner_whose_driver_keeps_fewer_commands_states_the_uploads_of_its_lower_shape() {
    let (_, config, _) = plans()[1].clone();
    let plan = planned(&crowded(config, 2)).expect("two clients plan");
    let driver = DriverGrant {
        queue: 32,
        transfer: plan.shaped().shape.buffer_bytes,
        report: Some(ReportShare::of(plan.limits)),
    };
    let kept = AttachShape::derive(Some(DeviceKind::Ebs), &driver, 8_192, &plan.grant());
    let kept = kept.expect("a driver of 32 commands");
    let lower = lowered(plan.owner, &kept, 2).expect("two clients keep a place of each class");
    let puts = |owner: &OwnerConfig| (owner.put.peer_puts, owner.put.ahead);
    assert!(lower.put.peer_puts < 16, "premise: {:?}", lower.put);
    assert_eq!(
        (puts(&plan.owner), puts(&lower)),
        ((16, 17), (lower.put.peer_puts, lower.put.peer_puts + 1))
    );
}

#[test]
fn more_clients_own_half_of_an_even_share_each_and_every_other_get_is_common() {
    let [ebs, stated, nvme, hdd, classed] = plans();
    let all = hdd_puts();
    let small = (all - 32) / 5;
    let own = 6 + small;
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
                4 + own,
                4 + own,
                8 + all,
                8 + all,
                1 + own,
                1,
                1,
                own,
                all,
                own,
                all - 32,
                small,
                all,
                8,
                4,
                3,
            ],
            all - 5 * own,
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
    let plan = standing(&crowded(full, 32)).expect("32 clients plan at the stated rate");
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
    let (config, mut plan) = stated(5);
    plan.owner.put.ahead = 1;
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

fn fast(clients: u8, volume_iops: u64, volume_bytes_per_sec: u64) -> (Config, Plan) {
    let rates = (volume_iops, volume_bytes_per_sec);
    fast_over((CLASSED_KEYS, 4_096), clients, rates)
}

fn fast_over(
    (keys_max, object_bytes): (u64, u64),
    clients: u8,
    (volume_iops, volume_bytes_per_sec): (u64, u64),
) -> (Config, Plan) {
    let config = Config {
        keys_max,
        object_bytes,
        volume_iops: Some(volume_iops),
        volume_bytes_per_sec: Some(volume_bytes_per_sec),
        ..lab().0
    };
    let config = crowded(config, clients);
    let plan = planned(&config).expect("the clients plan at the stated rates");
    (config, plan)
}

#[test]
fn a_session_of_an_ebs_volume_that_outruns_its_owner_holds_a_share_of_128_uploads_beside_its_gets()
{
    const BYTES: u64 = 884_736_000;
    const FULL_BYTES: u64 = 1_416_036_352;
    let rows = [
        (1, 128 + 104, 128),
        (2, 96 + 64, 128),
        (5, 76 + 25, 50),
        (8, 72 + 16, 32),
        (16, 68 + 8, 16),
        (48, 81 + 2, 5),
    ];
    for (clients, slots, places) in rows {
        let owner = fast(clients, 256_000, 4_194_304_000).1.owner;
        assert_eq!(
            (owner.caps.slots, owner.serve.slots, owner.put.peer_puts),
            (slots, slots, places),
            "{clients} clients"
        );
    }
    for (operations, bytes, bound) in [
        (172_856, FULL_BYTES, Some(64)),
        (172_855, FULL_BYTES, Some(32)),
        (172_856, FULL_BYTES - 1, Some(32)),
        (54_000, BYTES, Some(32)),
        (53_999, BYTES, None),
        (54_000, BYTES - 1, None),
    ] {
        let plan = fast(2, operations, bytes).1;
        let gets = plan.shaped().gets;
        let uploads = plan.owner.caps.slots - (gets - (gets / 2).div_ceil(2));
        let places = plan.owner.put.peer_puts;
        assert!(places > 100, "premise: {places} places");
        assert_eq!(
            uploads,
            bound.unwrap_or(places),
            "{operations} operations and {bytes} bytes a second"
        );
    }
}

#[test]
fn a_fast_volume_takes_128_uploads_up_to_an_object_bytes_of_8_128_and_refuses_a_body_one_byte_over_it()
 {
    let rates = (256_000, 4_194_304_000);
    for (object_bytes, bound) in [(8_128, 64), (8_129, 32), (253_888, 32)] {
        let owner = fast_over((CLASSED_KEYS, object_bytes), 2, rates).1.owner;
        assert_eq!(
            owner.caps.slots - owner.follow.peer_followers,
            bound,
            "an owner of objects of up to {object_bytes} bytes"
        );
    }
    let (config, plan) = fast_over((CLASSED_KEYS, 8_128), 2, rates);
    for (body, ended) in [
        (8_128, UploadOutcome::Published),
        (8_129, UploadOutcome::Failed(Status::TooLarge)),
    ] {
        LIMITS.set(Some(config.limits));
        let outcomes = uploads(&plan, config.volume_bytes, (1, body), false);
        LIMITS.set(None);
        assert_eq!(outcomes, [ended], "a body of {body} bytes");
    }
}

#[test]
fn a_session_of_a_fast_volume_with_few_small_places_holds_its_client_s_or_its_share_of_64_uploads()
{
    for (keys, small, clients, uploads) in [
        (400_000, 147, 2, 64),
        (300_000, 98, 2, 49),
        (300_000, 98, 4, 24),
        (300_000, 98, 1, 64),
        (229_312, 64, 2, 32),
        (200_000, 49, 2, 32),
        (200_000, 49, 16, 4),
        (98_240, 0, 2, 24),
    ] {
        let plan = fast_over((keys, 4_096), clients, (256_000, 4_194_304_000)).1;
        assert_eq!(
            plan.shaped().small_puts,
            small,
            "premise: the small places over {keys} keys"
        );
        assert_eq!(
            plan.owner.caps.slots - plan.owner.follow.peer_followers,
            uploads,
            "{keys} keys and {clients} clients"
        );
    }
}

#[test]
fn a_fast_volume_s_driver_that_keeps_48_commands_leaves_a_session_its_share_of_128_uploads() {
    let (_, plan) = fast(2, 256_000, 4_194_304_000);
    let driver = DriverGrant {
        queue: 48,
        transfer: plan.shaped().shape.buffer_bytes,
        report: Some(ReportShare::of(plan.limits)),
    };
    let kept = AttachShape::derive(Some(DeviceKind::Ebs), &driver, 8_192, &plan.grant());
    let kept = kept.expect("a driver of 48 commands");
    let lower = lowered(plan.owner, &kept, 2).expect("two clients keep a place of each class");
    assert!(lower.put.peer_puts > 100, "premise: {:?}", lower.put);
    assert_eq!(
        lower.caps.slots,
        kept.gets - (kept.gets / 2).div_ceil(2) + 64
    );
    assert_eq!((plan.owner.put.ahead, lower.put.ahead), (65, 65));
}

fn published_beside_gets(offered: usize) -> (u64, Vec<UploadOutcome>) {
    const GETS: usize = 64;
    const ROUNDS: u64 = 10_000;
    let (config, plan) = fast(2, 256_000, 4_194_304_000);
    let volume = Volume::fresh(&plan, config.volume_bytes);
    SLOTS.set(Some(256));
    SOURCES.set(Some(offered as u32 + 1));
    LIMITS.set(Some(config.limits));
    let object = vec![0x5A_u8; 4_096];
    let mut fetches: Vec<Vec<Fetch>> = vec![vec![None; GETS]; 2];
    let mut uploads: Vec<Vec<(Upload, u32)>> = vec![vec![(None, 0); offered]; 2];
    let (mut seed, mut seeded, mut next) = (None, false, 0_u32);
    let (mut from, mut published, mut ended) = (None::<u64>, 0_u64, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        if !seeded {
            let named = (object_key(1), 0);
            seeded = put(&mut round.clients[0], &mut seed, named, &object, now)
                .0
                .is_some();
            return;
        }
        if now >= *from.get_or_insert(now) + ROUNDS * ROUND_US {
            round.stop.store(true, Ordering::Relaxed);
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for _ in 0..8 {
                client.poll(now);
            }
            for fetch in &mut fetches[peer] {
                if let Some((outcome, _)) = get(client, fetch, object_key(1), now) {
                    assert_eq!(outcome, Fetched::Complete);
                    get(client, fetch, object_key(1), now);
                }
            }
            for (upload, name) in &mut uploads[peer] {
                for _ in 0..3 {
                    if upload.is_none() {
                        next += 1;
                        *name = next;
                    }
                    let end = upload.and_then(|(id, _, _)| Some((id, client.put_outcome(id)?)));
                    if let Some((id, end)) = end {
                        if client.retire(id) {
                            *upload = None;
                            match end {
                                UploadOutcome::Published => published += 1,
                                end => ended.push(end),
                            }
                        }
                    } else if held(client, upload, (turning_key(*name), 4_096), now)
                        && let Some((id, _, supplied @ 0)) = upload
                        && client.supply(*id, 0, &object).is_ok()
                    {
                        *supplied = 1;
                    }
                }
            }
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, true), script);
    SLOTS.set(None);
    SOURCES.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    (published, ended)
}

#[test]
fn clients_that_offer_128_uploads_each_to_a_fast_volume_publish_as_many_as_with_64_and_none_is_refused()
 {
    let _memory = super::holding_mib(540);
    let (held, _) = published_beside_gets(64);
    let (offered, ended) = published_beside_gets(128);
    assert_eq!(
        ended,
        [],
        "an upload past the session's slots waits at its client"
    );
    assert!(
        100 * offered >= 95 * held,
        "{offered} published with 128 offered by each client, {held} with 64"
    );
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

#[test]
fn a_lone_client_holds_every_get_place_beside_its_puts_and_again_at_once_behind_its_hits() {
    const GETS: usize = 128;
    const PUTS: usize = 16;
    SLOTS.set(Some(160));
    let (config, plan) = stated(1);
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let mut uploads: Vec<Vec<Upload>> = vec![vec![None; PUTS]];
    let (mut seed, mut burst) = (None, Vec::new());
    let mut seen: Vec<(usize, usize)> = Vec::new();
    let (mut step, mut rounds, mut standing, mut served) = (0, 0_u64, 0, 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let (now, control) = (round.now, round.control);
        let client = &mut round.clients[0];
        if step == 0 {
            let seeded = put(client, &mut seed, (object_key(1), 0), &object, now).0;
            step += u8::from(seeded == Some(UploadOutcome::Published));
        } else if step == 1 {
            let len = object.len() as u32;
            step += u8::from(held_each(
                round.clients,
                &mut uploads,
                (&[0], PUTS),
                len,
                now,
            ));
        } else if seen.len() == 2 {
            round.stop.store(true, Ordering::Relaxed);
        } else if step == 2 {
            round.pace.set(u64::MAX);
            while burst.len() < GETS
                && let Ok(id) = client.get(object_key(1), 1 << 16, 1 << 20, now, 2_000_000)
            {
                burst.push(id);
            }
            (step, rounds, served) = (3, 0, 0);
        } else if rounds == 300 {
            standing = control.accepted(Operation::Read) - control.delivered(Operation::Read);
            round.pace.set(1);
        } else if rounds > 300 {
            burst.retain(|id| {
                let end = client.outcome(*id);
                if end == Some(Fetched::Complete) {
                    served += 1;
                }
                end.is_none() || !client.retire(*id)
            });
            if burst.is_empty() {
                seen.push((standing, served));
                step = 2;
            }
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        seen,
        [(GETS, GETS); 2],
        "in each of two bursts, the reads that stood at the device at once and the GETs served"
    );
}

/// One client of an owner that starts over a rated `ebs` volume holds 32 hits on 32 keys at once, and each
/// ends with the bytes of its own key.
///
/// The plan is the one a start gives ([`Plan::starting`]) the lab configuration where it states 16,000
/// operations and 4,194,304,000 bytes a second over a mapped `ebs` device: a table of 96 commands with 70
/// GETs. The configuration names two clients, so the one that asks holds the 18 places it owns and 14 of the
/// 34 common ones. While the device answers no command, each of the 32 reads stands at it and no hit has
/// ended. Once it answers, each request ends `Complete` with its key's object, 1,024 bytes of the key's
/// number. An owner that gave a hit the range of another key's object while that object's read was out would
/// still serve a burst on one key. Here such a hit ends without its key's bytes: `Missing` where the read's
/// header check finds the other key, and with the other key's bytes where no check did.
///
/// The case shows the derived plan under the serving gate over the simulated driver. It is no run on a
/// device.
#[test]
fn one_client_of_a_rated_start_holds_32_hits_on_32_keys_at_once_and_each_ends_with_its_key_s_bytes()
{
    const HITS: usize = 32;
    SLOTS.set(Some(HITS as u32));
    let config = Config {
        volume_iops: Some(16_000),
        volume_bytes_per_sec: Some(4_194_304_000),
        ..lab().0
    };
    LIMITS.set(Some(config.limits));
    let ebs = mapped(DeviceKind::Ebs);
    let plan = Plan::starting(&config, cpus(), Some(&ebs));
    let plan = plan.expect("a start plans both stated rates over ebs");
    let owner = &plan.owner;
    assert_eq!(
        (plan.depth(), plan.shaped().gets, plan.shaped().puts),
        (96, 70, 23)
    );
    assert_eq!(
        (owner.peer_requests - owner.put.peer_puts, owner.common_gets),
        (18, 34),
        "the GET places one of the two clients owns and the common ones"
    );
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = |key: usize| vec![key as u8; 1024];
    let (mut seed, mut seeded) = (None, 0);
    let mut asked = Vec::new();
    let mut fetches: Vec<Fetch> = Vec::new();
    let mut gots: Vec<Got> = vec![None; HITS];
    let (mut rounds, mut held) = (0_u64, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        let (now, control) = (round.now, round.control);
        let client = &mut round.clients[0];
        if seeded < HITS {
            let named = (object_key(seeded as u8 + 1), 0);
            let published = put(client, &mut seed, named, &object(seeded + 1), now).0;
            seeded += usize::from(published == Some(UploadOutcome::Published));
        } else if asked.is_empty() {
            round.pace.set(u64::MAX);
            for key in 1..=HITS as u8 {
                asked.push(client.get(object_key(key), 1 << 16, 1 << 20, now, 2_000_000));
            }
            fetches = (asked.iter().flatten())
                .map(|id| Some((*id, Vec::new())))
                .collect();
        } else if held.is_none() {
            rounds += 1;
            if rounds == 300 {
                let standing =
                    control.accepted(Operation::Read) - control.delivered(Operation::Read);
                let ended = (fetches.iter().flatten())
                    .filter(|(id, _)| client.outcome(*id).is_some())
                    .count();
                held = Some((standing, ended));
                round.pace.set(1);
            }
        } else {
            for (key, (got, fetch)) in gots.iter_mut().zip(&mut fetches).enumerate() {
                if got.is_none() {
                    *got = get(client, fetch, object_key(key as u8 + 1), now);
                }
            }
            let ended = gots.iter().flatten().count();
            round.stop.store(ended == fetches.len(), Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        asked.iter().filter(|sent| sent.is_ok()).count(),
        HITS,
        "the client's table refuses none of the 32: {asked:?}"
    );
    assert_eq!(
        held,
        Some((HITS, 0)),
        "the reads that stood at the device at once, and the hits that had ended beside them"
    );
    for (key, got) in gots.iter().enumerate() {
        let (outcome, bytes) = got.as_ref().expect("the tenure stops behind the last end");
        assert_eq!(
            (*outcome, bytes.len(), bytes.first()),
            (Fetched::Complete, 1024, Some(&(key as u8 + 1))),
            "the hit on key {}: its end, its length and its first byte",
            key + 1
        );
        assert!(*bytes == object(key + 1), "the hit on key {}", key + 1);
    }
}

#[test]
fn a_client_that_comes_while_the_other_holds_every_get_place_it_may_has_its_first_read_at_the_device_at_once()
 {
    const REACHED: usize = 96;
    SLOTS.set(Some(160));
    let (config, plan) = stated(2);
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut seed, mut busy, mut first) = (None, Vec::new(), None);
    let (mut step, mut rounds) = (0, 0_u64);
    let mut standing = Vec::new();
    let mut ends = Vec::new();
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let (now, control) = (round.now, round.control);
        let reads = control.accepted(Operation::Read) - control.delivered(Operation::Read);
        let mut ask =
            |peer: usize| round.clients[peer].get(object_key(1), 1 << 16, 1 << 20, now, 2_000_000);
        if step == 0 {
            let client = &mut round.clients[0];
            let seeded = put(client, &mut seed, (object_key(1), 0), &object, now).0;
            step += u8::from(seeded == Some(UploadOutcome::Published));
        } else if step == 1 {
            round.pace.set(u64::MAX);
            while let Ok(id) = ask(0) {
                busy.push(id);
            }
            (step, rounds) = (2, 0);
        } else if step == 2 && rounds == 300 {
            standing.push(reads);
            first = Some(ask(1).expect("the second client has a slot"));
            (step, rounds) = (3, 0);
        } else if step == 3 && rounds == 20 {
            standing.push(reads);
            round.pace.set(1);
            step = 4;
        } else if step == 4 {
            let client = &mut round.clients[0];
            busy.retain(|id| match client.outcome(*id) {
                Some(end) => {
                    ends.push(end == Fetched::Complete);
                    !client.retire(*id)
                }
                None => true,
            });
            let served =
                first.is_some_and(|id| round.clients[1].outcome(id) == Some(Fetched::Complete));
            round
                .stop
                .store(busy.is_empty() && served, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        standing,
        [REACHED, REACHED + 1],
        "reads at the device ahead of the second client and behind it"
    );
    let served = ends.iter().filter(|served| **served).count();
    assert_eq!(
        (served, ends.len() > REACHED),
        (REACHED, true),
        "the first client asked for more and was served its own places and the common ones"
    );
}
