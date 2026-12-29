use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use super::duties::Open;
use super::duties::tests::{periods, records};
use super::serve::loop_tests::{ROUND_US, Rounds, staged_over};
use super::serve::tests::warm_volume_certified;
use super::{Duties, Exit, HostGate};
use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted, scripted_run};
use crate::host::lane::Lane;
use crate::host::lane::tests::bounds;
use crate::net::{RequestId, SessionState};
use crate::storage::CacheVersion;
use crate::storage::owner_fixture::set_clock;
use crate::storage::store::sim::{MemLog, Recorder};
use crate::storage::store::{Client, FileLog, WatermarkLog};
use crate::storage::warm_sim::object_key;

const OBJECT: u8 = 200;

thread_local! {
    static STEPS: Cell<usize> = const { Cell::new(0) };
    static EXTRA: Cell<u64> = const { Cell::new(0) };
}

struct Scene {
    phase: u8,
    put: Option<RequestId>,
    prepared: bool,
    get_id: Option<RequestId>,
    bytes: Vec<u8>,
    inv: Option<u64>,
    lines: [String; 4],
    marks: Vec<(u8, usize)>,
    opened_at: Option<u64>,
    note: String,
}

impl Scene {
    fn new() -> Self {
        Self {
            phase: 0,
            put: None,
            prepared: false,
            get_id: None,
            bytes: Vec::new(),
            inv: None,
            lines: [String::new(), String::new(), String::new(), String::new()],
            marks: Vec::new(),
            opened_at: None,
            note: String::new(),
        }
    }
}

fn enter(scene: &mut Scene, phase: u8) {
    let steps = STEPS.with(Cell::get);
    scene.marks.push((scene.phase, steps));
    scene.phase = phase;
}

fn client_step(rounds: &Rounds<'_>, turn: u64, stop: &AtomicBool, open: bool, scene: &mut Scene) {
    if !open {
        if turn > 20_000 {
            scene.note = format!("the log stayed closed at turn {turn}");
            stop.store(true, Ordering::Release);
        }
        return;
    }
    if scene.opened_at.is_none() {
        scene.opened_at = Some(turn);
    }
    let since = turn - scene.opened_at.unwrap_or(turn);
    if since > 8_000 {
        scene.note = format!("phase {} at {since} rounds past the open", scene.phase);
        stop.store(true, Ordering::Release);
        return;
    }
    if rounds.client.borrow().state() != SessionState::Active {
        return;
    }
    if scene.phase == 5 {
        let left = EXTRA.with(|cell| {
            let left = cell.get();
            if left > 0 {
                cell.set(left - 1);
            }
            left
        });
        if left == 0 {
            stop.store(true, Ordering::Release);
        }
        return;
    }
    let now = turn * ROUND_US;
    let key = object_key(OBJECT);
    match scene.phase {
        0 => {
            let mut client = rounds.client.borrow_mut();
            if let Ok(id) = client.put(key, CacheVersion(1), now, 30_000_000) {
                scene.put = Some(id);
                enter(scene, 1);
            }
        }
        1 => {
            let id = scene.put.expect("phase 1 holds the PUT");
            let mut client = rounds.client.borrow_mut();
            if !scene.prepared {
                scene.prepared = client.prepare(id, 0, 0, 60_000).is_ok();
            }
            if let Some(outcome) = client.put_outcome(id) {
                scene.lines[0] = format!("PUT {outcome:?}");
                let _ = client.retire(id);
                enter(scene, 2);
            }
        }
        2 | 4 => {
            if scene.get_id.is_none() {
                scene.bytes.clear();
                scene.get_id = rounds.try_get(OBJECT).ok();
                return;
            }
            let id = scene.get_id.expect("a GET was admitted");
            let Some(outcome) = rounds.fetched(id, &mut scene.bytes) else {
                return;
            };
            let line = format!("GET {outcome:?} bytes={}", scene.bytes.len());
            if scene.phase == 2 {
                scene.lines[1] = line;
                scene.get_id = None;
                enter(scene, 3);
            } else {
                scene.lines[3] = line;
                enter(scene, 5);
                if EXTRA.with(Cell::get) == 0 {
                    stop.store(true, Ordering::Release);
                }
            }
        }
        3 => {
            let mut client = rounds.client.borrow_mut();
            if scene.inv.is_none() {
                scene.inv = client
                    .invalidate_under(key, 1, 1)
                    .ok()
                    .map(|sent| sent.request);
                return;
            }
            let request = scene.inv.expect("the INVALIDATE was sent");
            if let Some(done) = client.take_invalidated() {
                if done.request == request && done.key == key {
                    scene.lines[2] = format!(
                        "INVALIDATE acknowledged request={} low={} high={}",
                        done.request, done.low, done.high
                    );
                    enter(scene, 4);
                }
            }
        }
        _ => {}
    }
}

fn drive<L: WatermarkLog>(log: L) -> Result<(Exit, Scene), std::io::Error> {
    staged_over(warm_volume_certified(0), |mut stage| {
        let storage = stage.storage;
        let lane = Lane::inline(Client::open(Recorder::new(&stage.store), log)?, storage);
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            lane,
            records(),
            None,
            bounds(),
            periods(),
        );
        let open = Cell::new(false);
        let scene = RefCell::new(Scene::new());
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                client_step(rounds, turn, stop, open.get(), &mut scene.borrow_mut());
            },
            |owner, now| {
                set_clock(storage, &[Some(now.saturating_mul(1_000))]);
                let exit = duties.turn(owner, now);
                if duties.open() == Open::Opened {
                    open.set(true);
                }
                exit
            },
        );
        Ok((served.exit, scene.into_inner()))
    })
}

fn hold(exit: Exit, scene: &Scene) {
    assert_eq!(exit, Exit::Stopped, "{}", scene.note);
    assert!(
        scene.lines[0].starts_with("PUT Published"),
        "PUT: {:?} ({})",
        scene.lines,
        scene.note
    );
    assert!(
        scene.lines[1].starts_with("GET Complete"),
        "hit: {:?} ({})",
        scene.lines,
        scene.note
    );
    assert!(
        scene.lines[2].starts_with("INVALIDATE acknowledged"),
        "invalidate: {:?} ({})",
        scene.lines,
        scene.note
    );
    assert!(
        scene.lines[3].starts_with("GET Missing"),
        "miss: {:?} ({})",
        scene.lines,
        scene.note
    );
}

#[test]
fn a_put_publishes_a_get_hits_it_an_invalidate_is_acknowledged_and_the_next_get_misses() {
    let (exit, scene) = drive(MemLog::default()).expect("the log opens");
    for line in &scene.lines {
        eprintln!("CONTROL {line}");
    }
    eprintln!(
        "CONTROL exit={exit:?} parks={} note={}",
        exit.parks(),
        scene.note
    );
    hold(exit, &scene);
}

#[test]
fn a_file_log_serves_the_control_and_names_the_steps() {
    STEPS.with(|steps| steps.set(0));
    EXTRA.with(|cell| cell.set(2_000));
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "root-full", 0o700);
    let mut log = FileLog::new(dir.join("watermark")).expect("the log's directory opens");
    log.seed().expect("the empty watermark is seeded");
    let ((exit, scene), reached) = scripted_run(
        &[],
        |_| {
            STEPS.with(|steps| steps.set(steps.get() + 1));
        },
        || drive(log).expect("the log opens"),
    );
    for line in &scene.lines {
        eprintln!("FILE {line}");
    }
    eprintln!("FILE marks={:?}", scene.marks);
    eprintln!("FILE steps={reached:?}");
    eprintln!("FILE exit={exit:?} parks={}", exit.parks());
    hold(exit, &scene);
    EXTRA.with(|cell| cell.set(0));
    let _ = SCRIPT.with(|script| script.borrow().is_none());
}

fn traced<T>(
    outcomes: &[(RecordStep, Scripted)],
    body: impl FnOnce() -> T,
) -> (T, Vec<(RecordStep, Option<Scripted>)>) {
    SCRIPT.with(|script| {
        *script.borrow_mut() = Some(Script {
            outcomes: outcomes.to_vec(),
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        });
    });
    let result = body();
    let script = SCRIPT.with(|script| script.borrow_mut().take()).unwrap();
    (result, script.reached)
}

fn fault_then_free(name: &str, step: RecordStep, fault: Scripted) {
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "root-full", 0o700);
    let path = dir.join("watermark");
    let outcomes = [(step, Scripted::Pass), (step, fault)];
    let (first, _) = traced(&outcomes, || {
        EXTRA.with(|cell| cell.set(0));
        let mut log = FileLog::new(path.clone()).expect("the log's directory opens");
        log.seed().map_err(|error| format!("seed {error}"))?;
        drive(log).map_err(|error| format!("open {error}"))
    });
    let again = (FileLog::new(path))
        .map_err(|error| format!("reopen {error}"))
        .and_then(|log| drive(log).map_err(|error| format!("again {error}")));
    let show = |ran: &Result<(Exit, Scene), String>| match ran {
        Ok((exit, scene)) => format!("{exit:?} parks={} {:?}", exit.parks(), scene.lines),
        Err(error) => error.clone(),
    };
    eprintln!("STEP {name} first={} again={}", show(&first), show(&again));
    let (first, again) = (show(&first), show(&again));
    match name {
        "Create" | "Write" | "FileSync" | "DirectorySync" => {
            assert!(first.contains("os error 28"), "{name} first={first}");
            assert!(again.contains("PUT Published"), "{name} again={again}");
        }
        "Short" | "Exchange" => {
            assert!(first.contains("PUT Published"), "{name} first={first}");
        }
        _ => {}
    }
}

#[test]
fn a_second_watermark_step_on_a_full_disk() {
    let cases = [
        ("Create", RecordStep::Create, Scripted::Errno(libc::ENOSPC)),
        ("Write", RecordStep::Write, Scripted::Errno(libc::ENOSPC)),
        ("Short", RecordStep::Write, Scripted::Short(1)),
        (
            "FileSync",
            RecordStep::FileSync,
            Scripted::Errno(libc::ENOSPC),
        ),
        (
            "Exchange",
            RecordStep::Exchange,
            Scripted::Errno(libc::ENOSPC),
        ),
        (
            "DirectorySync",
            RecordStep::DirectorySync,
            Scripted::Errno(libc::ENOSPC),
        ),
    ];
    for (name, step, fault) in cases {
        fault_then_free(name, step, fault);
    }
}
