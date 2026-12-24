use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stamp {
    Later,
    Same,
    Earlier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Entered {
    Ran,
    Full,
    Bare,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Leave {
    at: u64,
    number: u64,
    gone: u64,
    stamp: Stamp,
    bare: bool,
    lacks: u64,
}

#[derive(Debug, Default)]
pub(super) struct Agenda {
    origin_us: u64,
    leaves: Vec<Leave>,
    gone: BTreeMap<u64, (u64, Leave)>,
    boots: BTreeMap<u64, u64>,
    entered: Vec<(u64, u64)>,
}

impl Agenda {
    pub(super) fn booted(&self, number: u64) -> bool {
        self.boots.contains_key(&number)
    }
}

fn agent_booted(number: u64, hosts: u64, boots: u64, leave: Leave) -> Agent {
    let own = host(number);
    let held = |n: &u64| *n != number && leave.lacks & (1 << *n) == 0;
    let peers: Vec<Host> = (1..=hosts).filter(held).map(host).collect();
    let period = NonZeroU64::new(REPORT_PERIOD_US).unwrap();
    let writer = Writer::new(own, &host_key(number), period).unwrap();
    let build = BuildIdentity {
        era: ERA,
        digest: Some([0xB1; 32]),
    };
    let mut boot = boot_of(own);
    boot[..8].copy_from_slice(&boots.to_be_bytes());
    let stamp = match leave.stamp {
        Stamp::Later => 500 + boots,
        Stamp::Same => 500,
        Stamp::Earlier => 400,
    };
    let agent = Agent::new(
        &HostGate::qualified(),
        (own, boot, stamp),
        bounds(),
        keys(own, &peers),
        (writer, build),
    );
    agent.unwrap()
}

impl Mesh {
    pub(super) fn present(&mut self, number: u64, now: u64) -> Option<Entered> {
        let elapsed = now.checked_sub(self.agenda.origin_us).map(|us| us / STEP);
        let leaves = self.agenda.leaves.iter();
        let mut due = leaves.filter(|leave| leave.number == number && Some(leave.at) == elapsed);
        if let Some(leave) = due.next().copied() {
            let back_us = now + leave.gone * STEP;
            self.agenda.gone.insert(number, (back_us, leave));
        }
        let Some(&(back_us, leave)) = self.agenda.gone.get(&number) else {
            return Some(Entered::Ran);
        };
        if now < back_us {
            return None;
        }
        self.agenda.gone.remove(&number);
        let boots = self.agenda.boots.entry(number).or_default();
        *boots += 1;
        let hosts = self.lab.cell.fixture.hosts;
        let agent = agent_booted(number, hosts, *boots, leave);
        self.agents.insert(number, agent);
        self.agenda.entered.push((now, number));
        Some(match leave.bare {
            true => Entered::Bare,
            false => Entered::Full,
        })
    }
}

thread_local! {
    pub(super) static PLANNED: std::cell::RefCell<Vec<Leave>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

impl Mesh {
    pub(super) fn plan_restarts(&mut self) {
        self.agenda.origin_us = self.lab.cell.now_us;
        self.agenda.leaves = PLANNED.take();
    }
}

const SMALL: (u64, u32) = (12, 24);

pub(super) fn leave(at: u64, number: u64, gone: u64) -> Leave {
    Leave {
        at,
        number,
        gone,
        stamp: Stamp::Later,
        bare: false,
        lacks: 0,
    }
}

fn restarts(
    size: (u64, u32),
    leaves: &[Leave],
    faults: &[(usize, Fault)],
    ticks: usize,
) -> (Mesh, u64) {
    PLANNED.set(leaves.to_vec());
    play(size, faults, &[], ticks)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Read {
    moves: Vec<(u32, u64, u64, u64)>,
    bare: usize,
    attaches: usize,
    detaches: usize,
    suspecting: usize,
    rows: usize,
    acts: usize,
}

fn read(mesh: &Mesh, from: u64, twin: &Mesh) -> Read {
    let ticks = mesh.seen.ticks.iter().zip(&twin.seen.ticks);
    let rows = ticks.map(|(a, b)| a.iter().zip(b).filter(|(a, b)| a != b).count());
    let acts = mesh.seen.acts.iter().zip(&twin.seen.acts);
    Read {
        moves: mesh.moves(from),
        bare: mesh.lab.figures.wait_ticks(),
        attaches: mesh.lab.figures.attaches,
        detaches: mesh.lab.figures.detaches,
        suspecting: mesh.seen.repair_turns.len(),
        rows: rows.sum(),
        acts: acts.filter(|(a, b)| a != b).count(),
    }
}

fn busiest(mesh: &Mesh) -> u64 {
    let roles = mesh.lab.roles();
    let both = roles
        .iter()
        .filter(|(_, (owned, named))| owned.len() == 2 && named.len() == 2);
    *both.map(|(number, _)| number).next().unwrap()
}

fn tell(name: &str, mesh: &Mesh, from: u64, twin: &Mesh) -> Read {
    let read = read(mesh, from, twin);
    println!("== {name}: {read:?}");
    let tenths = |at: u64| (at - from) / 100_000;
    let entered = mesh.agenda.entered.iter();
    let entered: Vec<(u64, u64)> = entered.map(|(at, number)| (tenths(*at), *number)).collect();
    let sealed = mesh.seen.sealed.iter().take(6);
    let sealed: Vec<(u64, u64, usize, &str)> = sealed
        .map(|(at, number, entries, missing)| (tenths(*at), *number, *entries, missing.as_str()))
        .collect();
    println!("   entered {entered:?}; first reports of a new boot {sealed:?}");
    let unwell = mesh.seen.health_changes.iter();
    let unwell = unwell.filter(|(_, changes)| changes.iter().any(|(_, healthy)| !healthy));
    let unwell: Vec<(u64, Vec<(u64, bool)>)> = unwell
        .map(|(number, _)| (*number, mesh.health(*number, from)))
        .collect();
    println!(
        "   unwell {unwell:?}; refusals {:?}; repair turns {:?}; missing producers {:?}",
        mesh.seen.kinds, mesh.seen.repair_turns, mesh.seen.missing_reports
    );
    read
}

fn roll(size: (u64, u32), gone: u64, apart: u64) -> Vec<Leave> {
    let hosts = 1..=size.0;
    hosts
        .map(|number| leave(5 + (number - 1) * apart, number, gone))
        .collect()
}

fn rows_of(mesh: &Mesh, shard: u32) -> Vec<(String, usize)> {
    let mut rows: BTreeMap<String, usize> = BTreeMap::new();
    for tick in &mesh.seen.ticks {
        for (_, label) in tick.iter().filter(|(number, _)| *number == shard) {
            *rows.entry(label.clone()).or_default() += 1;
        }
    }
    rows.into_iter().collect()
}

fn turns(mesh: &Mesh) -> (usize, usize) {
    let turns = mesh.seen.repair_turns.values();
    (turns.clone().sum(), turns.copied().max().unwrap_or(0))
}

fn still(read: &Read) -> bool {
    let counts = [read.bare, read.attaches, read.detaches, read.suspecting];
    read.moves.is_empty() && counts == [0; 4] && read.rows == 0 && read.acts == 0
}

fn both(shards: [u32; 2], from: u64, to: u64, tenths: u64) -> Vec<(u32, u64, u64, u64)> {
    shards.map(|shard| (shard, from, to, tenths)).to_vec()
}

const UNKNOWN: &str = "StandbyUnknown, Some(LossUnconfirmed)";

#[test]
fn an_agent_gone_for_four_seconds_moves_nothing_and_five_seconds_move_its_host_s_shards() {
    let (twin, _) = restarts(SMALL, &[], &[], 30);
    assert_eq!(busiest(&twin), 1);
    let roles = twin.lab.roles();
    assert_eq!(roles[&1], (vec![12, 24], vec![1, 13]));
    assert_eq!(roles[&6], (vec![5, 17], vec![6, 18]));
    assert_eq!(roles[&12], (vec![11, 23], vec![12, 24]));
    let one = |number: u64, gone: u64, bare: bool| {
        let leaves = [Leave {
            bare,
            ..leave(5, number, gone)
        }];
        let (mesh, from) = restarts(SMALL, &leaves, &[], 30);
        let name = format!("host {number}'s agent gone {gone} steps, bare {bare}");
        (tell(&name, &mesh, from, &twin), mesh)
    };
    for number in [1, 6, 12] {
        for gone in [0, 1, 4, 8] {
            for bare in [false, true] {
                let (read, mesh) = one(number, gone, bare);
                assert!(still(&read), "host {number}, gone {gone}, bare {bare}");
                let sealed: Vec<(usize, &str)> = (mesh.seen.sealed.iter().take(2))
                    .map(|(.., entries, missing)| (*entries, missing.as_str()))
                    .collect();
                let (none, all) = ("Known { used: 2, limit: 2 }", "Known { used: 0, limit: 2 }");
                let first = if bare { (0, none) } else { (4, all) };
                assert_eq!(sealed, [first, (4, all)], "host {number}, gone {gone}");
            }
        }
    }
    assert!(still(&one(1, 9, false).0));
    assert_eq!(one(6, 9, false).0.moves, both([5, 17], 6, 5, 70));
    assert_eq!(one(12, 9, false).0.moves, both([11, 23], 12, 11, 70));
    for gone in [10, 20, 40] {
        let (read, _) = one(1, gone, false);
        assert_eq!(read.moves, both([12, 24], 1, 12, 70), "gone {gone}");
        let rest = (read.bare, read.attaches, read.detaches, read.suspecting);
        assert_eq!(
            (rest, read.rows, read.acts),
            ((2, 0, 0, 0), 4, 2),
            "gone {gone}"
        );
    }
    let (read, mesh) = one(1, 120, false);
    assert_eq!(read.moves, both([12, 24], 1, 12, 70));
    assert_eq!((read.bare, read.rows, read.acts), (2, 12, 2));
    assert_eq!(
        rows_of(&mesh, 1),
        [(HELD.to_owned(), 28), (UNKNOWN.to_owned(), 2)]
    );
    assert_eq!(rows_of(&mesh, 12).last(), Some(&(UNKNOWN.to_owned(), 2)));
}

#[test]
fn a_boot_stamped_at_or_below_the_last_is_refused_until_its_peers_suspect_the_last() {
    let (twin, _) = restarts(SMALL, &[], &[], 30);
    for stamp in [Stamp::Same, Stamp::Earlier] {
        let mut replays = Vec::new();
        for gone in [0, 2, 4, 6, 8, 9] {
            let leaves = [Leave {
                stamp,
                ..leave(5, 1, gone)
            }];
            let (mesh, from) = restarts(SMALL, &leaves, &[], 30);
            let name = format!("host 1's agent gone {gone} steps, its stamp {stamp:?}");
            let read = tell(&name, &mesh, from, &twin);
            let replayed = mesh.seen.kinds.get("Replay").copied().unwrap_or(0);
            replays.push((gone, replayed, read.moves.len()));
            assert_eq!(still(&read), gone < 9, "{stamp:?}, gone {gone}");
        }
        println!(
            "   {stamp:?}: (steps gone, heartbeats refused as replays, shards moved) {replays:?}"
        );
        let pinned = [
            (0, 44, 0),
            (2, 33, 0),
            (4, 22, 0),
            (6, 11, 0),
            (8, 0, 0),
            (9, 11, 2),
        ];
        assert_eq!(replays, pinned, "{stamp:?}");
    }
}

#[test]
fn each_restart_of_an_agent_gives_a_stopped_owner_process_of_its_host_one_more_grace() {
    let stopped = [(0, Fault::Hush(1, 12))];
    let (twin, from) = restarts(SMALL, &[], &stopped, 60);
    let taken = |tenths| both([12, 24], 1, 12, tenths);
    assert_eq!(twin.moves(from), taken(640));
    assert_eq!(twin.health(1, from), [(600, false), (645, true)]);
    for (at, moved) in [(20, 750), (100, 1150), (119, 1250), (126, 1280)] {
        let (mesh, from) = restarts(SMALL, &[leave(at, 1, 1)], &stopped, 60);
        tell(&format!("one restart at step {at}"), &mesh, from, &twin);
        assert_eq!(mesh.moves(from), taken(moved), "one restart at step {at}");
    }
    let every = |steps: u64| -> Vec<Leave> {
        let count = 1200 / steps;
        (1..=count).map(|n| leave(n * steps, 1, 1)).collect()
    };
    for steps in [40, 118] {
        let (mesh, from) = restarts(SMALL, &every(steps), &stopped, 60);
        tell(
            &format!("a restart every {steps} steps"),
            &mesh,
            from,
            &twin,
        );
        assert_eq!(mesh.moves(from), [], "every {steps} steps");
        assert_eq!(mesh.health(1, from), [], "every {steps} steps");
        assert_eq!(rows_of(&mesh, 12), [(HELD.to_owned(), 60)]);
        let missing = mesh.seen.missing_reports[&1];
        println!("   reports of host 1 with a producer missing: {missing} of 60 ticks");
        assert!(missing >= 59, "every {steps} steps: {missing}");
    }
    let (mesh, from) = restarts(SMALL, &every(130), &stopped, 60);
    assert_eq!(mesh.moves(from), taken(640));
    for (at, moved) in [(100, 635), (121, 650), (127, 690)] {
        let (mesh, from) = restarts(SMALL, &[leave(at, 12, 1)], &stopped, 60);
        tell(
            &format!("the standby's agent restarts at step {at}"),
            &mesh,
            from,
            &twin,
        );
        assert_eq!(
            mesh.moves(from),
            taken(moved),
            "the standby's agent at step {at}"
        );
    }
    let held = [(0, Fault::Hold(1, 12))];
    let (twin, from) = restarts(SMALL, &[], &held, 30);
    assert_eq!(twin.moves(from), taken(40));
    for (at, moved) in [(1, 50), (4, 70), (6, 90)] {
        let (mesh, from) = restarts(SMALL, &[leave(at, 1, 1)], &held, 30);
        assert_eq!(mesh.moves(from), taken(moved), "a held owner, step {at}");
    }
}

#[test]
fn a_roll_of_twelve_agents_moves_no_shard_while_each_is_back_inside_four_seconds() {
    let (twin, _) = restarts(SMALL, &[], &[], 60);
    let rows = [
        ((1, 0), (0, 0, 0, 0)),
        ((1, 2), (0, 0, 0, 0)),
        ((1, 20), (0, 0, 0, 0)),
        ((6, 0), (0, 0, 0, 0)),
        ((6, 2), (0, 0, 0, 0)),
        ((6, 20), (0, 0, 0, 0)),
        ((8, 0), (0, 0, 0, 0)),
        ((8, 2), (0, 0, 0, 0)),
        ((8, 10), (0, 0, 0, 0)),
        ((20, 0), (0, 0, 0, 0)),
        ((8, 1), (0, 7, 0, 0)),
        ((9, 10), (22, 0, 72, 94)),
        ((10, 2), (2, 0, 2, 4)),
        ((12, 2), (2, 12, 2, 4)),
        ((10, 10), (24, 0, 84, 108)),
        ((10, 20), (24, 0, 24, 48)),
        ((20, 60), (26, 0, 26, 52)),
    ];
    for ((gone, apart), pinned) in rows {
        let (mesh, from) = restarts(SMALL, &roll(SMALL, gone, apart), &[], 60);
        let name = format!("every agent gone {gone} steps, {apart} steps apart");
        let read = tell(&name, &mesh, from, &twin);
        let counts = (read.moves.len(), read.suspecting, read.bare, read.rows);
        println!(
            "   (moves, hosts that suspect themselves, bare shard-ticks, rows that differ) {counts:?}; repair turns {:?}",
            turns(&mesh)
        );
        assert_eq!(counts, pinned, "gone {gone}, apart {apart}");
    }
}

#[test]
fn a_host_that_ends_while_the_agents_roll_waits_for_its_standby_s_new_agent() {
    let lost = [(1, Fault::End(7))];
    let (twin, from) = restarts(SMALL, &[], &lost, 60);
    let taken = |tenths| both([6, 18], 7, 6, tenths);
    assert_eq!(twin.moves(from), taken(140));
    let rows = [
        ((1, 2), 140, 0),
        ((4, 2), 130, 0),
        ((6, 2), 145, 0),
        ((8, 2), 155, 0),
        ((8, 4), 205, 0),
        ((9, 2), 205, 7),
        ((6, 1), 150, 0),
        ((8, 1), 150, 7),
    ];
    for ((gone, apart), moved, suspecting) in rows {
        let (mesh, from) = restarts(SMALL, &roll(SMALL, gone, apart), &lost, 60);
        let name = format!("host 7 ends at 10 s; every agent gone {gone} steps, {apart} apart");
        let read = tell(&name, &mesh, from, &twin);
        assert_eq!(read.moves, taken(moved), "gone {gone}, apart {apart}");
        assert_eq!(read.suspecting, suspecting, "gone {gone}, apart {apart}");
    }
    let (mesh, from) = restarts(SMALL, &roll(SMALL, 12, 2), &lost, 60);
    let read = tell(
        "host 7 ends at 10 s; every agent gone 12 steps, 2 apart",
        &mesh,
        from,
        &twin,
    );
    let mut moves = both([12, 24], 1, 12, 70);
    moves.extend(taken(220));
    assert_eq!((read.moves, read.suspecting), (moves, 12));
    for (at, gone, moved, differing) in [
        (25, 0, 160, 0),
        (25, 1, 170, 0),
        (45, 1, 140, 0),
        (25, 8, 205, 10),
    ] {
        let bare = |number| Leave {
            bare: true,
            ..leave(at, number, gone)
        };
        let leaves: Vec<Leave> = (1..=SMALL.0).map(bare).collect();
        let (mesh, from) = restarts(SMALL, &leaves, &lost, 60);
        let name = format!("host 7 ends at 10 s; every agent at step {at}, gone {gone}, bare");
        let read = tell(&name, &mesh, from, &twin);
        assert_eq!(read.moves, taken(moved), "at step {at}, gone {gone}");
        assert_eq!(read.rows, differing, "at step {at}, gone {gone}");
    }
}

#[test]
fn at_thirty_hosts_agents_that_overlap_make_every_host_suspect_itself_and_a_lost_owner_waits() {
    let (twin, _) = restarts(ZONE, &[], &[], 60);
    assert_eq!(twin.lab.roles()[&2], (vec![1, 31, 61], vec![2, 32, 60]));
    let one = |gone| {
        let (mesh, from) = restarts(ZONE, &[leave(5, 2, gone)], &[], 60);
        tell(
            &format!("30 hosts: host 2's agent gone {gone} steps"),
            &mesh,
            from,
            &twin,
        )
    };
    assert!(still(&one(8)));
    assert_eq!(one(9).moves, [(1, 2, 1, 70), (31, 2, 1, 70)]);
    assert_eq!(
        one(10).moves,
        [(1, 2, 1, 70), (31, 2, 1, 70), (61, 2, 3, 70)]
    );
    let rows = [
        ((1, 2), (0, 0, (0, 0))),
        ((8, 2), (0, 0, (0, 0))),
        ((20, 0), (0, 0, (0, 0))),
        ((6, 1), (0, 0, (0, 0))),
        ((8, 1), (0, 30, (490, 24))),
        ((12, 2), (1, 30, (1163, 49))),
        ((10, 10), (71, 0, (0, 0))),
    ];
    for ((gone, apart), pinned) in rows {
        let (mesh, from) = restarts(ZONE, &roll(ZONE, gone, apart), &[], 60);
        let name = format!("30 hosts: every agent gone {gone} steps, {apart} apart");
        let read = tell(&name, &mesh, from, &twin);
        let counts = (read.moves.len(), read.suspecting, turns(&mesh));
        println!(
            "   (moves, hosts that suspect themselves, their turns in sum and at most) {counts:?}"
        );
        assert_eq!(counts, pinned, "gone {gone}, apart {apart}");
    }
    let lost = [(1, Fault::End(13))];
    let (twin, from) = restarts(ZONE, &[], &lost, 60);
    let taken = |first, rest| vec![(72, 13, 14, first), (12, 13, 12, rest), (42, 13, 12, rest)];
    let mut alone = twin.moves(from);
    alone.sort_unstable_by_key(|moved| (moved.2 != 14, moved.0));
    assert_eq!(alone, taken(140, 140));
    let rows = [
        ((1, 2), (140, 185), 0),
        ((8, 2), (135, 215), 0),
        ((6, 1), (225, 245), 12),
        ((8, 1), (235, 255), 30),
        ((9, 2), (385, 375), 29),
    ];
    for ((gone, apart), (first, rest), suspecting) in rows {
        let (mesh, from) = restarts(ZONE, &roll(ZONE, gone, apart), &lost, 60);
        let name =
            format!("30 hosts, host 13 ends at 10 s; every agent gone {gone}, {apart} apart");
        let read = tell(&name, &mesh, from, &twin);
        let mut moves = read.moves.clone();
        moves.sort_unstable_by_key(|moved| (moved.2 != 14, moved.0));
        assert_eq!(moves, taken(first, rest), "gone {gone}, apart {apart}");
        assert_eq!(read.suspecting, suspecting, "gone {gone}, apart {apart}");
    }
}

#[test]
fn one_restart_among_three_declared_hosts_ends_the_brake_s_hold_on_the_other_two() {
    let quiet = [(14, 43), (15, 44), (16, 45)];
    let faults: Vec<(usize, Fault)> = quiet.map(|(n, shard)| (0, Fault::Hush(n, shard))).to_vec();
    let (twin, from) = restarts(ZONE, &[], &faults, 60);
    assert_eq!(twin.moves(from), []);
    for number in [14, 15, 16] {
        assert_eq!(twin.health(number, from), [(600, false)], "host {number}");
    }
    let (mesh, from) = restarts(ZONE, &[leave(200, 14, 1)], &faults, 60);
    tell(
        "three quiet processes; host 14's agent restarts at 100 s",
        &mesh,
        from,
        &twin,
    );
    let moves = [(45, 16, 17, 1010), (44, 15, 16, 1015), (43, 14, 15, 1650)];
    assert_eq!(mesh.moves(from), moves);
    let unwell = [(600, false), (1005, true), (1610, false), (1655, true)];
    assert_eq!(mesh.health(14, from), unwell);
    let at_once: Vec<Leave> = [14, 15, 16].map(|n| leave(200, n, 1)).to_vec();
    let (mesh, from) = restarts(ZONE, &at_once, &faults, 60);
    tell(
        "three quiet processes; the three agents restart at 100 s",
        &mesh,
        from,
        &twin,
    );
    assert_eq!(mesh.moves(from), []);
    for number in [14, 15, 16] {
        let unwell = [(600, false), (1005, true), (1610, false)];
        assert_eq!(mesh.health(number, from), unwell, "host {number}");
    }
    let rolled: Vec<Leave> = (1..=30).map(|n| leave(200 + 2 * (n - 1), n, 1)).collect();
    let (mesh, from) = restarts(ZONE, &rolled, &faults, 60);
    tell(
        "three quiet processes; every agent from 100 s, 1 s apart",
        &mesh,
        from,
        &twin,
    );
    let moves = [
        (45, 16, 17, 1140),
        (13, 14, 13, 1785),
        (44, 15, 16, 1790),
        (43, 14, 15, 1795),
    ];
    assert_eq!(mesh.moves(from), moves);

    let three = [(0, Fault::End(3)), (0, Fault::End(13)), (0, Fault::End(23))];
    let (twin, from) = restarts(ZONE, &[], &three, 60);
    assert_eq!(
        (twin.moves(from), twin.seen.repair_turns.len()),
        (vec![], 27)
    );
    let (mesh, from) = restarts(ZONE, &rolled, &three, 60);
    let read = tell(
        "three hosts end; every agent from 100 s, 1 s apart",
        &mesh,
        from,
        &twin,
    );
    assert_eq!((read.moves, read.suspecting), (vec![], 27));
}

fn unheard(size: (u64, u32), at: u64, lacking: &[u64]) -> Vec<Leave> {
    let lacks = lacking.iter().fold(0, |mask, n| mask | 1 << n);
    let others = (1..=size.0).filter(|n| !lacking.contains(n));
    let lacking = |number| Leave {
        lacks,
        ..leave(at, number, 1)
    };
    others.map(lacking).collect()
}

fn named(mesh: &Mesh, shards: &[u32]) -> Vec<(u32, u64, Option<u64>)> {
    let record = |number: &u32| {
        let record = mesh.lab.cell.shard(*number);
        let standby = record.standby.map(|standby| standby.get());
        (*number, record.owner.get(), standby)
    };
    shards.iter().map(record).collect()
}

#[test]
fn a_host_whose_keys_no_other_agent_holds_loses_the_shards_it_serves_and_takes_over_none() {
    let (twin, _) = restarts(SMALL, &[], &[], 60);
    let roles = twin.lab.roles();
    assert_eq!(roles[&7], (vec![6, 18], vec![7, 19]));
    assert_eq!(roles[&8].0, [7, 19]);
    let (mesh, from) = restarts(SMALL, &unheard(SMALL, 5, &[7]), &[], 60);
    let read = tell("no other agent holds host 7's keys", &mesh, from, &twin);
    assert_eq!(read.moves, both([6, 18], 7, 6, 70));
    assert_eq!((read.bare, read.suspecting), (2, 0));
    let standing = [
        (6, 6, Some(7)),
        (18, 6, Some(7)),
        (7, 8, Some(7)),
        (19, 8, Some(7)),
    ];
    assert_eq!(named(&mesh, &[6, 18, 7, 19]), standing);
    for shard in [7, 19] {
        assert_eq!(
            rows_of(&mesh, shard),
            [(HELD.to_owned(), 60)],
            "shard {shard}"
        );
    }
    assert_eq!(rows_of(&mesh, 6).last(), Some(&(HELD.to_owned(), 58)));

    let lost = [(6, Fault::End(8))];
    let (twin, from) = restarts(SMALL, &[], &lost, 60);
    assert_eq!(twin.moves(from), both([7, 19], 8, 7, 640));
    let (mesh, from) = restarts(SMALL, &unheard(SMALL, 5, &[7]), &lost, 60);
    let read = tell(
        "no other agent holds host 7's keys; host 8 ends at 60 s",
        &mesh,
        from,
        &twin,
    );
    assert_eq!(read.moves, both([6, 18], 7, 6, 70));
    assert_eq!(named(&mesh, &[6, 18, 7, 19]), standing);
    for shard in [7, 19] {
        assert_eq!(
            rows_of(&mesh, shard),
            [(HELD.to_owned(), 60)],
            "shard {shard}"
        );
    }

    let mut delivered = unheard(SMALL, 5, &[7]);
    let others = (1..=SMALL.0).filter(|n| *n != 7);
    delivered.extend(
        others
            .enumerate()
            .map(|(at, n)| leave(200 + 2 * at as u64, n, 1)),
    );
    let (mesh, from) = restarts(SMALL, &delivered, &lost, 60);
    let name = "the same, and from 100 s every other agent restarts with host 7's keys";
    let read = tell(name, &mesh, from, &twin);
    let mut moves = both([6, 18], 7, 6, 70);
    moves.extend(both([7, 19], 8, 7, 1065));
    assert_eq!(read.moves, moves);
}

#[test]
fn three_hosts_whose_keys_the_other_agents_lack_stop_every_takeover_of_the_zone() {
    let (twin, _) = restarts(SMALL, &[], &[], 60);
    let (mesh, from) = restarts(SMALL, &unheard(SMALL, 5, &[5, 7, 9]), &[], 60);
    let read = tell(
        "no other agent holds the keys of hosts 5, 7 and 9",
        &mesh,
        from,
        &twin,
    );
    assert_eq!((read.moves, read.suspecting, read.rows), (vec![], 9, 0));
    assert_eq!(turns(&mesh), (5346, 594));
    let lost = [(6, Fault::End(2))];
    let (twin, from) = restarts(SMALL, &[], &lost, 60);
    assert_eq!(twin.moves(from), both([1, 13], 2, 1, 640));
    let (mesh, from) = restarts(SMALL, &unheard(SMALL, 5, &[5, 7, 9]), &lost, 60);
    let read = tell("the same three; host 2 ends at 60 s", &mesh, from, &twin);
    assert_eq!((read.moves, read.suspecting), (vec![], 9));
    assert_eq!(named(&mesh, &[1, 13]), [(1, 2, Some(1)), (13, 2, Some(1))]);

    let (twin, _) = restarts(ZONE, &[], &[], 60);
    let (mesh, from) = restarts(ZONE, &unheard(ZONE, 5, &[5, 7, 9]), &[], 60);
    let read = tell(
        "30 hosts: no other agent holds the keys of hosts 5, 7 and 9",
        &mesh,
        from,
        &twin,
    );
    println!("   30 hosts: repair turns {:?}", turns(&mesh));
    assert_eq!((read.moves, read.suspecting), (vec![], 27));
}

#[test]
fn a_shard_whose_standby_no_other_agent_can_hear_is_taken_over_when_its_owner_ends() {
    let lost = [(6, Fault::End(8))];
    let (twin, from) = restarts(SMALL, &[], &lost, 60);
    assert_eq!(twin.moves(from), both([7, 19], 8, 7, 640));
    let (mesh, from) = restarts(SMALL, &unheard(SMALL, 5, &[7]), &lost, 60);
    tell(
        "no other agent holds host 7's keys; host 8 ends at 60 s",
        &mesh,
        from,
        &twin,
    );
    let taken: Vec<u32> = (mesh.moves(from).iter())
        .filter(|moved| moved.1 == 8)
        .map(|moved| moved.0)
        .collect();
    assert_eq!(
        taken,
        [7, 19],
        "host 8 ended at 60 s and the run ends at 600 s: the shards it owned that have an owner again"
    );
}

fn roll_down(size: (u64, u32), gone: u64, apart: u64) -> Vec<Leave> {
    let hosts = 1..=size.0;
    hosts
        .map(|number| leave(5 + (size.0 - number) * apart, number, gone))
        .collect()
}

#[test]
fn a_roll_against_the_order_of_the_standbys_moves_as_few_shards_as_one_along_it() {
    let rows = [
        (SMALL, (10, 2), (2, 0), (0, 12)),
        (SMALL, (10, 4), (4, 0), (2, 0)),
        (SMALL, (20, 4), (4, 12), (2, 12)),
        (ZONE, (10, 2), (1, 1), (1, 30)),
        (ZONE, (10, 4), (3, 0), (3, 0)),
    ];
    for (size, (gone, apart), upward, downward) in rows {
        let (twin, _) = restarts(size, &[], &[], 60);
        for (leaves, pinned) in [
            (roll(size, gone, apart), upward),
            (roll_down(size, gone, apart), downward),
        ] {
            let (mesh, from) = restarts(size, &leaves, &[], 60);
            let first = leaves[0].at;
            let name =
                format!("{size:?}: every agent gone {gone}, {apart} apart, host 1 at step {first}");
            let read = tell(&name, &mesh, from, &twin);
            let counts = (read.moves.len(), read.suspecting);
            assert_eq!(
                counts, pinned,
                "{size:?}, gone {gone}, apart {apart}, {first}"
            );
        }
    }
}
