use super::*;
use crate::failover::detect::host::cures::{self, GRACED, HELD, NARROW, SAME_OWNER_KEEPS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cure {
    Today,
    Kept,
    Narrow,
    Graced,
    Held,
    Floor,
}

const CURES: [Cure; 5] = [
    Cure::Today,
    Cure::Kept,
    Cure::Narrow,
    Cure::Graced,
    Cure::Floor,
];

fn floor_us(windows: u64) -> u64 {
    4 * windows * H + STATUS_US
}

fn under<T>(cure: Cure, windows: u64, run: impl FnOnce() -> T) -> T {
    SAME_OWNER_KEEPS.set(cure == Cure::Kept);
    NARROW.set(cure == Cure::Narrow);
    GRACED.set(cure == Cure::Graced);
    HELD.set(cure == Cure::Held);
    cures::forget();
    FLOOR_US.set(match cure {
        Cure::Floor => floor_us(windows),
        _ => 0,
    });
    let out = run();
    SAME_OWNER_KEEPS.set(false);
    NARROW.set(false);
    GRACED.set(false);
    HELD.set(false);
    FLOOR_US.set(0);
    out
}

fn at(tenths: Option<u64>) -> String {
    tenths.map_or("never".to_string(), seconds)
}

const BLOCKED: [(u64, Loop); 9] = [
    (1, Loop::Serves(1)),
    (1, Loop::Serves(3)),
    (2, Loop::Serves(5)),
    (2, Loop::Serves(9)),
    (3, Loop::Serves(5)),
    (3, Loop::Serves(9)),
    (3, Loop::Serves(13)),
    (3, Loop::Serves(17)),
    (3, Loop::Ends(2)),
];

fn quiet_rows(size: (u64, u32), rows: &[(u64, Loop)]) -> Vec<[Option<u64>; 5]> {
    let mut seen = Vec::new();
    for &(windows, kind) in rows {
        let mut cells = [None; 5];
        let mut line = format!("   window {windows} s, {:<28}", kind.name());
        for (cell, cure) in cells.iter_mut().zip(CURES) {
            let run = under(cure, windows, || {
                beside(size, windows, kind.script(), true, 60)
            });
            *cell = run.quiet_moved;
            line += &format!(
                " | {cure:?}: quiet {} loop {} bumps {}",
                at(run.quiet_moved),
                at(run.loop_moved),
                run.bumps
            );
        }
        println!("{line}");
        seen.push(cells);
    }
    seen
}

#[test]
fn two_forms_on_the_blocked_rows_of_row_9() {
    println!("== the blocked rows of row 9 under each form: when the quiet shard moves");
    let seen = quiet_rows(PAIRED, &BLOCKED);
    let n = None;
    let moved = [
        [n, Some(640), n, Some(660), Some(630)],
        [n, Some(640), Some(640), Some(640), Some(640)],
        [n, Some(680), n, Some(680), Some(660)],
        [n, Some(680), Some(720), Some(700), Some(760)],
        [n, Some(720), n, n, Some(750)],
        [n, Some(720), n, Some(720), Some(810)],
        [n, Some(720), Some(930), Some(750), Some(720)],
        [n, Some(720), Some(720), Some(720), Some(720)],
        [n, Some(720), Some(720), Some(720), Some(720)],
    ];
    assert_eq!(seen, moved);
}

#[test]
fn two_forms_on_the_blocked_row_at_30_hosts() {
    println!("== the blocked row at 30 hosts and 72 shards under each form");
    let seen = quiet_rows(LARGE, &[(1, Loop::Serves(1))]);
    assert_eq!(seen, [[None, Some(640), None, Some(660), Some(690)]]);
}

#[test]
fn two_forms_on_the_single_loop_under_the_exact_rule() {
    let exact = Form {
        name: "B8+CX",
        ..FORMS[7]
    };
    println!(
        "== a loop that bumps and never serves under B8+CX, by window and form: (bit false, taken over)"
    );
    let mut seen = Vec::new();
    for windows in [1, 2, 3] {
        for run_s in [2, 3, 6] {
            let mut cells = [(None, None); 5];
            let mut line = format!("   window {windows} s, ends at {run_s} s");
            for (cell, cure) in cells.iter_mut().zip(CURES) {
                WINDOWS.set(windows);
                let run = under(cure, windows, || {
                    play_with(exact, true, &one(bumps(run_s), 60))
                });
                WINDOWS.set(1);
                let fell = run.fell_at().first().copied();
                let moved = run.moved().first().map(|moved| moved.3);
                let attempts = run.mesh.lab.cell.shard(run.scripted[0].1).attempts;
                *cell = (fell, moved);
                line += &format!(" | {cure:?}: {} {} E {attempts}", at(fell), at(moved));
            }
            println!("{line}");
            seen.push((cells[0].0, cells[4].0, cells.map(|cell| cell.1)));
        }
    }
    let n = None;
    let taken = [
        (
            1155,
            1335,
            [Some(1200), Some(1200), Some(1200), Some(1200), Some(1380)],
        ),
        (
            1235,
            1415,
            [Some(1330), Some(1280), Some(1310), Some(1300), Some(1510)],
        ),
        (
            1475,
            1655,
            [Some(1520), Some(1520), Some(1520), Some(1520), Some(1700)],
        ),
        (
            1155,
            1475,
            [Some(1240), Some(1240), Some(1240), Some(1240), Some(1600)],
        ),
        (
            1235,
            1555,
            [Some(1360), Some(1320), Some(1340), Some(1320), Some(1640)],
        ),
        (
            1475,
            1795,
            [Some(1600), Some(1560), Some(1580), Some(1560), Some(1880)],
        ),
        (
            1155,
            1795,
            [n, Some(1300), Some(1330), Some(1300), Some(1930)],
        ),
        (
            1235,
            1875,
            [Some(1600), Some(1360), Some(1360), Some(1360), Some(2020)],
        ),
        (
            1475,
            2115,
            [Some(1630), Some(1600), Some(1600), Some(1600), Some(2350)],
        ),
    ];
    let taken = taken.map(|(today, floor, moved)| (Some(today), Some(floor), moved));
    assert_eq!(seen, taken);
}

type Start = (Option<u64>, Option<u64>, Option<u64>);

#[test]
fn two_forms_on_the_sweep_of_a_slow_but_good_start() {
    let halves = [100, 118, 120, 121, 122, 124, 126, 128, 130, 131, 132, 140];
    println!(
        "== a good start by its time in `Starting`, by window and form: (bit false, taken over, serves)"
    );
    for windows in [1, 2, 3] {
        let mut differing = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for half in halves {
            let script = Script {
                stretch_us: half * STEP,
                good_from_us: Some(0),
                ..Script::LOOP
            };
            let mut cells: [Start; 5] = [(None, None, None); 5];
            for (cell, cure) in cells.iter_mut().zip(CURES) {
                WINDOWS.set(windows);
                let run = under(cure, windows, || play(FORMS[0], &one(script, 30)));
                WINDOWS.set(1);
                let taken = run.moved().first().map(|moved| moved.3);
                let served = run.served_at().first().copied();
                *cell = (run.fell_at().first().copied(), taken, served);
            }
            println!(
                "   window {windows} s, {} s in `Starting`: {cells:?}",
                seconds(half * 5)
            );
            for (list, cell) in differing.iter_mut().zip(&cells[1..]) {
                if (cell.1.is_some(), cell.2.is_some())
                    != (cells[0].1.is_some(), cells[0].2.is_some())
                {
                    list.push(half);
                }
            }
        }
        println!(
            "   window {windows} s, the starts whose end differs from today's: kept {:?}, narrow {:?}, graced {:?}, floor {:?}",
            differing[0], differing[1], differing[2], differing[3]
        );
        let kept: &[u64] = match windows {
            1 => &[130],
            _ => &[],
        };
        assert_eq!(differing[0], kept, "window {windows} s");
        assert!(
            differing[1..].iter().all(Vec::is_empty),
            "window {windows} s"
        );
    }
}

#[test]
fn the_floor_s_cost_behind_one_plain_restart() {
    println!(
        "== one plain restart: the process ends once and its next start is good, 0.5 s to its bump and 0.5 s more"
    );
    let script = Script {
        stretch_us: STEP,
        recover_us: STEP,
        good_from_us: Some(0),
        ..Script::LOOP
    };
    for windows in [1, 2, 3] {
        let mut served = Vec::new();
        for cure in [Cure::Today, Cure::Floor] {
            WINDOWS.set(windows);
            let run = under(cure, windows, || play(FORMS[0], &one(script, 6)));
            WINDOWS.set(1);
            served.push((
                run.served_at().first().copied(),
                run.moved().first().map(|m| m.3),
            ));
        }
        println!(
            "   window {windows} s, floor {} s: serves again today {:?}, under the floor {:?}",
            seconds(floor_us(windows) / 100_000),
            served[0],
            served[1]
        );
        let under_floor = 20 + 40 * windows;
        assert_eq!(served, [(Some(20), None), (Some(under_floor), None)]);
    }
}

#[test]
fn the_smallest_backoff_that_lets_the_quiet_shard_move() {
    println!("== the shortest loops by the backoff behind every end, in half seconds");
    let ends = Script {
        bumps: true,
        run_us: 2 * STEP,
        stretch_us: STEP,
        ..Script::LOOP
    };
    let loops = [
        ("serves 0.5 s a start", flaps(STEP)),
        ("bumps and ends 0.5 s later", ends),
    ];
    let mut seen = Vec::new();
    for (name, script) in loops {
        for windows in [1, 2, 3] {
            let mut moved = Vec::new();
            let mut never = Vec::new();
            for halves in 2..=(10 * windows + 6) {
                FLOOR_US.set(halves * STEP);
                let run = beside(PAIRED, windows, Some(script), true, 60);
                FLOOR_US.set(0);
                match run.quiet_moved {
                    Some(at) => moved.push((halves, at)),
                    None => never.push(halves),
                }
            }
            println!(
                "   {name}, window {windows} s, the formula's floor {} s: never at {never:?}, moved at {moved:?}",
                seconds(floor_us(windows) / 100_000)
            );
            seen.push((windows, never.last().copied(), moved.first().copied()));
        }
    }
    let first = [
        (1, Some(7), Some((6, 660))),
        (2, Some(11), Some((12, 880))),
        (3, Some(17), Some((18, 720))),
        (1, None, Some((2, 630))),
        (2, None, Some((2, 720))),
        (3, Some(17), Some((18, 690))),
    ];
    assert_eq!(seen, first);
}

fn holder<T>(halves: u64, run: impl FnOnce() -> T) -> T {
    HOLDER_HALVES.set(halves);
    let out = run();
    HOLDER_HALVES.set(1);
    out
}

fn quiet_under(halves: u64, forms: &[Cure]) -> Vec<Vec<Option<u64>>> {
    let mut seen = Vec::new();
    for (windows, kind) in BLOCKED {
        let cell = |cure: &Cure| {
            let run = || beside(PAIRED, windows, kind.script(), true, 60);
            holder(halves, || under(*cure, windows, run)).quiet_moved
        };
        let cells: Vec<Option<u64>> = forms.iter().map(cell).collect();
        let shown: Vec<String> = cells.iter().map(|moved| at(*moved)).collect();
        println!("   window {windows} s, {:<28} {shown:?}", kind.name());
        seen.push(cells);
    }
    seen
}

fn loop_under(halves: u64, forms: &[Cure]) -> Vec<Vec<Option<u64>>> {
    let exact = Form {
        name: "B8+CX",
        ..FORMS[7]
    };
    let mut seen = Vec::new();
    for windows in [1, 2, 3] {
        for run_s in [2, 3, 6] {
            let cell = |cure: &Cure| {
                WINDOWS.set(windows);
                let run = || play_with(exact, true, &one(bumps(run_s), 60));
                let run = holder(halves, || under(*cure, windows, run));
                WINDOWS.set(1);
                run.moved().first().map(|moved| moved.3)
            };
            let cells: Vec<Option<u64>> = forms.iter().map(cell).collect();
            let shown: Vec<String> = cells.iter().map(|moved| at(*moved)).collect();
            println!("   window {windows} s, ends at {run_s} s: taken over {shown:?}");
            seen.push(cells);
        }
    }
    seen
}

fn sweep_under(halves: u64, forms: &[Cure]) -> Vec<Vec<Start>> {
    let lengths = [100, 118, 120, 121, 122, 124, 126, 128, 130, 131, 132, 140];
    let mut seen = Vec::new();
    for windows in [1, 2, 3] {
        for half in lengths {
            let script = Script {
                stretch_us: half * STEP,
                good_from_us: Some(0),
                ..Script::LOOP
            };
            let cell = |cure: &Cure| {
                WINDOWS.set(windows);
                let run = || play(FORMS[0], &one(script, 30));
                let run = holder(halves, || under(*cure, windows, run));
                WINDOWS.set(1);
                let taken = run.moved().first().map(|moved| moved.3);
                let served = run.served_at().first().copied();
                (run.fell_at().first().copied(), taken, served)
            };
            seen.push(forms.iter().map(cell).collect());
        }
    }
    seen
}

#[test]
fn the_held_form_reads_as_the_graced_one_at_the_harness_s_holder_grace() {
    let forms = [Cure::Graced, Cure::Held];
    println!("== graced and held at a holder grace of half a window: the blocked rows");
    let quiet = quiet_under(1, &forms);
    println!("== the single loop under B8+CX");
    let alone = loop_under(1, &forms);
    let sweep = sweep_under(1, &forms);
    assert!(quiet.iter().chain(&alone).all(|cells| cells[0] == cells[1]));
    assert!(sweep.iter().all(|cells| cells[0] == cells[1]));
}

#[test]
fn the_forms_under_a_holder_grace_of_two_windows() {
    let forms = [
        Cure::Today,
        Cure::Kept,
        Cure::Narrow,
        Cure::Graced,
        Cure::Held,
        Cure::Floor,
    ];
    println!("== a holder grace of two windows, {forms:?}: the blocked rows");
    let quiet = quiet_under(4, &forms);
    println!("== the single loop under B8+CX");
    let alone = loop_under(4, &forms);
    let sweep = sweep_under(4, &forms);
    let differing = |at: usize| {
        sweep.iter().filter(move |cells| {
            (cells[at].1.is_some(), cells[at].2.is_some())
                != (cells[0].1.is_some(), cells[0].2.is_some())
        })
    };
    let counts: Vec<usize> = (1..forms.len()).map(|at| differing(at).count()).collect();
    println!("== the sweep: cells of 36 whose end differs from today's, by form: {counts:?}");
    assert_eq!(counts, [1, 0, 0, 0, 0]);
    let column = |at: usize| -> Vec<Option<u64>> { quiet.iter().map(|cells| cells[at]).collect() };
    let graced = [
        Some(660),
        Some(640),
        Some(680),
        Some(700),
        None,
        Some(720),
        Some(750),
        Some(720),
        Some(720),
    ];
    assert_eq!(column(0), [None; 9]);
    assert_eq!(column(3), graced);
    assert_eq!(column(4), column(2));
    assert!(alone.iter().all(|cells| cells[4] == cells[2]));
    assert!(alone.iter().any(|cells| cells[4] != cells[3]));
}
