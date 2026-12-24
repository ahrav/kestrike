use super::*;

fn bumps(run_s: u64) -> Script {
    Script {
        bumps: true,
        run_us: run_s * SECOND,
        stretch_us: SECOND,
        ..Script::LOOP
    }
}

fn flaps(serve_us: u64) -> Script {
    Script {
        serve_us: Some(serve_us),
        stretch_us: STEP,
        recover_us: STEP,
        ..Script::LOOP
    }
}

fn shared(mesh: &Mesh) -> Vec<(u64, u64, Vec<u32>)> {
    let mut pairs: BTreeMap<(u64, u64), Vec<u32>> = BTreeMap::new();
    for (owner, standby, shard) in mesh.edges() {
        pairs.entry((owner, standby)).or_default().push(shard);
    }
    let many = pairs.into_iter().filter(|(_, shards)| shards.len() > 1);
    many.map(|((owner, standby), shards)| (owner, standby, shards))
        .collect()
}

fn apart(mesh: &Mesh) -> Option<(u64, u64, Vec<u32>)> {
    let edges = mesh.edges();
    let other = |&(owner, standby, shard): &(u64, u64, u32)| {
        let twin = edges.iter().find(|e| e.0 == owner && e.1 != standby)?;
        Some((owner, standby, vec![shard, twin.2]))
    };
    edges.iter().find_map(other)
}

#[test]
fn how_many_shards_share_an_owner_and_a_standby_with_another() {
    let mut counted = Vec::new();
    for size in [(6, 3), (6, 6), (6, 12), (12, 24), (30, 48), (30, 72)] {
        let mesh = Mesh::settled(size);
        let pairs = shared(&mesh);
        let shards: usize = pairs.iter().map(|pair| pair.2.len()).sum();
        counted.push((pairs.len(), shards));
        let owners: std::collections::BTreeSet<u64> = pairs.iter().map(|pair| pair.0).collect();
        println!(
            "zone {size:?}: {} pairs of an owner and a standby hold {shards} of {} shards, on {} owner hosts; first {:?}",
            pairs.len(),
            size.1,
            owners.len(),
            pairs.first()
        );
    }
    let none = (0, 0);
    assert_eq!(counted, [none, none, none, (12, 24), none, (12, 24)]);
}

struct Beside {
    owner: u64,
    standby: u64,
    looping: u32,
    quiet: u32,
    fell: Option<u64>,
    quiet_moved: Option<u64>,
    loop_moved: Option<u64>,
    bumps: u32,
    named: usize,
    rows: Vec<(String, usize)>,
    unwell_at_end: bool,
}

fn beside(
    size: (u64, u32),
    windows: u64,
    script: Option<Script>,
    same: bool,
    ticks: usize,
) -> Beside {
    forms::set(false, 0, false);
    WINDOWS.set(windows);
    let mut mesh = Mesh::settled(size);
    WINDOWS.set(1);
    let from = mesh.lab.cell.now_us;
    let found = match same {
        true => shared(&mesh).into_iter().next(),
        false => apart(&mesh),
    };
    let (owner, standby, shards) = found.expect("a host that owns two shards as the row asks");
    let (looping, quiet) = (shards[0], shards[1]);
    let before = mesh.lab.cell.shard(looping).attempts;
    mesh.watched = vec![looping, quiet];
    mesh.hush(owner, quiet);
    if let Some(script) = script {
        mesh.hush(owner, looping);
        (mesh.procs).insert((owner, looping), Proc::new(script.at(from), from));
    }
    mesh.run(ticks);
    let moved = |shard: u32| {
        let moves = mesh.moves(from).into_iter();
        moves.filter(|m| m.0 == shard).map(|m| m.3).next()
    };
    let fell = mesh.health(owner, from).into_iter();
    let last = mesh.seen.unwell.last().map_or(0, |(_, mask)| *mask);
    Beside {
        owner,
        standby,
        looping,
        quiet,
        fell: fell
            .filter(|(_, healthy)| !healthy)
            .map(|(at, _)| at)
            .next(),
        quiet_moved: moved(quiet),
        loop_moved: moved(looping),
        bumps: mesh.lab.cell.shard(looping).attempts - before,
        named: mesh.seen.nominations.len(),
        rows: mesh.rows(quiet),
        unwell_at_end: last & (1 << owner) != 0,
    }
}

impl Beside {
    fn line(&self, name: &str) -> String {
        let at = |tenths: Option<u64>| tenths.map_or("never".to_string(), seconds);
        format!(
            "   {name:<34} host {} with standby {}: bit false {} | quiet shard {} moved {} | looping shard {} moved {} | \
             bumps {} | first nominations {} | rows of the quiet shard {:?} | unwell at the end {}",
            self.owner,
            self.standby,
            at(self.fell),
            self.quiet,
            at(self.quiet_moved),
            self.looping,
            at(self.loop_moved),
            self.bumps,
            self.named,
            self.rows,
            self.unwell_at_end
        )
    }
}

const PAIRED: (u64, u32) = (12, 24);
const LARGE: (u64, u32) = (30, 72);

#[derive(Debug, Clone, Copy)]
enum Loop {
    None,
    Serves(u64),
    Ends(u64),
}

impl Loop {
    fn script(self) -> Option<Script> {
        match self {
            Self::None => None,
            Self::Serves(halves) => Some(flaps(halves * STEP)),
            Self::Ends(run_s) => Some(bumps(run_s)),
        }
    }

    fn name(self) -> String {
        match self {
            Self::None => "twin: no loop".to_string(),
            Self::Serves(halves) => format!("serves {} s a start", seconds(halves * 5)),
            Self::Ends(run_s) => format!("never serves, ends at {run_s} s"),
        }
    }
}

fn swept(size: (u64, u32), windows: u64, rows: &[(Loop, Option<u64>)]) {
    for &(kind, moved) in rows {
        let ticks = match kind {
            Loop::None => 30,
            _ => 60,
        };
        let run = beside(size, windows, kind.script(), true, ticks);
        let name = kind.name();
        println!("{}", run.line(&name));
        assert_eq!(run.fell, Some(600), "{name}");
        assert_eq!(run.quiet_moved, moved, "{name}");
        if moved.is_none() {
            assert_eq!((run.loop_moved, run.unwell_at_end), (None, true), "{name}");
            assert_eq!(run.rows, [("Protected, None".to_string(), 60)], "{name}");
        }
    }
}

#[test]
fn row_8_a_start_that_bumps_recovers_and_ends_again_and_again() {
    let exact = Form {
        name: "B8+CX",
        ..FORMS[7]
    };
    let forms = [(FORMS[0], false), (FORMS[7], false), (exact, true)];
    let rows = [
        (
            "row 8: each start bumps `E`, recovers for 2 s and ends",
            bumps(3),
            57,
            Some((1235, 1330)),
        ),
        (
            "row 8b: each start serves for 1 s and ends",
            flaps(SECOND),
            201,
            None,
        ),
        (
            "row 8c: each start serves for 10 s and ends",
            flaps(10 * SECOND),
            51,
            None,
        ),
    ];
    for (name, script, attempts, taken) in rows {
        println!("== {name}");
        let case = one(script, 60);
        for (form, exact) in forms {
            let run = play_with(form, exact, &case);
            let record = run.mesh.lab.cell.shard(run.scripted[0].1);
            println!("{}", run.line(form, None));
            println!(
                "   {:<5} `E` at the end {}, {}",
                form.name,
                record.attempts,
                run.rows()
            );
            let seen = (run.fell_at().first().copied()).zip(run.moved().first().map(|m| m.3));
            match exact {
                true => assert_eq!(seen, taken, "{name}"),
                false => assert_eq!((seen, record.attempts), (None, attempts), "{name}"),
            }
        }
    }
}

#[test]
fn row_8_under_the_exact_form_at_detector_windows_of_1_s_2_s_and_3_s() {
    let exact = Form {
        name: "B8+CX",
        ..FORMS[7]
    };
    println!("== row 8 under B8+CX: a loop that bumps and never serves, by the detector's window");
    let mut seen = Vec::new();
    for windows in [1, 2, 3] {
        for run_s in [2, 3, 6] {
            WINDOWS.set(windows);
            let run = play_with(exact, true, &one(bumps(run_s), 60));
            WINDOWS.set(1);
            let record = run.mesh.lab.cell.shard(run.scripted[0].1);
            let fell = run.fell_at().first().copied();
            let moved = run.moved().first().map(|moved| moved.3);
            println!(
                "   window {windows} s, each start ends at {run_s} s: bit false {:?}, taken over {:?}, `E` at the end {}, {}",
                fell.map(seconds),
                moved.map(seconds),
                record.attempts,
                run.rows()
            );
            seen.push((windows, run_s, fell, moved));
        }
    }
    let taken = [
        (1, 2, Some(1155), Some(1200)),
        (1, 3, Some(1235), Some(1330)),
        (1, 6, Some(1475), Some(1520)),
        (2, 2, Some(1155), Some(1240)),
        (2, 3, Some(1235), Some(1360)),
        (2, 6, Some(1475), Some(1600)),
        (3, 2, Some(1155), None),
        (3, 3, Some(1235), Some(1600)),
        (3, 6, Some(1475), Some(1630)),
    ];
    assert_eq!(seen, taken);
}

#[test]
fn row_9_a_quiet_shard_beside_a_loop_of_the_same_owner_and_standby() {
    use Loop::{Ends, None as Twin, Serves};
    println!(
        "== row 9: a quiet shard beside a restarting one, same owner and same standby, window 1 s"
    );
    let rows = [
        (Twin, Some(640)),
        (Serves(1), None),
        (Serves(3), None),
        (Serves(5), Some(640)),
        (Serves(7), Some(660)),
        (Serves(9), Some(640)),
        (Serves(13), Some(650)),
        (Serves(17), Some(640)),
        (Ends(2), Some(640)),
        (Ends(3), Some(660)),
        (Ends(6), Some(640)),
    ];
    swept(PAIRED, 1, &rows);
    println!("== row 9, control: the quiet shard's standby is another host");
    let twin = beside(LARGE, 1, None, false, 30);
    println!("{}", twin.line("twin: no loop"));
    let run = beside(LARGE, 1, Some(flaps(STEP)), false, 60);
    println!("{}", run.line("serves 0.5 s a start"));
    assert_eq!((twin.quiet_moved, run.quiet_moved), (Some(640), Some(640)));
    assert_eq!((run.loop_moved, run.unwell_at_end), (None, false));
}

#[test]
fn row_9_at_detector_windows_of_2_s_and_3_s() {
    use Loop::{Ends, None as Twin, Serves};
    println!("== row 9 at a detector window of 2 s");
    let rows = [
        (Twin, Some(680)),
        (Serves(5), None),
        (Serves(9), None),
        (Serves(13), Some(680)),
        (Serves(17), Some(720)),
        (Serves(25), Some(660)),
        (Ends(2), Some(720)),
        (Ends(6), Some(680)),
    ];
    swept(PAIRED, 2, &rows);
    println!("== row 9 at a detector window of 3 s");
    let rows = [
        (Twin, Some(720)),
        (Serves(5), None),
        (Serves(9), None),
        (Serves(13), None),
        (Serves(17), None),
        (Serves(25), Some(690)),
        (Ends(2), None),
        (Ends(6), Some(810)),
    ];
    swept(PAIRED, 3, &rows);
}

#[test]
fn row_9_at_30_hosts_and_72_shards() {
    use Loop::{None as Twin, Serves};
    println!("== row 9 at 30 hosts and 72 shards, same owner and same standby");
    let rows = [
        (Twin, Some(640)),
        (Serves(1), None),
        (Serves(5), Some(640)),
        (Serves(13), Some(650)),
    ];
    swept(LARGE, 1, &rows);
}

#[test]
fn a_quiet_shard_beside_a_process_that_restarts_every_few_seconds_moves_as_its_twin_does() {
    let twin = beside(PAIRED, 1, None, true, 30);
    let run = beside(PAIRED, 1, Some(flaps(STEP)), true, 60);
    println!("{}", twin.line("twin: no loop"));
    println!("{}", run.line("serves 0.5 s a start"));
    assert_eq!(twin.quiet_moved, Some(640));
    assert!(
        run.quiet_moved.is_some_and(|at| at <= 740),
        "shard {} of host {}, whose process is quiet, is not taken over by host {} in 600 s beside {} bumps of shard {}",
        run.quiet,
        run.owner,
        run.standby,
        run.bumps,
        run.looping
    );
}

#[test]
fn prototype_a_rise_of_e_under_one_owner_keeps_the_standby_s_observation() {
    use crate::failover::detect::host::cures::SAME_OWNER_KEEPS;
    let exact = Form {
        name: "B8+CX",
        ..FORMS[7]
    };
    println!("== prototype: a record whose `E` alone rose opens no new observation of its owner");
    SAME_OWNER_KEEPS.set(true);
    let mut seen = Vec::new();
    for (windows, kind) in [
        (1, Loop::None),
        (1, Loop::Serves(1)),
        (1, Loop::Serves(3)),
        (3, Loop::Serves(5)),
        (3, Loop::Serves(17)),
        (3, Loop::Ends(2)),
    ] {
        let run = beside(PAIRED, windows, kind.script(), true, 60);
        println!(
            "{}",
            run.line(&format!("window {windows} s, {}", kind.name()))
        );
        seen.push((run.quiet_moved, run.loop_moved, run.unwell_at_end));
    }
    WINDOWS.set(3);
    let alone = play_with(exact, true, &one(bumps(2), 60));
    WINDOWS.set(1);
    SAME_OWNER_KEEPS.set(false);
    let (fell, moved) = (alone.fell_at(), alone.moved());
    println!(
        "   B8+CX at a window of 3 s, each start ends at 2 s: bit false {fell:?}, moved {moved:?}"
    );
    let quick = (Some(640), Some(640), false);
    let slow = (Some(720), Some(720), false);
    assert_eq!(seen, [quick, quick, quick, slow, slow, slow]);
    assert_eq!((fell, moved), (vec![1155], vec![(1, 2, 1, 1300)]));
}

#[test]
fn prototype_cost_a_slow_but_good_start_under_the_kept_observation() {
    use crate::failover::detect::host::cures::SAME_OWNER_KEEPS;
    let halves = [100, 118, 120, 121, 122, 124, 126, 128, 130, 131, 132, 140];
    let cells = |keeps: bool| -> Vec<Cell> {
        let cell = |&half: &u64| {
            let script = Script {
                stretch_us: half * STEP,
                good_from_us: Some(0),
                ..Script::LOOP
            };
            SAME_OWNER_KEEPS.set(keeps);
            let run = play(FORMS[0], &one(script, 30));
            SAME_OWNER_KEEPS.set(false);
            let taken = run.moved().first().map(|moved| moved.3);
            let served = run.served_at().first().copied();
            (run.fell_at().first().copied(), taken, served)
        };
        halves.iter().map(cell).collect()
    };
    let (main, kept) = (cells(false), cells(true));
    println!(
        "== prototype, its cost: a good start by its time in `Starting`, (bit false, taken over, serves)"
    );
    for ((half, main), kept) in halves.iter().zip(&main).zip(&kept) {
        let differs = if main == kept { "" } else { "  <- differs" };
        println!(
            "   {} s: as it stands {main:?}, kept observation {kept:?}{differs}",
            seconds(half * 5)
        );
    }
    let differing = halves.iter().zip(main.iter().zip(&kept));
    let differing: Vec<u64> = differing
        .filter(|(_, (main, kept))| main != kept)
        .map(|(half, _)| *half)
        .collect();
    assert_eq!(
        differing,
        [130],
        "the one start that the kept observation loses"
    );
    assert_eq!(
        (main[8], kept[8]),
        ((Some(615), None, Some(690)), (Some(615), Some(660), None))
    );
}

mod two_forms;
