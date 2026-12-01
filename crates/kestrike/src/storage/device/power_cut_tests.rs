//! The tests exercise the volatile write cache and power cuts directly on `SimDisk`. `Bare` and `Hiding` share `NVME` attach facts, which report no cache; `Reporting` and `Early` share `CD02` attach facts, which report one.

use std::collections::HashSet;

use super::super::test_platform::TestPlatform;
use super::identify::TransferLimits;
use super::identify_fixture::{EBS, Fields, SERIAL, facts_sized};
use super::sim::{
    CacheSetting, Cut, Delivery, Event, Fault, Mode, REPORTED, Report, SCRIPT, SimConfig,
    SimControl, SimDisk, Stage, StatusForm, media, sim_attached,
};
use super::sim_tests::{LEN, TWO_MIB, arena, pick, submit, token};
use super::{
    Buffer, BufferArena, Classification, CommandToken, DeviceRange, DeviceStatus, Operation,
    PoolKind, RefusalReason, SECTOR,
};

const CAPACITY: u64 = 1 << 20;
const SEEDS: u64 = 32;

const NVME: Fields = Fields {
    vid: 0x1d0f,
    serial: SERIAL,
    model: "Amazon EC2 NVMe Instance Storage",
    mdts: 6,
    ctratt: 0,
    oncs: 0,
    vwc: 0,
    awun: 0,
    awupf: 0,
    nsfeat: 0,
    lbads: 9,
    nawun: 0,
    nawupf: 0,
    nabo: 0,
    nabspf: 0,
    vendor: None,
    limits: TransferLimits {
        namespace_max: 131_072,
        boundary: 0,
        command: 131_072,
    },
};

const CD02: Fields = Fields {
    vwc: 1,
    limits: TransferLimits {
        namespace_max: 262_144,
        boundary: 0,
        command: 262_144,
    },
    ..NVME
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bare,
    Qualified,
    Reporting,
    Early,
    Hiding,
    HidingQualified,
}

fn device(kind: Kind, cost: u64, journal_bytes: usize) -> (SimDisk, SimControl) {
    let config = SimConfig {
        seed: 3,
        capacity: CAPACITY,
        queue_depth: 16,
        max_transfer: 262_144,
        form: StatusForm::Nvme,
        mode: Mode::Modeled {
            backing_len: TWO_MIB,
        },
        script: SCRIPT,
    };
    let fields = match kind {
        Kind::Qualified | Kind::HidingQualified => EBS,
        Kind::Bare | Kind::Hiding => NVME,
        Kind::Reporting | Kind::Early => CD02,
    };
    let (disk, control) =
        sim_attached(config, media(CAPACITY), facts_sized(fields, CAPACITY / 512));
    let delivery = match kind {
        Kind::Bare | Kind::Qualified => None,
        Kind::Reporting => Some(Delivery::Covered),
        Kind::Early => Some(Delivery::Early),
        Kind::Hiding | Kind::HidingQualified => Some(Delivery::Hidden),
    };
    let setting = delivery.map(|delivery| CacheSetting {
        delivery,
        journal_bytes,
        cost,
    });
    if let Some(setting) = setting.filter(|&setting| setting != REPORTED) {
        control.set_cache(setting);
    }
    control.write_device(0, &seeded());
    (disk, control)
}

fn seeded() -> Vec<u8> {
    (0..CAPACITY as usize).map(|at| (at % 251) as u8).collect()
}

fn pattern(raw: u64) -> Vec<u8> {
    (0..LEN as usize)
        .map(|at| (at as u64 * 7 + raw * 31) as u8 ^ 0xA5)
        .collect()
}

fn block(index: u64) -> DeviceRange {
    DeviceRange::new(index * u64::from(LEN), LEN).unwrap()
}

struct Write {
    token: CommandToken,
    range: DeviceRange,
    bytes: Vec<u8>,
}

struct Outcome {
    cut: Cut,
    waiting: [usize; 3],
    journaled: [usize; 3],
    media: Vec<u8>,
}

fn sum(total: &mut [usize; 3], counts: [usize; 3]) {
    for (total, count) in total.iter_mut().zip(counts) {
        *total += count;
    }
}

struct Run<'a> {
    arena: &'a BufferArena<TestPlatform>,
    kind: Kind,
    disk: SimDisk,
    control: SimControl,
    buffers: Vec<Buffer<'a>>,
    writes: Vec<Write>,
    delivered: Vec<CommandToken>,
    early: Vec<CommandToken>,
}

impl<'a> Run<'a> {
    fn new(
        arena: &'a BufferArena<TestPlatform>,
        kind: Kind,
        cost: u64,
        journal_bytes: usize,
    ) -> Self {
        let (disk, control) = device(kind, cost, journal_bytes);
        Self {
            arena,
            kind,
            disk,
            control,
            buffers: Vec::new(),
            writes: Vec::new(),
            delivered: Vec::new(),
            early: Vec::new(),
        }
    }

    fn write(&mut self, raw: u64, range: DeviceRange) {
        let buffer = (self.arena.acquire(PoolKind::ReceiveWrite))
            .or_else(|_| self.arena.acquire(PoolKind::ReadResponse))
            .unwrap();
        let bytes = pattern(raw)[..range.byte_len() as usize].to_vec();
        let memory = buffer.range(range.byte_len()).unwrap();
        self.control.write_host(memory.offset(), &bytes);
        submit(&mut self.disk, Operation::Write, raw, range, &buffer).unwrap();
        self.buffers.push(buffer);
        self.writes.push(Write {
            token: token(raw),
            range,
            bytes,
        });
    }

    fn pick(&mut self) {
        let durable = self.durable();
        for completion in pick(&mut self.disk, 16).0 {
            let success = completion.status.classify(LEN) == Classification::Success;
            if success && !durable.contains(&completion.token) {
                self.early.push(completion.token);
            }
            self.delivered.push(completion.token);
        }
    }

    fn assert_gate(&self) {
        assert!(
            self.early.is_empty(),
            "a write's success was delivered before a flush step covered it: {:?}\n{}",
            self.early,
            self.control.describe()
        );
    }

    fn executed(&self) -> Vec<(CommandToken, usize)> {
        assert_eq!(self.control.evicted(), 0, "the event ring holds the run");
        let ours = |token: &CommandToken| self.writes.iter().any(|write| write.token == *token);
        let mut executed = Vec::new();
        for event in self.control.events() {
            if let Event::Executed { token, len, .. } = event
                && ours(&token)
            {
                executed.push((token, len));
            }
        }
        executed
    }

    fn durable(&self) -> HashSet<CommandToken> {
        if matches!(self.kind, Kind::Bare | Kind::Qualified) {
            return self
                .executed()
                .into_iter()
                .map(|(token, _)| token)
                .collect();
        }
        let ours = |token: &CommandToken| self.writes.iter().any(|write| write.token == *token);
        let (mut executed, mut step, mut durable) = (HashSet::new(), None, HashSet::new());
        for event in self.control.events() {
            match event {
                Event::Executed { token, .. } if ours(&token) => {
                    executed.insert(token);
                }
                Event::FlushBegan => step = Some(executed.clone()),
                Event::Flushed => durable.extend(step.take().expect("a step ends after it began")),
                Event::WrittenBack(token) => {
                    durable.insert(token);
                }
                _ => {}
            }
        }
        durable
    }

    fn image(&self) -> Vec<u8> {
        let mut image = seeded();
        for (token, len) in self.executed() {
            let write = self
                .writes
                .iter()
                .find(|write| write.token == token)
                .unwrap();
            let start = write.range.start() as usize;
            image[start..start + len].copy_from_slice(&write.bytes[..len]);
        }
        image
    }

    fn cut(&mut self, seed: u64) -> Outcome {
        let durable = self.durable();
        let before = self.control.device(0, CAPACITY as usize);
        assert!(
            before == self.image(),
            "the media holds every executed write before the cut"
        );
        let cut = self.control.cut(seed);
        let after = self.control.device(0, CAPACITY as usize);
        let changed: Vec<u64> = (0..CAPACITY as usize / SECTOR)
            .map(|index| index * SECTOR)
            .filter(|&at| before[at..at + SECTOR] != after[at..at + SECTOR])
            .map(|at| at as u64)
            .collect();
        assert_eq!(
            cut.sectors, changed,
            "the cut returns the sectors it changed"
        );
        let exposed: Vec<&Write> = (self.writes.iter())
            .filter(|write| !durable.contains(&write.token))
            .collect();
        let inside = |at: u64, write: &Write| write.range.start() <= at && at < write.range.end();
        for &at in &cut.sectors {
            assert!(
                exposed.iter().any(|write| inside(at, write)),
                "sector {at} changed outside every write that no flush covered\n{}",
                self.control.describe()
            );
        }
        let alone = |write: &&&Write| {
            let overlaps = |other: &Write| {
                other.token != write.token
                    && other.range.start() < write.range.end()
                    && write.range.start() < other.range.end()
            };
            !self.writes.iter().any(overlaps)
        };
        let seeded = seeded();
        let executed: Vec<CommandToken> = (self.executed().into_iter())
            .map(|(token, _)| token)
            .collect();
        let (mut waiting, mut journaled) = ([0; 3], [0; 3]);
        for write in exposed.iter().filter(alone) {
            let counts = match executed.contains(&write.token) {
                true => &mut journaled,
                false => &mut waiting,
            };
            let start = write.range.start() as usize;
            for (index, sector) in after[start..start + write.bytes.len()]
                .chunks(SECTOR)
                .enumerate()
            {
                let at = start + index * SECTOR;
                let class = if *sector == seeded[at..at + SECTOR] {
                    0
                } else if *sector == write.bytes[index * SECTOR..][..SECTOR] {
                    1
                } else {
                    2
                };
                counts[class] += 1;
            }
        }
        let refused = submit(
            &mut self.disk,
            Operation::Write,
            99,
            block(9),
            &self.buffers[0],
        );
        assert_eq!(refused.unwrap_err().reason, RefusalReason::DeviceGone);
        assert_eq!(
            self.control.outstanding(),
            0,
            "the cut drops every command and completion"
        );
        assert_eq!(cut.report, self.report());
        Outcome {
            cut,
            waiting,
            journaled,
            media: after,
        }
    }

    fn report(&self) -> Report {
        match self.kind {
            Kind::Bare | Kind::Qualified | Kind::Reporting => Report::Honest,
            Kind::Early | Kind::Hiding | Kind::HidingQualified => Report::Lying,
        }
    }
}

fn tokens(raws: &[u64]) -> Vec<CommandToken> {
    raws.iter().map(|&raw| token(raw)).collect()
}

fn states(arena: &BufferArena<TestPlatform>, kind: Kind, seed: u64) -> Outcome {
    let mut run = Run::new(arena, kind, 10, REPORTED.journal_bytes);
    for (raw, index) in [(1, 0), (2, 1), (3, 2), (4, 2), (5, 3), (6, 4)] {
        run.write(raw, block(index));
    }
    run.control.post(token(1));
    run.pick();
    run.control.advance_to(10);
    run.control.post(token(2));
    run.pick();
    run.control.advance_to(15);
    run.control.execute(token(3));
    run.control.post(token(4));
    run.pick();
    run.control.hold(token(6));
    let (durable, delivered): (&[u64], &[u64]) = match kind {
        Kind::Bare | Kind::Qualified => (&[1, 2, 3, 4], &[1, 2, 4]),
        Kind::Reporting => (&[1], &[1]),
        Kind::Early => (&[1], &[1, 2, 4]),
        Kind::Hiding | Kind::HidingQualified => (&[], &[1, 2, 4]),
    };
    assert_eq!(run.durable(), tokens(durable).into_iter().collect());
    assert_eq!(
        run.delivered,
        tokens(delivered),
        "{}",
        run.control.describe()
    );
    if kind == Kind::Reporting {
        run.assert_gate();
    }
    run.cut(seed)
}

#[test]
fn a_cut_over_writes_in_each_state_changes_only_sectors_of_writes_no_flush_covered() {
    let arena = arena();
    for kind in [Kind::Bare, Kind::Reporting, Kind::Early, Kind::Hiding] {
        let (mut waiting, mut journaled) = ([0; 3], [0; 3]);
        for seed in 0..SEEDS {
            let outcome = states(&arena, kind, seed);
            sum(&mut waiting, outcome.waiting);
            sum(&mut journaled, outcome.journaled);
        }
        assert!(
            waiting.iter().all(|&count| count > 0),
            "{kind:?}: waiting writes end old, new and garbage: {waiting:?}"
        );
        if kind == Kind::Bare {
            assert_eq!(journaled, [0; 3], "a disk without a cache journals nothing");
        } else {
            assert!(
                journaled.iter().all(|&count| count > 0),
                "{kind:?}: journaled writes end old, new and garbage: {journaled:?}"
            );
        }
    }
}

#[test]
fn a_cut_replays_from_its_seed() {
    let arena = arena();
    let first = states(&arena, Kind::Hiding, 5);
    let again = states(&arena, Kind::Hiding, 5);
    assert_eq!(first.cut, again.cut);
    assert!(first.media == again.media);
    let other = states(&arena, Kind::Hiding, 6);
    assert!(
        first.media != other.media,
        "another seed draws another landing"
    );
}

#[test]
fn a_write_that_executes_while_a_step_runs_waits_for_the_next_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 10, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.write(2, block(1));
    run.control.post(token(1));
    run.control.advance_to(5);
    run.control.post(token(2));
    assert_eq!(
        run.control.next_due(),
        Some(10),
        "the first step ends at 10"
    );
    run.control.advance_to(10);
    run.control.tick(0);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    assert_eq!(run.durable(), HashSet::from([token(1)]));
    run.control.advance_to(19);
    run.control.tick(0);
    run.pick();
    assert_eq!(
        run.delivered,
        tokens(&[1]),
        "the second step began at 10 and takes 10"
    );
    run.control.advance_to(20);
    run.control.tick(0);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1, 2]));
    run.assert_gate();
    assert!(run.cut(7).cut.sectors.is_empty());
}

#[test]
fn the_covering_step_opens_the_gate_at_cost_zero_on_the_next_turn() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.control.post(token(1));
    run.pick();
    assert!(run.delivered.is_empty(), "{}", run.control.describe());
    run.control.tick(0);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.assert_gate();
}

#[test]
#[should_panic(expected = "a write's success was delivered before a flush step covered it")]
fn the_early_setting_fails_the_gate_check() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Early, REPORTED.cost, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    run.pick();
    run.control.tick(0);
    run.pick();
    run.assert_gate();
}

#[test]
fn a_refused_selection_runs_no_flush_step() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.control.post(token(1));
    let events = run.control.events();
    assert!(run.control.select(Stage::Execute, 9).is_err());
    assert_eq!(run.control.events(), events);
    assert_eq!(run.control.deliverable(), 0);
}

#[test]
fn a_failed_or_torn_write_on_a_reporting_device_is_delivered_as_today() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 1000, REPORTED.journal_bytes);
    run.write(1, block(1));
    run.write(2, block(2));
    run.control
        .fault(token(1), Fault::Status(DeviceStatus::Nvme(0x0004)));
    run.control.fault(token(2), Fault::TornWrite { sectors: 4 });
    run.control.post(token(1));
    run.control.post(token(2));
    run.pick();
    assert_eq!(run.delivered, tokens(&[1, 2]), "{}", run.control.describe());
    assert!(!run.control.events().contains(&Event::Flushed));
    run.assert_gate();
    let torn = block(2).start()..block(2).start() + 4 * SECTOR as u64;
    let mut changed = 0;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Reporting, 1000, REPORTED.journal_bytes);
        run.write(2, block(2));
        run.control.fault(token(2), Fault::TornWrite { sectors: 4 });
        run.control.post(token(2));
        let outcome = run.cut(seed);
        assert!(
            outcome.cut.sectors.iter().all(|at| torn.contains(at)),
            "{:?}",
            outcome.cut
        );
        changed += outcome.cut.sectors.len();
    }
    assert!(changed > 0, "the cut reaches the torn prefix");
}

#[test]
fn a_cut_inside_a_step_of_positive_cost_loses_the_write_whose_gate_it_holds_closed() {
    let arena = arena();
    let mut journaled = [0; 3];
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.control.post(token(1));
        run.control.advance_to(4);
        run.control.tick(0);
        run.pick();
        assert!(run.delivered.is_empty(), "the step ends at 5");
        sum(&mut journaled, run.cut(seed).journaled);
    }
    assert!(journaled.iter().all(|&count| count > 0), "{journaled:?}");
}

#[test]
fn a_full_journal_writes_back_its_oldest_write_which_keeps_its_bytes() {
    let arena = arena();
    for kind in [Kind::Hiding, Kind::Reporting] {
        let mut run = Run::new(&arena, kind, 1000, 2 * LEN as usize);
        for raw in 1..=3 {
            run.write(raw, block(raw));
            run.control.post(token(raw));
        }
        run.pick();
        assert!(run.control.events().contains(&Event::WrittenBack(token(1))));
        assert_eq!(run.durable(), HashSet::from([token(1)]), "{kind:?}");
        if kind == Kind::Reporting {
            assert_eq!(run.delivered, tokens(&[1]));
            run.assert_gate();
        }
        run.cut(5);
    }
    let mut run = Run::new(&arena, Kind::Hiding, 0, LEN as usize / 2);
    run.write(1, block(0));
    run.control.post(token(1));
    assert_eq!(
        run.durable(),
        HashSet::from([token(1)]),
        "a write past the whole journal"
    );
    assert!(run.cut(3).cut.sectors.is_empty());
}

#[test]
fn a_cut_lands_a_waiting_write_the_profile_qualifies_whole_old_or_whole_new() {
    let arena = arena();
    let mut outcomes = HashSet::new();
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Qualified, 0, 0);
        assert!(
            run.control
                .profile()
                .is_some_and(|profile| profile.qualifies(block(1)))
        );
        run.write(1, block(1));
        let media = run.cut(seed).media;
        let after = &media[LEN as usize..2 * LEN as usize];
        if *after == seeded()[LEN as usize..2 * LEN as usize] {
            outcomes.insert("old");
        } else {
            assert!(*after == pattern(1), "a qualified write lands whole");
            outcomes.insert("new");
        }
    }
    assert_eq!(outcomes.len(), 2, "{outcomes:?}");
}

#[test]
fn a_cut_keeps_each_qualified_journaled_write_whole_under_a_newer_overlapping_one() {
    let arena = arena();
    let (inner, outer) = (
        DeviceRange::new(4096, 4096).unwrap(),
        DeviceRange::new(0, 8192).unwrap(),
    );
    let seeded = seeded();
    let mut outcomes = HashSet::new();
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::HidingQualified, 0, REPORTED.journal_bytes);
        let profile = run.control.profile().unwrap();
        assert!(profile.qualifies(inner) && profile.qualifies(outer));
        run.write(1, inner);
        run.write(2, outer);
        run.control.post(token(1));
        run.control.post(token(2));
        let media = run.cut(seed).media;
        let (low, high) = (&media[..4096], &media[4096..8192]);
        let outcome = if *low == pattern(2)[..4096] && *high == pattern(2)[4096..8192] {
            "outer"
        } else if *low == seeded[..4096] && *high == pattern(1)[..4096] {
            "inner"
        } else if *low == seeded[..4096] && *high == seeded[4096..8192] {
            "old"
        } else {
            panic!("seed {seed}: a qualified write ends torn");
        };
        outcomes.insert(outcome);
    }
    assert_eq!(outcomes.len(), 3, "{outcomes:?}");
}

#[test]
#[should_panic(expected = "a cache delivery the facts contradict")]
fn a_device_whose_facts_report_a_cache_refuses_to_hide_it() {
    let (_disk, control) = device(Kind::Reporting, 0, REPORTED.journal_bytes);
    control.set_cache(CacheSetting {
        delivery: Delivery::Hidden,
        ..REPORTED
    });
}

#[test]
#[should_panic(expected = "a cache delivery the facts contradict")]
fn a_device_whose_facts_report_no_cache_refuses_to_show_one() {
    let (_disk, control) = device(Kind::Bare, 0, REPORTED.journal_bytes);
    control.set_cache(REPORTED);
}
