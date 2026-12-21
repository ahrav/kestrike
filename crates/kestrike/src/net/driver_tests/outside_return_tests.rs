//! The probe measures the delay from an owner's relaunch at the same address to the first answered GET.
//!
//! The stream submits GETs to the driver at a fixed interval before, during and after the outage.

use super::{
    OPEN_US, PASS_OVER_DOWN, POLICY, POLICY_OF, ROUND_US, SIZES, Scene, Sizes, scene_of, slot_zero,
};
use crate::net::driver::{
    Action, Bounds, OperationId, Outcome, Record, Request, SessionPolicy, Signal, Standing, Submit,
    Taken, decide,
};
use crate::net::frame::Status;
use crate::net::owner_tests::{client_config, key};

const TABLE_ENTRIES: u32 = 32;

#[derive(Debug, Clone, Copy)]
struct Get {
    asked_us: u64,
    admitted_us: Option<u64>,
    decided_us: u64,
    outcome: Outcome,
    status: Option<Status>,
}

struct Stream {
    spacing_us: u64,
    wait_us: u64,
    next_us: u64,
    pending: Vec<(OperationId, u64)>,
    gets: Vec<Get>,
    refused_busy_us: Vec<u64>,
}

impl Stream {
    fn new(spacing_us: u64, wait_us: u64) -> Self {
        Self {
            spacing_us,
            wait_us,
            next_us: 0,
            pending: Vec::new(),
            gets: Vec::new(),
            refused_busy_us: Vec::new(),
        }
    }

    fn step(&mut self, scene: &mut Scene<'_, '_>, asking: bool) {
        let now = scene.now();
        if asking && now >= self.next_us {
            self.next_us = now + self.spacing_us;
            let room = (scene.limits.metadata_cap + scene.limits.body_cap) as usize;
            let submit = Submit {
                key: key(7),
                request: Request::Get,
                intended_us: now.saturating_sub(2),
                attempted_us: now.saturating_sub(1),
                deadline_us: now + self.wait_us,
                buffer: vec![0; room].into(),
            };
            match scene.counted(|driver| driver.submit(submit, now)) {
                Ok(id) => self.pending.push((id, now)),
                Err(_) => self.refused_busy_us.push(now),
            }
        }
        scene.round();
        let mut at = 0;
        while at < self.pending.len() {
            let (id, asked_us) = self.pending[at];
            if let Taken::Done(terminal) = scene.take(id) {
                self.gets.push(Get {
                    asked_us,
                    admitted_us: terminal.admitted_us,
                    decided_us: terminal.decided_us,
                    outcome: terminal.outcome,
                    status: terminal.status,
                });
                let _ = self.pending.swap_remove(at);
            } else {
                at += 1;
            }
        }
    }

    fn settle(&mut self, scene: &mut Scene<'_, '_>) {
        for _ in 0..200_000 {
            if self.pending.is_empty() {
                return;
            }
            self.step(scene, false);
        }
        panic!("the stream's gets end");
    }
}

#[derive(Debug)]
struct Read {
    kill_us: u64,
    launch_us: u64,
    activated_us: u64,
    first_answer_us: u64,
    hellos_after_kill: Vec<u64>,
    gets_after_kill: Vec<Get>,
    busy_after_kill: usize,
}

#[derive(Debug, Clone, Copy)]
struct Form {
    policy: SessionPolicy,
    spacing_us: u64,
    wait_us: u64,
    pass_over_down: Option<u64>,
}

struct Reset;

impl Drop for Reset {
    fn drop(&mut self) {
        POLICY_OF.set(None);
        PASS_OVER_DOWN.set(None);
    }
}

fn ceiling(opening_times: u64) -> SessionPolicy {
    SessionPolicy {
        backoff_ceiling_us: opening_times * OPEN_US,
        silence_floor_us: POLICY.silence_floor_us,
    }
}

fn run(dark_us: u64, form: Form) -> Read {
    POLICY_OF.set(Some(form.policy));
    PASS_OVER_DOWN.set(form.pass_over_down);
    let _reset = Reset;
    let mut read = None;
    let sizes = Sizes {
        entries: TABLE_ENTRIES,
        ..SIZES
    };
    scene_of(0x0B68, slot_zero, &[], sizes, 1, |mut scene| {
        scene.open(1);
        let mut stream = Stream::new(form.spacing_us, form.wait_us);
        let served_until_us = scene.now() + 2 * OPEN_US;
        while scene.now() < served_until_us {
            stream.step(&mut scene, true);
        }
        stream.settle(&mut scene);
        let served = stream.gets.len();
        let answered = |get: &Get| get.outcome == Outcome::Missing;
        assert!(
            served > 0 && stream.gets.iter().all(answered),
            "premise: the first owner answers each get"
        );
        let (hellos, busy) = (scene.hellos.len(), stream.refused_busy_us.len());
        scene.kill();
        let kill_us = scene.now();
        stream.next_us = kill_us;
        while scene.now() < kill_us + dark_us {
            stream.step(&mut scene, true);
        }
        scene.launch();
        let launch_us = scene.now();
        let limit_us = launch_us + form.policy.backoff_ceiling_us + form.wait_us + 20 * OPEN_US;
        let (mut activated_us, mut first_answer_us) = (None, None);
        while first_answer_us.is_none() {
            assert!(scene.now() < limit_us, "the driver is answered again");
            let round_us = scene.now();
            stream.step(&mut scene, true);
            if activated_us.is_none() && scene.driver.session_generation(0) == 2 {
                activated_us = Some(round_us);
            }
            let decided = stream.gets[served..].iter().filter(|get| answered(get));
            first_answer_us = decided.map(|get| get.decided_us).min();
        }
        stream.settle(&mut scene);
        read = Some(Read {
            kill_us,
            launch_us,
            activated_us: activated_us.expect("an answer follows an activation"),
            first_answer_us: first_answer_us.expect("the loop ended on an answer"),
            hellos_after_kill: scene.hellos[hellos..].to_vec(),
            gets_after_kill: stream.gets[served..].to_vec(),
            busy_after_kill: stream.refused_busy_us.len() - busy,
        });
    });
    read.expect("the scene ran")
}

fn next_hello_us(policy: SessionPolicy, first_hello_us: u64, launch_us: u64) -> u64 {
    let client = client_config(0);
    let bounds = Bounds::new(policy, &client).expect("the policy's bounds");
    let mut record = Record {
        generation: 1,
        failed: 0,
        standing: Standing::Opening {
            began_us: first_hello_us - ROUND_US,
        },
    };
    let mut start_us = first_hello_us;
    loop {
        for resend in 0..=u64::from(client.bootstrap_attempts) {
            let hello_us = start_us + resend * client.bootstrap_retry_us;
            if hello_us >= launch_us {
                return hello_us;
            }
        }
        let (down, _) = decide(&bounds, record, Signal::Failed, start_us + OPEN_US);
        let Standing::Down { next_open_us } = down.standing else {
            panic!("a failed opening leaves the record down");
        };
        let (opening, action) = decide(&bounds, down, Signal::Tick, next_open_us);
        assert_eq!(action, Some(Action::Open));
        record = opening;
        start_us = next_open_us + ROUND_US;
    }
}

impl Read {
    fn first_hello_us(&self) -> u64 {
        self.hellos_after_kill[0]
    }

    fn hello_lag_us(&self) -> u64 {
        let reached = self.hellos_after_kill.iter().copied();
        let reached = reached.filter(|hello_us| *hello_us >= self.launch_us);
        reached.min().expect("a HELLO reaches the new owner") - self.launch_us
    }

    fn trains(&self) -> usize {
        let retry_us = client_config(0).bootstrap_retry_us;
        let hellos = &self.hellos_after_kill;
        let begins = |at: &usize| *at == 0 || hellos[*at] - hellos[*at - 1] > retry_us;
        (0..hellos.len()).filter(begins).count()
    }
}

fn summary(read: &Read) -> String {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for get in &read.gets_after_kill {
        if get.asked_us >= read.activated_us {
            continue;
        }
        let name = format!("{:?}/{:?}", get.outcome, get.status);
        let waited_us = get.decided_us - get.asked_us;
        groups.entry(name).or_default().push(waited_us);
    }
    let mut text = String::new();
    for (name, mut waits) in groups {
        waits.sort_unstable();
        let (least, middle, most) = (waits[0], waits[waits.len() / 2], waits[waits.len() - 1]);
        let (count, sum) = (waits.len(), waits.iter().sum::<u64>());
        text.push_str(&format!(
            " {name}:n={count},wait_us={least}/{middle}/{most},sum_us={sum}"
        ));
    }
    text
}

#[test]
fn outside_probe_the_driver_behind_an_owner_relaunched_after_an_outage() {
    if std::env::var_os("OUTSIDE_RETURN").is_none() {
        return;
    }
    let streams = [(1_000, 20_000), (10_000, 20_000), (1_000, 1_000_000)];
    let darks = [
        0, 1, 2, 3, 4, 5, 6, 8, 10, 12, 16, 20, 30, 40, 60, 80, 120, 160, 240, 400,
    ];
    for pass_over_down in [None, Some(OPEN_US)] {
        for (spacing_us, wait_us) in streams {
            for opening_times in [1, 4, 16, 64, 256] {
                for dark in darks {
                    let form = Form {
                        policy: ceiling(opening_times),
                        spacing_us,
                        wait_us,
                        pass_over_down,
                    };
                    let read = run(dark * OPEN_US, form);
                    let expected =
                        next_hello_us(form.policy, read.first_hello_us(), read.launch_us);
                    let waited: u64 = (read.gets_after_kill.iter())
                        .filter(|get| get.asked_us < read.activated_us)
                        .map(|get| get.decided_us - get.asked_us)
                        .sum();
                    let asked = (read.gets_after_kill.iter())
                        .filter(|get| get.asked_us < read.activated_us)
                        .count();
                    println!(
                        "OUTSIDE_RETURN pass_over_down={pass_over_down:?} spacing_us={spacing_us} wait_us={wait_us} \
                         ceiling_us={} dark_us={} detect_us={} trains={} hellos={} hello_lag_us={} \
                         expected_hello_lag_us={} activated_lag_us={} answer_lag_us={} asked={asked} \
                         waited_us={waited} busy={} gets:{}",
                        form.policy.backoff_ceiling_us,
                        dark * OPEN_US,
                        read.first_hello_us() - read.kill_us,
                        read.trains(),
                        read.hellos_after_kill.len(),
                        read.hello_lag_us(),
                        expected - read.launch_us,
                        read.activated_us - read.launch_us,
                        read.first_answer_us - read.launch_us,
                        read.busy_after_kill,
                        summary(&read),
                    );
                }
            }
        }
    }
}

#[test]
fn outside_probe_the_closed_form_over_restart_times() {
    if std::env::var_os("OUTSIDE_RETURN").is_none() {
        return;
    }
    let detect_us = 20_100;
    let restarts_us: [u64; 8] = [
        167_050,
        370_160,
        4_887_982,
        13_953_058,
        14_300_000,
        17_200_000,
        60_000_000,
        600_000_000,
    ];
    for opening_times in [1, 4, 40, 400, 2_400, 144_000] {
        let policy = ceiling(opening_times);
        for restart_us in restarts_us {
            let lag = |dark_us: u64| next_hello_us(policy, detect_us, dark_us) - dark_us;
            let (low_us, high_us) = (restart_us * 4 / 5, restart_us * 5 / 4);
            let step_us = ((high_us - low_us) / 2_000).max(ROUND_US);
            let (mut count, mut sum, mut most, mut least) = (0_u64, 0_u128, 0, u64::MAX);
            let mut dark_us = low_us;
            while dark_us <= high_us {
                let lag_us = lag(dark_us);
                count += 1;
                sum += u128::from(lag_us);
                most = most.max(lag_us);
                least = least.min(lag_us);
                dark_us += step_us;
            }
            println!(
                "OUTSIDE_FORM ceiling_us={} restart_us={restart_us} lag_at_us={} window_us={low_us}..{high_us} \
                 points={count} least_us={least} mean_us={} most_us={most}",
                policy.backoff_ceiling_us,
                lag(restart_us),
                sum / u128::from(count),
            );
        }
        let (points, mut sum, mut most) = (20_000_u32, 0.0_f64, 0.0_f64);
        for point in 0..points {
            let exponent = 4.0 * f64::from(point) / f64::from(points);
            let dark_us = (100_000.0 * 10.0_f64.powf(exponent)) as u64;
            let lag_us = next_hello_us(policy, detect_us, dark_us) - dark_us;
            let share = lag_us as f64 / dark_us as f64;
            sum += share;
            most = most.max(share);
        }
        println!(
            "OUTSIDE_SHARE ceiling_us={} outages_us=100000..1000000000 points={points} mean_share={:.4} \
             most_share={most:.4}",
            policy.backoff_ceiling_us,
            sum / f64::from(points),
        );
    }
}

const STREAM: Form = Form {
    policy: POLICY,
    spacing_us: 1_000,
    wait_us: 20_000,
    pass_over_down: None,
};

#[test]
fn a_driver_reaches_a_relaunched_owner_at_the_hello_its_policy_schedules() {
    for opening_times in [1, 4, 64] {
        for dark in [0, 1, 3, 7, 12, 40] {
            let form = Form {
                policy: ceiling(opening_times),
                ..STREAM
            };
            let read = run(dark * OPEN_US, form);
            let expected = next_hello_us(form.policy, read.first_hello_us(), read.launch_us);
            assert_eq!(
                (read.launch_us + read.hello_lag_us(), read.activated_us),
                (expected, expected + 2 * ROUND_US),
                "{opening_times} opening times, dark for {dark}"
            );
        }
    }
}

#[test]
fn the_lag_behind_a_relaunch_follows_the_outage_up_to_the_backoff_ceiling() {
    let dark_us = 40 * OPEN_US;
    let lag_us = |opening_times| {
        let form = Form {
            policy: ceiling(opening_times),
            ..STREAM
        };
        run(dark_us, form).hello_lag_us()
    };
    let (floor, fixtures, high) = (lag_us(1), lag_us(4), lag_us(256));
    assert!(floor <= OPEN_US + 2 * ROUND_US, "{floor}");
    assert!(fixtures <= 5 * OPEN_US, "{fixtures}");
    assert_eq!(high, 745_700);
    assert!(high > dark_us / 2 && high < 256 * OPEN_US);
}

fn asked_while_dark(read: &Read) -> impl Iterator<Item = &Get> {
    let tripped_us = read.first_hello_us() + OPEN_US + 2 * ROUND_US;
    (read.gets_after_kill.iter()).filter(move |get| {
        get.asked_us >= tripped_us && get.asked_us + STREAM.wait_us < read.launch_us
    })
}

#[test]
fn each_get_of_an_outage_waits_for_its_deadline() {
    let read = run(40 * OPEN_US, STREAM);
    let asked: Vec<_> = asked_while_dark(&read).collect();
    assert_eq!(asked.len(), 934);
    for get in asked {
        assert_eq!(
            (get.outcome, get.decided_us - get.asked_us),
            (Outcome::Expired, STREAM.wait_us),
            "{get:?}"
        );
        assert!(get.admitted_us.is_some(), "{get:?}");
    }
    assert_eq!(read.busy_after_kill, 0);
}

#[test]
fn a_pass_over_of_an_endpoint_that_reads_down_ends_all_but_its_trial_gets_at_once() {
    let form = Form {
        pass_over_down: Some(OPEN_US),
        ..STREAM
    };
    let (read, present) = (run(40 * OPEN_US, form), run(40 * OPEN_US, STREAM));
    let asked: Vec<_> = asked_while_dark(&read).collect();
    assert_eq!(asked.len(), 934);
    for get in &asked {
        let ended = (get.outcome, get.decided_us - get.asked_us);
        match get.admitted_us {
            Some(_) => assert_eq!(ended, (Outcome::Expired, STREAM.wait_us), "{get:?}"),
            None => assert_eq!(ended, (Outcome::OwnerUnavailable, 0), "{get:?}"),
        }
    }
    let trials: Vec<_> = (asked.iter())
        .filter(|get| get.admitted_us.is_some())
        .map(|get| get.asked_us)
        .collect();
    assert_eq!(trials.len(), 37);
    assert!(trials.windows(2).all(|pair| pair[1] - pair[0] == OPEN_US));
    assert_eq!(
        (read.hello_lag_us(), &read.hellos_after_kill),
        (present.hello_lag_us(), &present.hellos_after_kill)
    );
}
