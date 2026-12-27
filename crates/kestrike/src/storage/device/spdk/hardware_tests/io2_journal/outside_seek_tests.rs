//! When `OUTSIDE_SEEK` is set, each case traces journal-tenure gets and fills in simulated device acceptance order. The trace counts a move when a command starts at an offset different from the previous command's end.

use super::super::cell::ops::{Class, Op, Ops, Outcome, Request};
use super::super::cell::owner::{Cut, Shape};
use super::super::cell::shape::Record as Stated;
use super::super::cell::sim::Sim;
use super::layout::{Planned, blocks};
use super::ops::Journaled;
use super::tenure::{Holder, open, shut, tenured};
use super::tenure_tests::Dir;
use crate::storage::device::sim::{Captured, SimControl};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::Rig;
use crate::storage::{CommandToken, Operation, Storage};

const SEED: u64 = 6;
const BIG: usize = 3;
const WHOLE: &[u8] = br#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1}"#;

fn shape(concurrency: u32, whole: bool, join: u32) -> Shape {
    let joined = format!(
        r#"{{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1,"write_join":{join}}}"#
    );
    let stated = if join > 0 { joined.as_bytes() } else { WHOLE };
    let class = |metadata, body| Class { metadata, body };
    Shape {
        bytes: 64 << 20,
        keys: 512,
        classes: vec![
            class(48, 3_900),
            class(0, 8_076),
            class(48, 15_743),
            class(48, 241_011),
        ],
        concurrency,
        record: whole.then(|| Stated::parse(stated).expect("the record parses")),
        cpus: None,
    }
}

fn fill(key: u64, class: usize) -> Request {
    Request {
        op: Op::Fill,
        key,
        version: 1,
        class,
    }
}

fn get(key: u64, class: usize) -> Request {
    Request {
        op: Op::Get,
        ..fill(key, class)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Disk {
    Sim,
    Order,
    Near,
    Arm,
}

const TURN_NS: u64 = 8_333_000;
const TRACK: u64 = 2_218_147;

fn arc(bytes: u64) -> u64 {
    (bytes % TRACK) * TURN_NS / TRACK
}

fn reach(head: u64, start: u64) -> u64 {
    let gap = start.abs_diff(head);
    if gap == 0 {
        0
    } else if gap < TRACK {
        if start > head {
            arc(gap)
        } else {
            TURN_NS - arc(gap)
        }
    } else {
        let seek = 848_000 + 12_018_000 * gap.isqrt() / 3_738_984;
        let at = (arc(head) + seek) % TURN_NS;
        seek + (arc(start) + TURN_NS - at) % TURN_NS
    }
}

#[derive(Debug, Clone, Copy)]
struct Held {
    token: CommandToken,
    write: bool,
    start: u64,
    end: u64,
    ordinal: u64,
}

#[derive(Debug, Default)]
struct Sums {
    reads: u64,
    writes: u64,
    moves: u64,
    back: u64,
    travel: u64,
}

struct Trace {
    head: u64,
    next: u64,
    disk: Disk,
}

impl Trace {
    fn served(&mut self, name: &str, command: &Held, sums: &mut Sums) {
        let gap = command.start.abs_diff(self.head);
        let back = command.start < self.head;
        let kind = if command.write { 'W' } else { 'R' };
        let (start, end) = (command.start, command.end);
        println!(
            "seek-cmd {name} {kind} {start} {end} gap={gap} back={}",
            u8::from(back)
        );
        sums.reads += u64::from(!command.write);
        sums.writes += u64::from(command.write);
        sums.moves += u64::from(gap != 0);
        sums.back += u64::from(back);
        sums.travel += gap;
        self.head = end;
    }
}

impl Trace {
    fn batch(
        &mut self,
        name: &str,
        ops: &mut impl Ops,
        control: &SimControl,
        requests: &[Request],
        idle: usize,
    ) {
        control.clear_capture();
        let first = self.next;
        self.next += requests.len() as u64;
        let mut ended: Vec<(u64, Outcome)> = Vec::new();
        for (id, &request) in (first..).zip(requests) {
            ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
        }
        let (mut seen, mut out) = (0usize, None::<CommandToken>);
        let (mut held, mut waiting): (Vec<Held>, Vec<Held>) = (Vec::new(), Vec::new());
        let mut sums = Sums::default();
        let (mut steps, mut quiet, mut live, mut deep) = (0usize, 0usize, 0u64, 0u64);
        loop {
            let capture = control.capture();
            assert!(!capture.overflow, "{name}: the capture holds every event");
            for event in &capture.events[seen..] {
                match *event {
                    Captured::Submitted {
                        token,
                        operation,
                        device,
                        ordinal,
                        ..
                    } => {
                        live += 1;
                        deep = deep.max(live);
                        let command = Held {
                            token,
                            write: operation == Operation::Write,
                            start: device.start(),
                            end: device.end(),
                            ordinal,
                        };
                        if self.disk == Disk::Sim {
                            self.served(name, &command, &mut sums);
                        } else {
                            control.hold(token);
                            waiting.push(command);
                        }
                    }
                    Captured::Delivered { token, .. } => {
                        live = live.saturating_sub(1);
                        if out == Some(token) {
                            out = None;
                        }
                    }
                }
            }
            seen = capture.events.len();
            if self.disk != Disk::Sim && out.is_none() {
                if held.is_empty() {
                    held.append(&mut waiting);
                }
                let head = self.head;
                let disk = self.disk;
                let key = |command: &Held| {
                    let gap = match disk {
                        Disk::Near => command.start.abs_diff(head),
                        Disk::Arm => reach(head, command.start),
                        Disk::Sim | Disk::Order => 0,
                    };
                    (gap, command.ordinal)
                };
                if let Some(at) = (0..held.len()).min_by_key(|&at| key(&held[at])) {
                    let command = held.remove(at);
                    self.served(name, &command, &mut sums);
                    control.release(command.token);
                    out = Some(command.token);
                }
                held.append(&mut waiting);
            }
            let busy = ended.len() < requests.len() || out.is_some() || !held.is_empty();
            quiet = if busy { 0 } else { quiet + 1 };
            if quiet > idle {
                break;
            }
            assert!(steps < 65536, "{name}: {ended:?} of {requests:?}");
            ops.step(&mut ended);
            steps += 1;
        }
        assert_eq!(ended.len(), requests.len(), "{name}: {ended:?}");
        ended.sort_unstable_by_key(|&(id, _)| id);
        let outcomes: Vec<Outcome> = ended.into_iter().map(|(_, outcome)| outcome).collect();
        let Sums {
            reads,
            writes,
            moves,
            back,
            travel,
        } = sums;
        println!(
            "seek-sum {name} requests={} steps={steps} reads={reads} writes={writes} moves={moves} back={back} travel={travel} deep={deep} outcomes={outcomes:?}",
            requests.len()
        );
    }
}

fn sequence<'a, R: Rig<'a>>(
    ops: &mut Journaled<'_, '_, 'a, R>,
    control: &SimControl,
    storage: Option<&Storage<TestPlatform>>,
    (disk, wide): (Disk, bool),
) {
    let mut trace = Trace {
        head: 0,
        next: 0,
        disk,
    };
    let t = &mut trace;
    for class in 0..4 {
        t.batch("miss", ops, control, &[get(900 + class as u64, class)], 16);
    }
    for key in 0..8u64 {
        let class = (key % 4) as usize;
        let name = format!("fill-alone-c{class}");
        t.batch(&name, ops, control, &[fill(key, class)], 16);
    }
    for key in 0..4u64 {
        let name = format!("hit-alone-c{key}");
        t.batch(&name, ops, control, &[get(key, key as usize)], 16);
    }
    for class in 0..4 {
        t.batch("hit-ahead", ops, control, &[get(3, BIG)], 16);
        let name = format!("fill-behind-hit-c{class}");
        t.batch(&name, ops, control, &[fill(8 + class as u64, class)], 16);
    }
    t.batch("fills-2", ops, control, &[fill(12, BIG), fill(13, BIG)], 16);
    t.batch("fills-2", ops, control, &[fill(14, BIG), fill(15, BIG)], 16);
    t.batch("fills-2-c0", ops, control, &[fill(16, 0), fill(17, 0)], 16);
    t.batch("fills-2-c2", ops, control, &[fill(18, 2), fill(19, 2)], 16);
    t.batch("get+fill", ops, control, &[get(3, BIG), fill(20, BIG)], 16);
    t.batch("get+fill", ops, control, &[get(7, BIG), fill(21, BIG)], 16);
    t.batch("gets-2", ops, control, &[get(3, BIG), get(7, BIG)], 16);
    let again = Request {
        version: 2,
        ..fill(3, BIG)
    };
    t.batch("replace", ops, control, &[again], 16);
    if wide {
        let four: Vec<Request> = (30..34).map(|key| fill(key, BIG)).collect();
        t.batch("fills-4", ops, control, &four, 16);
        let mixed = [get(7, BIG), get(11, BIG), fill(34, BIG), fill(35, BIG)];
        t.batch("gets-2+fills-2", ops, control, &mixed, 16);
        let eight: Vec<Request> = (40..48).map(|key| fill(key, BIG)).collect();
        t.batch("fills-8", ops, control, &eight, 16);
    }
    let Some(storage) = storage else { return };
    println!("seek-log start {:?}", ops.logged());
    storage.with_suffix(|log| log.seal_cut()).unwrap();
    t.batch("seal-idle", ops, control, &[], 64);
    println!("seek-log sealed {:?}", ops.logged());
    t.batch("fill-ahead-of-seal", ops, control, &[fill(50, BIG)], 16);
    storage.with_suffix(|log| log.seal_cut()).unwrap();
    t.batch("seal-behind-fill", ops, control, &[], 64);
    println!("seek-log sealed {:?}", ops.logged());
    for key in 100..400u64 {
        t.batch("fill-run-c0", ops, control, &[fill(key, 0)], 4);
        println!("seek-log key={key} {:?}", ops.logged());
    }
}

fn traced(concurrency: u32, log: bool, disk: Disk, whole: bool, join: u32) {
    if std::env::var_os("OUTSIDE_SEEK").is_none() {
        return;
    }
    let shape = shape(concurrency, whole, join);
    let blocks = if log {
        blocks(&shape, 1024).unwrap()
    } else {
        32
    };
    let plan = match Planned::new(&shape, blocks) {
        Ok(plan) => plan,
        Err(refusal) => {
            println!("seek-refused concurrency={concurrency} whole={whole} {refusal}");
            return;
        }
    };
    println!(
        "seek-layout concurrency={concurrency} log={log} disk={disk:?} whole={whole} join={join} journal={} {:?} {:?}",
        plan.journal(),
        plan.layout,
        shape.values()
    );
    let dir = Dir::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    let form = (disk, concurrency > 2);
    if log {
        let ended = tenured(
            &mut rig,
            None,
            dir.path(),
            &plan,
            &mut || Ok(()),
            |rig, tenure| {
                let control = rig.control().expect("the tenure's driver").clone();
                let storage = tenure.volume.storage();
                let mut ops = Journaled::new(rig, tenure, SEED).expect("the operations");
                sequence(&mut ops, &control, Some(storage), form);
                Ok::<(), Cut>(())
            },
        );
        assert_eq!((ended.exit(), ended.cut), (0, None));
    } else {
        let holder = Holder::default();
        let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut || Ok(()));
        let mut tenure = match tenure {
            Ok(tenure) => tenure,
            Err(cut) => {
                println!("seek-refused open {cut:?}");
                return;
            }
        };
        let control = rig.control().expect("the tenure's driver").clone();
        let mut ops = Journaled::new(&mut rig, &mut tenure, SEED).expect("the operations");
        sequence(&mut ops, &control, None, form);
        drop(ops);
        shut(&mut rig, tenure.volume).unwrap();
    }
}

#[test]
fn outside_probe_traces_a_miss_and_a_fill_with_no_log_open() {
    for whole in [false, true] {
        for disk in [Disk::Sim, Disk::Order, Disk::Near, Disk::Arm] {
            traced(2, false, disk, whole, 0);
            traced(8, false, disk, whole, 0);
        }
    }
}

#[test]
fn outside_probe_traces_a_miss_and_a_fill_with_the_log_open() {
    for whole in [false, true] {
        for disk in [Disk::Sim, Disk::Arm] {
            traced(2, true, disk, whole, 0);
            traced(8, true, disk, whole, 0);
        }
    }
}

#[test]
fn outside_probe_traces_fills_under_a_write_join() {
    for join in [262_144, 1_048_576] {
        for disk in [Disk::Sim, Disk::Arm] {
            traced(8, false, disk, true, join);
        }
    }
}
