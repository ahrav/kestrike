//! The plan divides GET and PUT capacity among configured clients.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::Ordering;

use super::{
    AskedTwice, CLASSED_KEYS, LIMITS, PUTS as PUTS_REPORT, Peer, QUEUE, ROUND_US, Round, SLOTS,
    SOURCES, Upload, Volume, configured, get, lab, object_key, planned, planned_on, put, standing,
    tenure, turning_key,
};
use crate::bind::DeviceKind;
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::plan::{Plan, Refused, lowered};
use crate::host::recover::Role;
use crate::net::link::LinkEnd;
use crate::net::{
    Client, GetRefused, Outcome as Fetched, OwnerConfig, RequestId, Status, UploadOutcome,
};
use crate::storage::device::Operation;
use crate::storage::{AttachShape, CacheVersion, DriverGrant, PoolKind, ReportShare};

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

fn counts(owner: &OwnerConfig) -> [u32; 15] {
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
fn one_client_and_two_clients_hold_the_halves_of_each_class_on_every_kind() {
    let halves: [([u32; 15], u32); 5] = [
        ([6, 6, 12, 12, 6, 1, 1, 2, 4, 2, 0, 0, 4, 8, 4], 10),
        (
            [80, 80, 160, 160, 80, 1, 1, 16, 32, 16, 0, 0, 32, 128, 64],
            144,
        ),
        (
            [95, 95, 191, 191, 95, 1, 1, 11, 23, 11, 0, 0, 23, 168, 84],
            179,
        ),
        ([20, 20, 40, 40, 20, 1, 1, 16, 32, 16, 0, 0, 32, 8, 4], 24),
        (
            [
                132, 132, 264, 264, 132, 1, 1, 128, 256, 128, 224, 112, 256, 8, 4,
            ],
            136,
        ),
    ];
    for ((name, config, kind), (pair, alone_share)) in plans().into_iter().zip(halves) {
        let two = planned_as(&crowded(config.clone(), 2), kind).expect("two clients plan");
        assert_eq!(counts(&two.owner), pair, "{name}: two clients");
        let one = planned_as(&crowded(config, 1), kind).expect("one client plans");
        let mut alone = pair;
        alone[4] = alone_share;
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
fn more_clients_divide_each_class_and_no_share_takes_what_a_division_leaves_over() {
    let [ebs, stated, nvme, hdd, classed] = plans();
    let rows = [
        (&ebs, 3, [3, 3, 12, 12, 3, 1, 1, 1, 4, 1, 0, 0, 4, 8, 2], 3),
        (&ebs, 4, [3, 3, 12, 12, 3, 1, 1, 1, 4, 1, 0, 0, 4, 8, 2], 0),
        (
            &stated,
            5,
            [31, 31, 160, 160, 31, 1, 1, 6, 32, 6, 0, 0, 32, 128, 25],
            5,
        ),
        (
            &stated,
            32,
            [5, 5, 160, 160, 5, 1, 1, 1, 32, 1, 0, 0, 32, 128, 4],
            0,
        ),
        (
            &nvme,
            5,
            [37, 37, 191, 191, 37, 1, 1, 4, 23, 4, 0, 0, 23, 168, 33],
            6,
        ),
        (
            &hdd,
            8,
            [5, 5, 40, 40, 5, 1, 1, 4, 32, 4, 0, 0, 32, 8, 1],
            0,
        ),
        (
            &classed,
            5,
            [51, 51, 264, 264, 51, 1, 1, 50, 256, 50, 224, 44, 256, 8, 1],
            9,
        ),
    ];
    for ((name, config, kind), clients, expected, over) in rows {
        let plan = planned_as(&crowded(config.clone(), clients), *kind);
        let plan = plan.unwrap_or_else(|refused| panic!("{name}, {clients} clients: {refused}"));
        let owner = &plan.owner;
        assert_eq!(
            counts(owner),
            expected,
            "{name}, {clients} clients: a plan that halved each class would pass the table"
        );
        assert_eq!(
            owner.request_slots - u32::from(clients) * owner.peer_requests,
            over,
            "{name}, {clients} clients: a share rounded up would take a slot of these"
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
    assert_eq!(counts(&plan.owner)[..5], [17, 17, 160, 160, 17]);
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
fn five_clients_past_their_shares_at_once_are_each_refused_one_request_and_served_their_whole_share()
 {
    let _pace = AskedTwice::held();
    assert_eq!(
        five_at_once(26, 5),
        Crowd {
            refused: [(1, 0); 5],
            served: [(25, 5); 5],
            standing: 125,
        },
        "an owner that held the table's 128 GETs alone would refuse 2 of the 130 and serve some client 26"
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
fn five_clients_each_hold_25_gets_and_6_puts_at_once_and_a_place_past_a_share_is_refused_to_its_client_alone()
 {
    const GETS: usize = 25;
    const PUTS: usize = 6;
    SLOTS.set(Some(80));
    let (config, mut plan) = stated(5);
    plan.owner.put.ahead = 1;
    let owner = plan.owner;
    assert_eq!((owner.caps.slots, owner.peer_requests), (31, 31));
    assert_eq!((owner.put.peer_puts, owner.peer_put_reserve), (6, 6));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let len = object.len() as u32;
    let mut uploads: Vec<Vec<Upload>> = vec![vec![None; PUTS]; 5];
    let mut fetches: Vec<Vec<Fetch>> = vec![vec![None; GETS]; 5];
    let mut puts: Vec<Vec<Option<UploadOutcome>>> = vec![vec![None; PUTS]; 5];
    let mut gets: Vec<Vec<Got>> = vec![vec![None; GETS]; 5];
    let (mut seed, mut over_put, mut over_get) = (None, None, None);
    let (mut seventh, mut twenty_sixth, mut past_session) = (None, None, None);
    let (mut step, mut rounds, mut standing) = (0, 0_u64, Vec::new());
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
                    begun.expect("a session of 31 slots has room for a seventh request")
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
                read(clients, &[3]);
                step += u8::from(reads == GETS);
            }
            5 => {
                let client = &mut clients[3];
                let id = *over_get.get_or_insert_with(|| {
                    let sent = client.get(object_key(1), 1 << 16, 1 << 20, now, 2_000_000);
                    sent.expect("a session of 31 slots has room beside 25 GETs and 5 PUTs")
                });
                twenty_sixth = client.outcome(id);
                step += u8::from(twenty_sixth.is_some() && client.retire(id));
            }
            6 => {
                read(clients, &[0, 1, 2, 4]);
                if hold(clients, &[3], PUTS) && reads == 5 * GETS {
                    standing.push(reads);
                    let sent = clients[2].get(object_key(1), 1 << 16, 1 << 20, now, 2_000_000);
                    past_session = sent.err();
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
        twenty_sixth,
        Some(Fetched::Pressure(Status::RequestPressure)),
        "step {step}: a share that took the 3 GETs the division leaves over admits it"
    );
    assert_eq!(
        standing,
        [5 * GETS],
        "step {step} of {rounds} rounds: the device holds a read of each client's 25 GETs at once"
    );
    assert!(
        report.live_peak >= 30,
        "30 PUTs stand open at once: {report:?}"
    );
    assert_eq!(
        past_session,
        Some(GetRefused::RequestPressure),
        "a session of 80 slots would send the 32nd request of a client that asks 80"
    );
    let read = Some((Fetched::Complete, object));
    for peer in 0..5 {
        let complete = gets[peer].iter().filter(|got| **got == read).count();
        let published = puts[peer].iter().flatten();
        let published = published
            .filter(|end| **end == UploadOutcome::Published)
            .count();
        assert_eq!(
            (complete, published),
            (GETS, PUTS),
            "client {peer}: a client that held a place of another's share would leave it one fewer"
        );
    }
}

fn fast(clients: u8, volume_iops: u64, volume_bytes_per_sec: u64) -> (Config, Plan) {
    let config = Config {
        keys_max: CLASSED_KEYS,
        volume_iops: Some(volume_iops),
        volume_bytes_per_sec: Some(volume_bytes_per_sec),
        ..lab().0
    };
    let config = crowded(config, clients);
    let plan = planned(&config).expect("the clients plan at the stated rates");
    (config, plan)
}

#[test]
fn a_session_of_an_ebs_volume_that_outruns_its_owner_holds_a_share_of_64_uploads_beside_its_gets() {
    const BYTES: u64 = 884_736_000;
    let rows = [
        (1, 64 + 64, 128),
        (2, 64 + 32, 128),
        (5, 25 + 12, 50),
        (8, 16 + 8, 32),
        (16, 8 + 4, 16),
        (48, 2 + 1, 5),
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
        (54_000, BYTES, true),
        (53_999, BYTES, false),
        (54_000, BYTES - 1, false),
    ] {
        let plan = fast(2, operations, bytes).1;
        let uploads = plan.owner.caps.slots - plan.shaped().gets / 2;
        let places = plan.owner.put.peer_puts;
        assert!(places > 100, "premise: {places} places");
        assert_eq!(
            uploads,
            if bound { 32 } else { places },
            "{operations} operations and {bytes} bytes a second"
        );
    }
}

#[test]
fn a_fast_volume_s_driver_that_keeps_48_commands_leaves_a_session_its_share_of_64_uploads() {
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
    assert_eq!(lower.caps.slots, kept.gets / 2 + 32);
    assert_eq!((plan.owner.put.ahead, lower.put.ahead), (33, 33));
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
fn clients_that_offer_128_uploads_each_to_a_fast_volume_publish_as_many_as_with_32_and_none_is_refused()
 {
    let _memory = super::holding_mib(470);
    let (held, _) = published_beside_gets(32);
    let (offered, ended) = published_beside_gets(128);
    assert_eq!(
        ended,
        [],
        "an upload past the session's slots waits at its client"
    );
    assert!(
        100 * offered >= 95 * held,
        "{offered} published with 128 offered by each client, {held} with 32"
    );
}
