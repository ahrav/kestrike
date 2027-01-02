super::binding::head_form! {
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::cap::Capped;
use super::counted::{late_ns, logged, played, unattended};
use super::inputs::Workload;
use super::loads::{Ask, Load, Pace, Stated, Tenure};
use super::loads_tape::{Plays, Round, Sections, samples};
use super::ops::{BLOCK, BLOCKS, Class, Compare, Op, Pool, Request};
use super::owner::{CellRig, Cut};
use super::samples::FILE_LIMIT;
use super::shipped::{
    Behind, Card, Control, Device, Marks, Parts, Plan, Report, STORE_MS, Seats, Sizes, life,
};
use super::shipped_tests::{Simulated, bound, entry};
use super::sim::Sim;
use super::tape::Tape;
use super::timed::Row;
use crate::bind::authority_tests::{Setup, owner_records};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::attachments::InstanceId;
use crate::failover::records::{Reach, delta_blocks};
use crate::host::fencer::Kept;
use crate::storage::device::connect::{FreshAdmission, SingleConnected};
use crate::storage::device::sim::{Media, SimControl, SimDisk};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume_fixture::{RateOf, facts_for};
use crate::storage::{
    AttachFacts, AttachShape, BootClock, BufferArena, CommandToken, Operation, QueueGrant,
    SpdkAttachError,
};

const KIND: DeviceKind = DeviceKind::Hdd;
const COMMAND: u64 = 262_144;
const PLACES: u64 = 8;
const READ_ALONE_NS: u64 = 12_000_000;
const READ_RATE: u64 = 500_000_000;
const WRITE_RATE: u64 = 540_000_000;
const MS: u64 = 1_000_000;

const fn moved_ns(bytes: u64, rate: u64) -> u64 {
    bytes * 1_000_000_000 / rate
}

fn read_ns(bytes: u64, standing: u64) -> u64 {
    let access = READ_ALONE_NS - moved_ns(COMMAND, READ_RATE);
    let free = PLACES - standing.clamp(1, PLACES);
    access * free / (PLACES - 1) + moved_ns(bytes, READ_RATE)
}

/// The device keeps the first two payload writes of a phase in `stalls` until the volume has taken that many further
/// segments of fills, the two among them.
const STANDS: usize = 2;
const STOOD_MOST: u64 = 30_000 * MS;
const RECORD: u64 = 16_384;

#[derive(Debug, Default)]
struct Volume {
    free: u64,
    reads: Vec<u64>,
    phase: u32,
    stalls: Vec<(u32, u64)>,
    stall: Option<u64>,
    written: u64,
    stands: Vec<CommandToken>,
    stood: u64,
    sent: Vec<(Operation, u64)>,
    begun: Vec<usize>,
    released: Vec<usize>,
    turned: u64,
}

impl Volume {
    fn due(&mut self, write: bool, bytes: u64, now: u64) -> u64 {
        let took = match write {
            true => moved_ns(bytes, WRITE_RATE),
            false => read_ns(bytes, self.reads.len() as u64 + 1),
        };
        self.free = self.free.max(now) + took;
        if !write {
            self.reads.push(self.free);
        }
        self.free
    }

    fn asked(&mut self, phase: u32, written: u64) {
        if phase != self.phase && phase != 0 {
            self.begun.push(self.sent.len());
            let armed = self.stalls.iter().find(|(at, _)| *at == phase);
            self.stall = armed.map(|&(_, fills)| written + fills);
        }
        (self.phase, self.written) = (phase, written);
    }

    fn turn(&mut self, control: &SimControl, now: u64) {
        let stands = self.stands.len() == STANDS;
        assert!(
            !stands || now < self.stood + STOOD_MOST,
            "the owner took {} of the {:?} segments that the standing writes wait for",
            self.written,
            self.stall
        );
        let over = self.stall.filter(|&segments| self.written >= segments);
        if over.is_some() && stands {
            self.stall = None;
            self.released.push(self.sent.len());
            for token in std::mem::take(&mut self.stands) {
                control.release(token);
                let due = self.due(true, COMMAND, now);
                control.delay(token, due);
            }
        }
        self.reads.retain(|&due| due > now);
        for held in control.held() {
            if held.posted || held.moved || self.stands.contains(&held.token) {
                continue;
            }
            let (write, bytes) = (held.operation == Operation::Write, u64::from(held.len));
            let payload = write && bytes.is_multiple_of(RECORD);
            if payload && self.stall.is_some() && self.stands.len() < STANDS {
                control.hold(held.token);
                self.stands.push(held.token);
                self.stood = now;
            } else {
                let before = (self.free, self.reads.len());
                let due = self.due(write, bytes, now);
                if control.try_delay(held.token, due).is_err() {
                    self.free = before.0;
                    self.reads.truncate(before.1);
                    continue;
                }
            }
            self.sent.push((held.operation, bytes));
        }
        control.advance_to(now);
        control.tick(64);
    }

    fn writes(&self, from: usize, to: usize) -> Vec<u64> {
        let writes = self.sent[from..to].iter();
        let writes = writes.filter(|(operation, _)| *operation == Operation::Write);
        writes.map(|&(_, bytes)| bytes).collect()
    }
}

struct Turned<'x, 'c> {
    over: Simulated<'x>,
    volume: Volume,
    control: &'c Control,
}

impl<'a, 'x, 'c> Device<'a, TestPlatform> for Turned<'x, 'c> {
    type Disk = Capped<SimDisk>;

    fn admit(&mut self, reach: Reach) -> Result<FreshAdmission, SpdkAttachError> {
        self.over.admit(reach)
    }

    fn connect(
        &mut self,
        kept: Kept,
        arena: &'a BufferArena<TestPlatform>,
    ) -> SingleConnected<Capped<SimDisk>> {
        self.over.connect(kept, arena)
    }

    fn turn(&mut self, ticks_ns: u64) {
        let written = self.control.written.load(Ordering::Acquire);
        self.volume
            .asked(self.control.phase.load(Ordering::Acquire), written);
        let before = std::mem::replace(&mut self.volume.turned, ticks_ns);
        if self.volume.phase != 0 && ticks_ns - before > 10 * MS {
            HELD_UP.set(true);
        }
        if let Some(control) = self.over.sim.control() {
            self.volume.turn(control, ticks_ns);
        }
        self.over.platform.ticks(&[Some(ticks_ns)]);
    }

    fn stop(&mut self, disk: Capped<SimDisk>) -> Result<(), Cut> {
        self.over.sim.stop_driver(disk)
    }
}

fn facts(capacity: u64) -> Option<AttachFacts> {
    let (kind, shape) = crate::host::plan::planned_shape("hdd");
    let mut facts = facts_for(capacity, shape.buffer_bytes);
    facts.kind = kind;
    facts.identify.grant(QueueGrant {
        entries: 1024,
        commands: 1023,
        pairs: AttachShape::queue_pairs(kind),
        part: 262_144,
    });
    Some(facts)
}

struct Ground {
    setup: Setup,
    mapped: NvmeBinding,
    sizes: Sizes,
    plan: Plan,
    store: Behind,
    marks: Marks,
    media: Option<Media>,
    lives: u64,
}

fn ground(sizes: Sizes) -> Ground {
    let mapped = entry(KIND);
    let setup = bound(&mapped);
    let instance = owner_records(&setup).binding.instance.clone();
    let instance = InstanceId::new(&instance).expect("the fixture's instance");
    let recovery = crate::host::plan::recovery_cpus().expect("recovery processors");
    let seats = Seats {
        recovery: recovery.0,
        ..Seats::unplaced()
    };
    let plan = Plan::of(&sizes, &mapped, (&setup.state, instance), seats, STORE_MS);
    let marks = Marks::laid(&setup.state).expect("the watermark file");
    Ground {
        setup,
        mapped,
        sizes,
        plan: plan.expect("the product plans the volume"),
        store: Behind::new(STORE_MS),
        marks,
        media: None,
        lives: 0,
    }
}

struct Lived {
    report: Report,
    phases: Vec<Stated>,
    cut: Option<String>,
    volume: Volume,
    evicted: u64,
    rounds: Vec<Round>,
}

fn lived(
    ground: &mut Ground,
    load: &mut Load,
    asks: &[Ask<'_>],
    (stalls, kills): (&[(u32, u64)], bool),
) -> Lived {
    let _supplied = crate::storage::device::assume_supplies(KIND);
    ground.lives += 1;
    let plan = &ground.plan;
    let storage = plan.storage(TestPlatform::heap(4096)).expect("storage");
    let mut budget = plan.budget();
    let arena = plan.arena(TestPlatform::heap(4096), &mut budget);
    let arena = arena.expect("arena");
    let view = plan.view(&arena).expect("the receive view");
    let fencing = BootClock::default();
    let mut sim = Sim::new(&arena, ground.sizes.volume_bytes);
    sim.facts = Some(facts);
    sim.depth = plan.product().depth();
    if let Some(media) = &ground.media {
        sim.media = Rc::clone(media);
    }
    ground.media = Some(Rc::clone(&sim.media));
    let control = Control::default();
    control.kill.store(kills, Ordering::Release);
    let device = RefCell::new(Turned {
        over: Simulated {
            sim,
            lock: &ground.setup.lock,
            mapped: ground.mapped.clone(),
            config: plan.product().spdk(),
            platform: &storage.platform,
            connects: 0,
            turns: Vec::new(),
            life: None,
            unwinds: false,
            armed: 0,
            contained: Vec::new(),
        },
        volume: Volume {
            stalls: stalls.to_vec(),
            ..Volume::default()
        },
        control: &control,
    });
    let (card, far, wires) = Card::laid(plan);
    let moved = || card.moved();
    let mut clocks = || Ok(ScriptedClock::trusted());
    let owner = || {
        let lived = life(Parts {
            plan,
            storage: &storage,
            arena: &arena,
            view: &view,
            fencing: &fencing,
            budget: &mut budget,
            device: &device,
            transport: card.open(plan.wire(&storage)?)?,
            moved: &moved,
            store: ground.store.clone(),
            marks: ground.marks.clone(),
            local: owner_records(&ground.setup),
            clocks: &mut clocks,
            platform: TestPlatform::heap(4096),
            control: &control,
            incarnation: ground.lives,
        })?;
        Card::close(lived.transport)?;
        Ok(lived.report)
    };
    let laid = (far, wires);
    let ran = played(
        &control,
        laid,
        (load, asks, unattended()),
        plan.seats(),
        owner,
        true,
    );
    let (tenure, rounds) = ran.expect("the load's thread returns");
    let Tenure {
        report,
        mut phases,
        cut,
    } = tenure;
    let report = report.expect("the owner's report");
    logged(&report, &mut phases);
    assert!(report.selected, "{report:?}");
    HELD_UP.set(HELD_UP.get() || sent_late(&phases, &rounds));
    Lived {
        report,
        phases,
        cut,
        volume: std::mem::take(&mut device.borrow_mut().volume),
        evicted: storage.maintain_totals().evicted,
        rounds,
    }
}

thread_local! {
    /// `HELD_UP` records either an owner-turn gap over 10 ms when `volume.phase != 0` or a late send detected by `sent_late`.
    static HELD_UP: Cell<bool> = const { Cell::new(false) };
}

fn sent_late(phases: &[Stated], rounds: &[Round]) -> bool {
    let mut paced = rounds.iter().filter(|round| {
        let phase = phases.get((round.phase as usize).wrapping_sub(1));
        phase.is_some_and(|phase| phase.pace != Pace::Closed)
    });
    let late = |round: &Round| {
        let mut sent = round.sends.iter().zip(&round.answers);
        sent.any(|(send, answer)| {
            !send.behind && answer.sent > round.begin + send.at + late_ns(KIND)
        })
    };
    paced.any(late)
}

const RUNS: u32 = 12;

fn on_its_pace(case: impl Fn()) {
    for run in 1..=RUNS {
        HELD_UP.set(false);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&case));
        match ran {
            Err(_) if run < RUNS && HELD_UP.get() => {}
            Err(why) => std::panic::resume_unwind(why),
            Ok(()) => return,
        }
    }
}

const SMALL: Class = Class {
    metadata: 64,
    body: 16_000,
};
const LARGE: Class = Class {
    metadata: 64,
    body: 253_824,
};

fn load(keys: u64, class: usize) -> Load {
    let row = |op, key| Row {
        offset_us: None,
        request: Request {
            op,
            key,
            version: 1,
            class,
        },
    };
    let rows = |op| (0..keys).map(|key| row(op, key)).collect::<Vec<_>>();
    let pool = Pool::drawn(11, LARGE.staged(), 4 * BLOCKS * BLOCK).expect("a pool");
    let (laid, asked) = (rows(Op::Fill), rows(Op::Get));
    Load::new(
        &laid,
        &asked,
        vec![SMALL, LARGE],
        pool,
        Compare::Whole,
        late_ns(KIND),
    )
    .expect("a load")
}

fn timely(cut: Option<&str>) -> bool {
    cut.is_none_or(|cut| cut.contains("sends began more than 1000000 ns behind"))
}

fn unrefused(phase: &Stated, sends: u64) {
    let read = (phase.offered, phase.unanswered, phase.unlike);
    assert_eq!(read, (sends, 0, 0), "{phase:?}");
    assert!(phase.refused.is_empty(), "{:?}", phase.refused);
}

const WIDE: Sizes = Sizes {
    volume_bytes: 1 << 30,
    keys_max: 131_072,
    object_bytes: 253_888,
    engine_bytes: crate::host::config::ENGINE_BYTES,
    rates: None,
};

const NARROW: Sizes = Sizes {
    volume_bytes: 1 << 28,
    keys_max: 1024,
    ..WIDE
};

const HITS: Ask<'static> = Ask::Hits {
    pace: Pace::Closed,
    sends: 600,
};

#[test]
fn an_hdd_entry_starts_by_the_product_s_plan() {
    let ground = ground(WIDE);
    let product = ground.plan.product();
    let shaped = product.shaped();
    assert_eq!((shaped.gets, shaped.puts, shaped.small_puts), (8, 32, 224));
    assert_eq!(
        (shaped.shape.table_depth, shaped.shape.write_join),
        (48, 262_144)
    );
    assert_eq!(product.spdk().queue_pairs, 1);
    assert_eq!(delta_blocks(&product.layout()), 65_536 + 3);
    let storage = ground.plan.storage(TestPlatform::heap(4096));
    let wire = ground.plan.wire(&storage.expect("storage"));
    let put = wire.expect("the wire").config.put;
    assert_eq!((put.puts, put.small_puts), (32 + 224, 224));
    assert_eq!((put.peer_puts, put.peer_small_puts), (16 + 112, 112));
}

#[test]
fn a_first_start_surveys_its_region_ahead_of_ready_and_two_sessions_small_fills_join() {
    on_its_pace(surveyed_and_joined);
}

fn surveyed_and_joined() {
    let _rate = RateOf::hold(12_800 << 30);
    let mut ground = ground(WIDE);
    let mut load = load(64, 0);
    let row = |offset_us, key| Row {
        offset_us: Some(offset_us),
        request: Request {
            op: Op::Fill,
            key,
            version: 1,
            class: 0,
        },
    };
    let rows: Vec<Row> = (0..10)
        .map(|at: u64| row(at.min(2) * 50_000, 1_000 + at))
        .collect();
    let small = Ask::Fills {
        pace: Pace::Closed,
        sends: 224,
        passes: 0,
    };
    let held = Ask::Given {
        name: "held",
        sends: &rows,
        flood: false,
    };
    let stalls = [(2, 224), (3, 10)];
    let asks = [Ask::Standing, small, held];
    let lived = lived(&mut ground, &mut load, &asks, (&stalls, false));
    let (volume, phases) = (&lived.volume, &lived.phases);
    assert!(timely(lived.cut.as_deref()), "{:?}", lived.cut);

    let survey = (65_536 + 3_u64).div_ceil(COMMAND / 4096);
    let [first, joining, holding] = volume.begun[..] else {
        panic!("three phases begin: {:?}", volume.begun);
    };
    let ahead = volume.sent[..first].iter();
    let reads = ahead.filter(|(operation, _)| *operation == Operation::Read);
    let reads = reads.count() as u64;
    let least_us = (survey - 1) * moved_ns(COMMAND, READ_RATE) / 1_000;
    let live_us = lived.report.live_us.expect("a serving turn");
    assert_eq!((lived.report.start, survey), ("fresh", 1_025));
    assert!(
        reads >= survey && live_us >= least_us,
        "{reads} reads ahead of the first serving turn, where one survey of the region is {survey}; {live_us} us to it, where that survey at the volume's full rate takes {least_us}"
    );

    let joined = volume.writes(joining, holding);
    unrefused(&phases[1], 224);
    assert_eq!((phases[1].ended, phases[1].most), (224, (0, 0, 224)));
    assert_eq!(joined.iter().max(), Some(&COMMAND));

    let stood = volume.writes(holding, volume.released[1]);
    let behind = volume.writes(volume.released[1], volume.sent.len());
    unrefused(&phases[2], 10);
    assert_eq!(phases[2].ended, 10);
    let records = |writes: &[u64]| -> u64 {
        let of_fills = writes.iter().filter(|bytes| bytes.is_multiple_of(RECORD));
        of_fills.sum::<u64>() / RECORD
    };
    let (early, held) = (records(&stood), records(&behind));
    let first = stood.iter().find(|bytes| bytes.is_multiple_of(RECORD));
    HELD_UP.set(HELD_UP.get() || first != Some(&RECORD));
    assert!(early < 10 && held > 0, "{stood:?} {behind:?}");
}

#[test]
fn a_full_volume_turns_at_half_the_rate_and_serves_behind_a_warm_start() {
    let _memory = crate::host::plan::tests::holding_mib(390);
    on_its_pace(turned_at_half_the_rate);
}

fn turned_at_half_the_rate() {
    let mut ground = ground(NARROW);
    let mut load = load(600, 1);
    let fills = Ask::Fills {
        pace: Pace::Half(WRITE_RATE / 253_888),
        sends: 1_600,
        passes: 0,
    };
    let full = lived(
        &mut ground,
        &mut load,
        &[Ask::Standing, fills],
        (&[], false),
    );
    assert!(timely(full.cut.as_deref()), "{:?}", full.cut);
    unrefused(&full.phases[1], 1_600);
    let rests = (NARROW.volume_bytes / 4096).div_ceil(63);
    assert!(
        full.evicted >= 600 + 1_600 - rests,
        "{} {rests}",
        full.evicted
    );
    let stated: Vec<Option<u64>> = full
        .report
        .evicted
        .iter()
        .map(|phase| phase.as_u64())
        .collect();
    let [Some(lay), Some(turned)] = stated[..] else {
        panic!("a count for each phase: {stated:?}");
    };
    assert_eq!(lay, 0, "the volume holds the 600 of the lay");
    assert!(
        (600 + 1_600 - rests..=full.evicted).contains(&turned),
        "{turned}"
    );

    let warm = lived(&mut ground, &mut load, &[HITS], (&[], false));
    assert_eq!((warm.report.start, warm.cut), ("warm", None));
    unrefused(&warm.phases[1], 600);
    assert_eq!((warm.phases[1].name, warm.phases[1].ended), ("hits", 600));
}

#[test]
fn a_start_behind_a_stop_or_a_kill_serves_what_the_owner_before_it_answered() {
    on_its_pace(served_behind_a_stop_or_a_kill);
}

fn served_behind_a_stop_or_a_kill() {
    for kills in [false, true] {
        let mut ground = ground(NARROW);
        let mut load = load(600, 1);
        let lives = [
            ("fresh", &[Ask::Standing, HITS][..], kills),
            ("warm", &[HITS][..], false),
        ];
        for (start, asks, kills) in lives {
            let lived = lived(&mut ground, &mut load, asks, (&[], kills));
            let report = &lived.report;
            assert_eq!((report.start, report.closed_cleanly), (start, !kills));
            assert_eq!(lived.cut, None);
            let hits = lived.phases.last().expect("the hits");
            unrefused(hits, 600);
            assert_eq!(hits.ended, 600, "{start} {kills}");
        }
    }
}

const TAPE: &str = "\
{\"form\":1,\"kind\":\"hdd\",\"seed\":7,\"workload_sha256\":\"0000000000000000000000000000000000000000000000000000000000000000\"}
{\"section\":\"load\",\"rows\":3}
[null,\"fill\",0,0,1]
[null,\"fill\",1,1,1]
[null,\"fill\",2,0,1]
{\"section\":\"open\",\"rows\":4,\"rate\":10}
[0,\"get\",1,1,1]
[100000,\"get\",3,0,1]
[200000,\"get\",3,0,1]
[300000,\"get\",0,0,1]
{\"section\":\"saturation\",\"rows\":3}
[null,\"get\",2,0,1]
[null,\"get\",0,0,1]
[null,\"get\",2,0,1]
";
const LAID: (&str, &[&str]) = (
    "load",
    &[
        "fill 0 16000 acked",
        "fill 1 253824 acked",
        "fill 2 16000 acked",
    ],
);
const STEADY: (&str, &[&str]) = (
    "steady",
    &[
        "fill 3 16000 acked",
        "get 0 16000 hit",
        "get 1 253824 hit",
        "get 3 16000 hit",
        "get 3 16000 miss",
    ],
);
const SATURATED: (&str, &[&str]) = (
    "saturation",
    &[
        "get 0 16000 hit",
        "get 0 16000 hit",
        "get 2 16000 hit",
        "get 2 16000 hit",
        "get 2 16000 hit",
    ],
);

fn listed(text: &str) -> Vec<(String, Vec<String>)> {
    let word = |value: &serde_json::Value| value.as_str().expect("a word").to_owned();
    let mut phases: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines().skip(1) {
        let line: serde_json::Value = serde_json::from_str(line).expect("a line of the samples");
        if line.get("begin_us").is_some() {
            phases.push((word(&line["phase"]), Vec::new()));
        }
        if let Some([_, _, _, op, key, bytes, outcome]) = line.as_array().map(Vec::as_slice) {
            let row = format!("{} {key} {bytes} {}", word(op), word(outcome));
            phases.last_mut().expect("an open phase").1.push(row);
        }
    }
    phases.iter_mut().for_each(|(_, rows)| rows.sort());
    phases
}

#[test]
fn a_tape_plays_on_an_hdd_volume_and_each_answer_is_a_row_of_the_samples() {
    on_its_pace(played_from_a_tape);
}

fn played_from_a_tape() {
    let steady = TAPE.find("[0,").expect("the first open row");
    let closed = TAPE.find("{\"section\":\"saturation\"");
    let closed = closed.expect("the last section");
    let unopened = format!("{}{}", &TAPE[..steady], &TAPE[closed..]);
    let unopened = unopened.replace("\"rows\":4,\"rate\":10", "\"rows\":0,\"rate\":10");
    let sections = [
        (TAPE, &[LAID, STEADY, SATURATED][..]),
        (unopened.as_str(), &[LAID, SATURATED][..]),
    ];
    for (text, behind) in sections {
        let tape = Tape::parse(text).expect("the tape");
        let plays = Plays {
            ceiling: 2,
            flood: false,
        };
        let sections = Sections::of(&tape, 2, plays, false).expect("the sections");
        let named = sections.asks();
        let asks: Vec<Ask<'_>> = named.iter().map(|&(_, ask)| ask).collect();
        let pool = Pool::drawn(11, LARGE.staged(), 4 * BLOCKS * BLOCK).expect("a pool");
        let (laid, asked) = (tape.load(), tape.saturation());
        let load = Load::new(
            laid,
            asked,
            vec![SMALL, LARGE],
            pool,
            Compare::Whole,
            late_ns(KIND),
        );
        let mut load = load.expect("a load");
        let lived = lived(&mut ground(NARROW), &mut load, &asks, (&[], false));
        assert!(timely(lived.cut.as_deref()), "{:?}", lived.cut);
        let to = (tape.header(), "one", FILE_LIMIT);
        let samples = samples(to, &named, load.classes(), &lived.rounds).expect("the samples");
        let owed = behind.iter().map(|(name, rows)| {
            let rows = rows.iter().map(|row| (*row).to_owned()).collect::<Vec<_>>();
            ((*name).to_owned(), rows)
        });
        let ran = if lived.cut.is_some() { 2 } else { behind.len() };
        assert_eq!(listed(samples.text()), owed.take(ran).collect::<Vec<_>>());
    }
}

/// The volume holds at most `keys_max` objects, and the owner evicts the oldest first.
const FULL: u64 = 1_200;
const ASKED: u64 = 8;

/// The open section asks the [`ASKED`] oldest keys, the youngest, and the oldest again, 50 ms apart.
fn full_tape(keys: u64) -> Tape {
    let head = TAPE.lines().next().expect("the tape's head");
    let load: String = (0..keys)
        .map(|key| format!("[null,\"fill\",{key},1,1]\n"))
        .collect();
    let (old, young) = (0..ASKED, keys - ASKED..keys);
    let asked = old.clone().chain(young).chain(old).enumerate();
    let open: String = asked
        .map(|(at, key)| format!("[{},\"get\",{key},1,1]\n", at * 50_000))
        .collect();
    let gets: String = (0..keys)
        .map(|at| format!("[null,\"get\",{},1,1]\n", keys - 1 - at % ASKED))
        .collect();
    let text = format!(
        "{head}\n{{\"section\":\"load\",\"rows\":{keys}}}\n{load}{{\"section\":\"open\",\"rows\":{},\"rate\":20}}\n{open}{{\"section\":\"saturation\",\"rows\":{keys}}}\n{gets}",
        3 * ASKED
    );
    Tape::parse(&text).expect("the tape")
}

fn filled(keys: u64) -> (Lived, Vec<(String, Vec<String>)>) {
    filled_by(&full_tape(keys), keys)
}

fn filled_by(tape: &Tape, above: u64) -> (Lived, Vec<(String, Vec<String>)>) {
    let plays = Plays {
        ceiling: 4,
        flood: false,
    };
    let sections = Sections::of(tape, 2, plays, true).expect("the sections");
    let named = sections.asks();
    let asks: Vec<Ask<'_>> = named.iter().map(|&(_, ask)| ask).collect();
    let pool = Pool::drawn(11, LARGE.staged(), 4 * BLOCKS * BLOCK).expect("a pool");
    let (laid, asked) = (tape.load(), tape.saturation());
    let load = Load::new(
        laid,
        asked,
        vec![SMALL, LARGE],
        pool,
        Compare::Whole,
        late_ns(KIND),
    );
    let mut load = load.expect("a load").filling(above);
    let lived = lived(&mut ground(NARROW), &mut load, &asks, (&[], false));
    assert!(timely(lived.cut.as_deref()), "{:?}", lived.cut);
    let to = (tape.header(), "one", FILE_LIMIT);
    let samples = samples(to, &named, load.classes(), &lived.rounds).expect("the samples");
    (lived, listed(samples.text()))
}

#[test]
fn a_full_volume_s_tape_misses_each_evicted_key_once_and_fills_it_behind_the_miss() {
    let _memory = crate::host::plan::tests::holding_mib(390);
    on_its_pace(missed_once_and_filled);
}

fn missed_once_and_filled() {
    let (lived, listed) = filled(FULL);
    let rows = |ops: &dyn Fn(&str) -> bool, at: usize| -> Vec<&String> {
        listed[at].1.iter().filter(|row| ops(row)).collect()
    };
    let acked = rows(&|row| row.ends_with("acked"), 0).len() as u64;
    assert_eq!((listed[0].0.as_str(), acked), ("load", FULL));
    let steady: Vec<String> = [("fill", "acked"), ("get", "hit"), ("get", "miss")]
        .into_iter()
        .flat_map(|(op, end)| {
            let old = (0..ASKED).map(move |key| (op, key, end));
            let young = (FULL - ASKED..FULL).map(move |key| (op, key, end));
            let young = young.filter(move |_| (op, end) == ("get", "hit"));
            old.chain(young)
        })
        .map(|(op, key, end)| format!("{op} {key} 253824 {end}"))
        .collect();
    let sorted = |mut rows: Vec<String>| {
        rows.sort();
        rows
    };
    assert_eq!(
        (listed[1].0.as_str(), &listed[1].1),
        ("steady", &sorted(steady))
    );

    let steady = &lived.phases[1];
    let counts = (
        steady.missed,
        steady.standing_missed,
        steady.fills_offered,
        steady.spared,
    );
    assert_eq!(counts, (ASKED, ASKED, ASKED, 0));
    let evicted: Vec<u64> = lived
        .report
        .evicted
        .iter()
        .filter_map(serde_json::Value::as_u64)
        .collect();
    let stated = serde_json::to_value(&lived.report).expect("the report");
    let ends = [0, 1, 2].map(|at| &stated["journal"][at]["end"]);
    for end in ends {
        assert_eq!(
            end["blocks_in_use"], end["blocks_sealed"],
            "no pass freed a block"
        );
    }
    assert!(ends[0]["blocks_in_use"].as_u64() > Some(0));
    if lived.cut.is_none() {
        let hits = &stated["commands"][2];
        assert_eq!(
            (&hits["reads"]["count"], &hits["writes"]["count"]),
            (&10.into(), &0.into())
        );
    }
    let held = NARROW.keys_max;
    assert_eq!(lived.phases[0].topped, 0, "the lay's own fills evict");
    assert!(evicted[0] >= FULL - held, "{evicted:?}");
    assert!(
        evicted[0] + evicted[1] >= FULL + ASKED - held,
        "{evicted:?}"
    );
    if lived.cut.is_none() {
        let asked: Vec<String> = (0..10)
            .map(|at| format!("get {} 253824 hit", FULL - 1 - at % ASKED))
            .collect();
        assert_eq!(
            (listed[2].0.as_str(), &listed[2].1),
            ("saturation", &sorted(asked))
        );
    }
}

/// 600 objects fit the volume, so the tape alone evicts nothing.
#[test]
fn a_full_volume_s_lay_goes_on_past_a_tape_that_fits_until_the_owner_evicts() {
    let _memory = crate::host::plan::tests::holding_mib(360);
    on_its_pace(laid_until_the_owner_evicts);
}

fn laid_until_the_owner_evicts() {
    let (lived, listed) = filled(600);
    let lay = &lived.phases[0];
    let evicted = lived.report.evicted[0].as_u64().expect("a count");
    assert!(lay.topped > 0 && evicted > 0, "{} {evicted}", lay.topped);
    let rests = (NARROW.volume_bytes / 4096).div_ceil(63);
    assert!(
        600 + lay.topped - evicted <= rests,
        "{} {evicted}",
        lay.topped
    );
    let acked = listed[0]
        .1
        .iter()
        .filter(|row| row.ends_with("acked"))
        .count() as u64;
    assert_eq!(acked, 600 + lay.topped);
}

const FILLS: &str = r#"{
  "kind": "hdd",
  "inputs": [],
  "sizes": {
    "object_bytes": [16000, 253824],
    "metadata_bytes": [64, 64],
    "weights": [1, 1],
    "large_object_bytes": 253824,
    "volume_gib": 1,
    "population_objects": 600,
    "keys": "uniform"
  },
  "rates": {
    "concurrency": 8,
    "requests_per_second": 300,
    "miss_share": 0.999999999,
    "raw_flush": false
  },
  "durations": {
    "steady_s": 4,
    "saturation_s": 1,
    "restart_span_s": 1,
    "refill_cap_s": 60
  },
  "seeds": [7]
}"#;

#[test]
fn a_tape_whose_fills_pass_the_whole_payload_is_refused_for_a_fresh_volume_and_plays_whole_on_a_full_one()
 {
    let _memory = crate::host::plan::tests::holding_mib(390);
    on_its_pace(refused_when_fresh_and_played_when_full);
}

fn refused_when_fresh_and_played_when_full() {
    const LAID: u64 = 600;
    const NEW: u64 = 1_200;
    const ABOVE: u64 = 424;
    let head = TAPE.lines().next().expect("the tape's head");
    let load: String = (0..LAID)
        .map(|key| format!("[null,\"fill\",{key},1,1]\n"))
        .collect();
    let open: String = (0..NEW)
        .map(|at| format!("[{},\"get\",{},1,1]\n", at * 1_000_000 / 300, LAID + at))
        .collect();
    let gets: String = (0..LAID)
        .map(|key| format!("[null,\"get\",{key},1,1]\n"))
        .collect();
    let text = format!(
        "{head}\n{{\"section\":\"load\",\"rows\":{LAID}}}\n{load}{{\"section\":\"open\",\"rows\":{NEW},\"rate\":300}}\n{open}{{\"section\":\"saturation\",\"rows\":{LAID}}}\n{gets}"
    );
    let tape = Tape::parse(&text).expect("the tape");

    let workload = Workload::parse(FILLS.as_bytes()).expect("the workload");
    let fresh = workload.plan("one", NARROW.volume_bytes, u64::MAX);
    let refused = workload.sized(&fresh, &tape).expect_err("no room");
    assert!(refused.contains("a tenure's payload offers"), "{refused}");
    let full = super::phases::Plan {
        full: true,
        ..fresh
    };
    let sized = workload.sized(&full, &tape).expect("a full volume's plan");
    assert_eq!(sized.shape.keys + ABOVE, NARROW.keys_max);

    let (lived, listed) = filled_by(&tape, LAID + NEW);
    let mut fills: Vec<String> = (LAID..LAID + NEW)
        .map(|key| format!("fill {key} 253824 acked"))
        .collect();
    fills.sort();
    assert_eq!(
        (listed[1].0.as_str(), &listed[1].1),
        ("steady", &fills),
        "{:?}",
        lived.cut
    );
    let rests = (NARROW.volume_bytes / 4096).div_ceil(63);
    assert!(lived.evicted >= LAID + NEW - rests, "{}", lived.evicted);
}
}
