//! The tests exercise the volatile write cache and power cuts directly on `SimDisk`. `Bare` and `Hiding` attach the `NVME_CD01` fixture, whose facts report no cache; `Reporting` and `Early` attach the `HDD_CD02` fixture, whose facts report one.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use super::super::test_platform::TestPlatform;
use super::identify::{AttachFacts, IdentifyRaw, IdentifySnapshot};
use super::identify_fixture::{EBS, HDD_CD02, NVME_CD01, facts_sized};
use super::sim::{
    CacheSetting, Cut, DAMAGE_XOR, Delivery, Effect, Event, Fault, Media, Mode, Omission,
    QuiesceMode, REPORTED, Report, SCRIPT, SimConfig, SimControl, SimDisk, Stage, StatusForm,
    media, sim_attached,
};
use super::sim_tests::{LEN, TWO_MIB, arena, block, pick, submit, token};
use super::{
    Buffer, BufferArena, Classification, CommandToken, DeviceRange, DeviceStatus, Disk, Operation,
    PoolKind, QuiesceStatus, RefusalReason, SECTOR, SubmitRefusal,
};
use crate::storage::IO_UNIT;
use crate::storage::seeded::SplitMix64;

const CAPACITY: u64 = 1 << 20;
const SEEDS: u64 = 32;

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
    device_over(kind, cost, journal_bytes, seeded_media(CAPACITY))
}

const MODELED: Mode = Mode::Modeled {
    backing_len: TWO_MIB,
};

fn device_over(kind: Kind, cost: u64, journal_bytes: usize, store: Media) -> (SimDisk, SimControl) {
    shaped(kind, cost, journal_bytes, store, StatusForm::Nvme, MODELED)
}

fn config(form: StatusForm, mode: Mode) -> SimConfig {
    SimConfig {
        seed: 3,
        capacity: CAPACITY,
        queue_depth: 16,
        max_transfer: 262_144,
        form,
        mode,
        script: SCRIPT,
    }
}

fn shaped(
    kind: Kind,
    cost: u64,
    journal_bytes: usize,
    store: Media,
    form: StatusForm,
    mode: Mode,
) -> (SimDisk, SimControl) {
    let config = config(form, mode);
    let fields = match kind {
        Kind::Qualified | Kind::HidingQualified => EBS,
        Kind::Bare | Kind::Hiding => NVME_CD01,
        Kind::Reporting | Kind::Early => HDD_CD02,
    };
    let (disk, control) = sim_attached(config, store, facts_sized(fields, CAPACITY / 512));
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
    (disk, control)
}

fn seeded() -> Vec<u8> {
    (0..CAPACITY as usize).map(|at| (at % 251) as u8).collect()
}

fn seeded_media(capacity: u64) -> Media {
    let store = media(capacity);
    store.borrow_mut()[..CAPACITY as usize].copy_from_slice(&seeded());
    store
}

/// A control byte in the model text makes the Identify decode refuse the page.
fn malformed_cd02() -> AttachFacts {
    let mut facts = facts_sized(HDD_CD02, CAPACITY / 512);
    let raw = facts.identify.raw();
    let (mut controller, namespace) = (Box::new(*raw.controller()), Box::new(*raw.namespace()));
    let mut model = b"Amazon EC2 NVMe\x07".to_vec();
    model.resize(40, b' ');
    controller[24..64].copy_from_slice(&model);
    facts.identify = IdentifySnapshot::new(
        IdentifyRaw::from_parts(raw.record().nsid, controller, namespace),
        HDD_CD02.limits,
    );
    facts
}

fn pattern(raw: u64) -> Vec<u8> {
    (0..LEN as usize)
        .map(|at| (at as u64 * 7 + raw * 31 + (at / SECTOR) as u64 * 101) as u8 ^ 0xA5)
        .collect()
}

struct Write {
    token: CommandToken,
    ordinal: u64,
    range: DeviceRange,
    bytes: Vec<u8>,
    moved: usize,
    flipped: bool,
    modeled: bool,
}

impl Write {
    fn moved_bytes(&self) -> Vec<u8> {
        let mask = if self.flipped { DAMAGE_XOR } else { 0 };
        (self.bytes[..self.moved].iter())
            .map(|byte| byte ^ mask)
            .collect()
    }
}

const OLD: u64 = 0;
const NEW: u64 = 1;

struct Draw {
    whole: u64,
    seed: u64,
}

impl Draw {
    fn of(seed: u64, ordinal: u64) -> Self {
        let seed = SplitMix64::new(seed ^ ordinal.wrapping_mul(0xD1B5_4A32_D192_ED03)).next_u64();
        let whole = SplitMix64::new(seed).below(2);
        Self { whole, seed }
    }

    fn sector(&self, index: usize, qualified: bool) -> (u64, [u8; SECTOR]) {
        let salt = (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut choice = SplitMix64::new(self.seed ^ salt);
        let class = choice.below(3);
        let mut garbage = [0; SECTOR];
        for word in garbage.as_chunks_mut::<8>().0 {
            *word = choice.next_u64().to_le_bytes();
        }
        match qualified {
            true => (self.whole, garbage),
            false => (class, garbage),
        }
    }
}

struct Outcome {
    cut: Cut,
    waiting: [usize; 3],
    journaled: [usize; 3],
    mixed: usize,
    media: Vec<u8>,
}

fn sum(total: &mut [usize; 3], counts: [usize; 3]) {
    for (total, count) in total.iter_mut().zip(counts) {
        *total += count;
    }
}

fn landing(fault: u64, old: &[u8], new: &[u8]) -> (Vec<u8>, Vec<bool>) {
    let draw = Draw {
        whole: OLD,
        seed: fault,
    };
    let mut bytes = old.to_vec();
    let mut changed = Vec::new();
    for (index, sector) in bytes.chunks_mut(SECTOR).enumerate() {
        let (class, garbage) = draw.sector(index, false);
        match class {
            OLD => {}
            NEW => sector.copy_from_slice(&new[index * SECTOR..][..SECTOR]),
            _ => sector.copy_from_slice(&garbage),
        }
        changed.push(class != OLD);
    }
    (bytes, changed)
}

fn cut_image(
    draw: &Draw,
    qualified: bool,
    old: &[u8],
    new: &[u8],
    exposed: &[bool],
) -> (Vec<u8>, Vec<usize>) {
    let mut bytes = new.to_vec();
    let mut changed = Vec::new();
    for (index, sector) in bytes.chunks_mut(SECTOR).enumerate() {
        let at = index * SECTOR..(index + 1) * SECTOR;
        let (class, garbage) = draw.sector(index, qualified);
        if !exposed[index] || class == NEW {
            continue;
        }
        sector.copy_from_slice(if class == OLD {
            &old[at.clone()]
        } else {
            &garbage
        });
        if *sector != new[at] {
            changed.push(index);
        }
    }
    (bytes, changed)
}

fn runs(changed: &[bool]) -> usize {
    usize::from(changed[0])
        + (changed.windows(2))
            .filter(|pair| !pair[0] && pair[1])
            .count()
}

struct Run<'a> {
    arena: &'a BufferArena<TestPlatform>,
    kind: Kind,
    mode: Mode,
    base: Vec<u8>,
    disk: SimDisk,
    control: SimControl,
    buffers: Vec<Buffer<'a>>,
    writes: Vec<Write>,
    accepted: u64,
    epoch: usize,
    raws: Vec<(usize, usize, Vec<u8>)>,
    delivered: Vec<CommandToken>,
    statuses: Vec<Classification>,
    early: Vec<CommandToken>,
}

impl<'a> Run<'a> {
    fn new(
        arena: &'a BufferArena<TestPlatform>,
        kind: Kind,
        cost: u64,
        journal_bytes: usize,
    ) -> Self {
        Self::over(arena, kind, cost, journal_bytes, seeded_media(CAPACITY))
    }

    fn over(
        arena: &'a BufferArena<TestPlatform>,
        kind: Kind,
        cost: u64,
        journal_bytes: usize,
        store: Media,
    ) -> Self {
        let (form, mode) = (StatusForm::Nvme, MODELED);
        Self::shaped(arena, kind, cost, journal_bytes, store, form, mode)
    }

    fn shaped(
        arena: &'a BufferArena<TestPlatform>,
        kind: Kind,
        cost: u64,
        journal_bytes: usize,
        store: Media,
        form: StatusForm,
        mode: Mode,
    ) -> Self {
        let base = store.borrow()[..CAPACITY as usize].to_vec();
        let (disk, control) = shaped(kind, cost, journal_bytes, store, form, mode);
        Self {
            arena,
            kind,
            mode,
            base,
            disk,
            control,
            buffers: Vec::new(),
            writes: Vec::new(),
            accepted: 0,
            epoch: 0,
            raws: Vec::new(),
            delivered: Vec::new(),
            statuses: Vec::new(),
            early: Vec::new(),
        }
    }

    fn write(&mut self, raw: u64, range: DeviceRange) {
        assert!(
            self.writes[self.epoch..]
                .iter()
                .all(|write| write.token != token(raw)),
            "the run pairs the device's events with its writes by token, so a token names one write between rebases"
        );
        let mut buffer = self.arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let bytes = pattern(raw)[..range.byte_len() as usize].to_vec();
        match self.mode {
            Mode::Modeled { .. } => {
                let memory = buffer.range(range.byte_len()).unwrap();
                self.control.write_host(memory.offset(), &bytes);
            }
            Mode::Direct => buffer.bytes_mut()[..bytes.len()].copy_from_slice(&bytes),
        }
        let ordinal = self.accepted;
        submit(&mut self.disk, Operation::Write, raw, range, &buffer).unwrap();
        self.count();
        self.buffers.push(buffer);
        self.writes.push(Write {
            token: token(raw),
            ordinal,
            range,
            moved: bytes.len(),
            flipped: false,
            modeled: true,
            bytes,
        });
    }

    fn count(&mut self) {
        self.accepted += 1;
        assert_eq!(
            self.control.capture().accepted,
            self.accepted,
            "the device numbers the commands in the order the run saw it accept them"
        );
    }

    fn read(&mut self, raw: u64, range: DeviceRange, buffer: &Buffer<'_>) {
        submit(&mut self.disk, Operation::Read, raw, range, buffer).unwrap();
        self.count();
    }

    fn rebase(&mut self) {
        self.control.rebase();
        self.accepted = 0;
        self.epoch = self.writes.len();
    }

    fn land(&mut self, raw: u64, range: DeviceRange, fault: u64) {
        self.write(raw, range);
        self.script(raw, Fault::UnqualifiedLanding { seed: fault });
        self.control.execute(token(raw));
    }

    fn raw(&mut self, start: usize, bytes: &[u8]) {
        let executed = self.executed().len();
        self.control.write_device(start, bytes);
        self.raws.push((executed, start, bytes.to_vec()));
    }

    fn script(&mut self, raw: u64, fault: Fault) {
        let write = (self.writes[self.epoch..].iter_mut())
            .find(|write| write.token == token(raw))
            .unwrap();
        let len = write.bytes.len();
        let (moved, modeled) = match fault {
            Fault::TornWrite { sectors } => (sectors as usize * SECTOR, true),
            Fault::Short { units } => (units as usize * IO_UNIT, true),
            Fault::Status(_) | Fault::DropCommand => (0, true),
            Fault::CorruptSuccess | Fault::DropCompletion | Fault::Omit(_) => (len, true),
            _ => (len, false),
        };
        write.moved = moved.min(len);
        write.flipped = fault == Fault::CorruptSuccess;
        write.modeled = modeled;
        self.control.fault(token(raw), fault);
    }

    fn pick(&mut self) {
        let covered = self.coverage(false);
        for completion in pick(&mut self.disk, 16).0 {
            let len = (self.writes[self.epoch..].iter())
                .find(|write| write.token == completion.token)
                .map_or(LEN, |write| write.range.byte_len());
            let class = completion.status.classify(len);
            self.statuses.push(class);
            let success = class == Classification::Success;
            if success && !covered.contains(&completion.token) {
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

    fn executed(&self) -> Vec<&Write> {
        assert_eq!(self.control.evicted(), 0, "the event ring holds the run");
        let mut executed: Vec<&Write> = Vec::new();
        for event in self.control.events() {
            let (token, len) = match event {
                Event::Executed { token, len, .. } => (token, Some(len)),
                Event::Posted(token) | Event::Lost(token) => (token, None),
                _ => continue,
            };
            let write = (self.writes[self.epoch..].iter()).find(|write| write.token == token);
            let Some(write) = write.filter(|_| executed.iter().all(|seen| seen.token != token))
            else {
                continue;
            };
            assert_eq!(
                len.unwrap_or(0),
                write.moved,
                "{token:?} moves the bytes its script names"
            );
            executed.push(write);
        }
        executed
    }

    fn durable(&self) -> HashSet<CommandToken> {
        self.coverage(true)
    }

    fn coverage(&self, written_back: bool) -> HashSet<CommandToken> {
        if matches!(self.kind, Kind::Bare | Kind::Qualified) {
            return self
                .executed()
                .into_iter()
                .map(|write| write.token)
                .collect();
        }
        let ours = |token: &CommandToken| {
            (self.writes[self.epoch..].iter()).any(|write| write.token == *token)
        };
        let (mut executed, mut step, mut durable) = (HashSet::new(), None, HashSet::new());
        for event in self.control.events() {
            match event {
                Event::Executed { token, .. } | Event::Posted(token) | Event::Lost(token)
                    if ours(&token) =>
                {
                    executed.insert(token);
                }
                Event::FlushBegan => step = Some(executed.clone()),
                Event::Flushed => durable.extend(step.take().expect("a step ends after it began")),
                Event::WrittenBack(token) if written_back => {
                    durable.insert(token);
                }
                _ => {}
            }
        }
        durable
    }

    fn image(&self) -> Vec<u8> {
        let mut image = self.base.clone();
        let executed = self.executed();
        for at in 0..=executed.len() {
            for (_, start, bytes) in self.raws.iter().filter(|raw| raw.0 == at) {
                image[*start..start + bytes.len()].copy_from_slice(bytes);
            }
            let Some(&write) = executed.get(at) else {
                break;
            };
            let start = write.range.start() as usize;
            image[start..start + write.moved].copy_from_slice(&write.moved_bytes());
        }
        image
    }

    fn landed(&self, seed: u64) -> Vec<u8> {
        let durable = self.durable();
        let executed = self.executed();
        let qualifies = |write: &Write| {
            (self.control.profile()).is_some_and(|profile| profile.qualifies(write.range))
        };
        let mut image = self.base.clone();
        let mut journaled = Vec::new();
        for at in 0..=executed.len() {
            for (_, start, bytes) in self.raws.iter().filter(|raw| raw.0 == at) {
                image[*start..start + bytes.len()].copy_from_slice(bytes);
            }
            let Some(&write) = executed.get(at) else {
                break;
            };
            let (start, len) = (write.range.start() as usize, write.moved);
            let old = image[start..start + len].to_vec();
            image[start..start + len].copy_from_slice(&write.moved_bytes());
            if !durable.contains(&write.token) {
                let mut kept = vec![false; len];
                for (_, first, bytes) in self.raws.iter().filter(|raw| raw.0 > at) {
                    for byte in (*first).max(start)..(first + bytes.len()).min(start + len) {
                        kept[byte - start] = true;
                    }
                }
                journaled.push((write, old, kept));
            }
        }
        let mut waiting: Vec<&Write> = (self.writes.iter())
            .filter(|write| executed.iter().all(|done| done.token != write.token))
            .collect();
        waiting.sort_by_key(|write| Reverse(write.ordinal));
        let mut settled = HashSet::new();
        for write in waiting {
            let draw = Draw::of(seed, write.ordinal);
            for (index, new) in write.bytes.chunks(SECTOR).enumerate() {
                let at = write.range.start() as usize + index * SECTOR;
                let (class, garbage) = draw.sector(index, qualifies(write));
                if class == OLD || !settled.insert(at) {
                    continue;
                }
                let bytes = if class == NEW { new } else { &garbage[..] };
                image[at..at + SECTOR].copy_from_slice(bytes);
            }
        }
        for (write, old, kept) in journaled.iter().rev() {
            let draw = Draw::of(seed, write.ordinal);
            for (index, old) in old.chunks(SECTOR).enumerate() {
                let at = write.range.start() as usize + index * SECTOR;
                if settled.contains(&at) {
                    continue;
                }
                let (class, garbage) = draw.sector(index, qualifies(write));
                if class == NEW {
                    settled.insert(at);
                    continue;
                }
                let bytes = if class == OLD { old } else { &garbage[..] };
                let kept = &kept[index * SECTOR..(index + 1) * SECTOR];
                for ((byte, &landed), &kept) in
                    (image[at..at + SECTOR].iter_mut()).zip(bytes).zip(kept)
                {
                    if !kept {
                        *byte = landed;
                    }
                }
                if class != OLD {
                    settled.insert(at);
                }
            }
        }
        image
    }

    fn cut(&mut self, seed: u64) -> Outcome {
        assert!(
            self.epoch == 0 && self.writes.iter().all(|write| write.modeled),
            "the run's image starts at the device's first command and models each scripted fault"
        );
        let durable = self.durable();
        let landed = self.landed(seed);
        let damaged = self.control.damaged();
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
        let differs = (0..CAPACITY as usize / SECTOR)
            .find(|index| after[index * SECTOR..][..SECTOR] != landed[index * SECTOR..][..SECTOR]);
        assert_eq!(
            differs,
            None,
            "seed {seed}: the first sector that differs from the landing the seed draws\n{}",
            self.control.describe()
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
        let seeded = &self.base;
        let mut mixed = 0;
        let executed: Vec<CommandToken> = (self.executed().into_iter())
            .map(|write| write.token)
            .collect();
        let (mut waiting, mut journaled) = ([0; 3], [0; 3]);
        for write in exposed.iter().filter(alone) {
            let (counts, landed) = match executed.contains(&write.token) {
                true => (&mut journaled, write.moved_bytes()),
                false => (&mut waiting, write.bytes.clone()),
            };
            let start = write.range.start() as usize;
            let mut classes = [false; 3];
            for (index, sector) in after[start..start + landed.len()]
                .chunks(SECTOR)
                .enumerate()
            {
                let at = start + index * SECTOR;
                let class = if *sector == seeded[at..at + SECTOR] {
                    0
                } else if *sector == landed[index * SECTOR..][..SECTOR] {
                    1
                } else {
                    2
                };
                counts[class] += 1;
                classes[class] = true;
            }
            if classes.iter().filter(|&&seen| seen).count() > 1 {
                mixed += 1;
            }
        }
        assert_eq!(
            self.control.damaged(),
            damaged,
            "the cut attributes no damage"
        );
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
        assert_eq!(
            self.disk.quiesce(),
            QuiesceStatus::Stopped,
            "a cut device proves its stop"
        );
        Outcome {
            cut,
            waiting,
            journaled,
            mixed,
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
    assert!(
        run.statuses
            .iter()
            .all(|class| *class == Classification::Success),
        "{:?}",
        run.statuses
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
        let (mut waiting, mut journaled, mut mixed) = ([0; 3], [0; 3], 0);
        for seed in 0..SEEDS {
            let outcome = states(&arena, kind, seed);
            sum(&mut waiting, outcome.waiting);
            sum(&mut journaled, outcome.journaled);
            mixed += outcome.mixed;
        }
        assert!(
            mixed > 0,
            "{kind:?}: one write ends in sectors of more than one kind"
        );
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
    run.write(2, block(0));
    run.control.post(token(1));
    run.control.advance_to(2);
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
    run.script(1, Fault::Status(DeviceStatus::Nvme(0x0004)));
    run.script(2, Fault::TornWrite { sectors: 4 });
    run.control.post(token(1));
    run.control.post(token(2));
    run.pick();
    assert_eq!(run.delivered, tokens(&[1, 2]), "{}", run.control.describe());
    assert_eq!(
        run.statuses,
        [Classification::Failed, Classification::Failed],
        "the scripted failure and the torn write's failure"
    );
    assert!(!run.control.events().contains(&Event::Flushed));
    run.assert_gate();
    let torn = block(2).start()..block(2).start() + 4 * SECTOR as u64;
    let mut changed = 0;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Reporting, 1000, REPORTED.journal_bytes);
        run.write(2, block(2));
        run.script(2, Fault::TornWrite { sectors: 4 });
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
            assert!(
                run.delivered.is_empty(),
                "a written-back write waits for its step"
            );
            run.control.advance_to(1000);
            run.pick();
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

#[test]
fn a_cut_after_a_substitute_keeps_the_substitute_s_bytes_over_an_uncovered_write() {
    use super::sim::substitute;
    let mut undone = [false; 2];
    for seed in 0..32 {
        for (named, cuts) in [
            (true, [true, true]),
            (false, [true, false]),
            (false, [false, true]),
        ] {
            let arena = arena();
            let store = seeded_media(CAPACITY);
            let mut runs = [0, 1].map(|_| {
                Run::over(
                    &arena,
                    Kind::Early,
                    REPORTED.cost,
                    REPORTED.journal_bytes,
                    Rc::clone(&store),
                )
            });
            for (at, run) in runs.iter_mut().enumerate() {
                run.write(1, block(at as u64));
                run.control.post(token(1));
                run.pick();
                assert_eq!(
                    (
                        run.delivered.len(),
                        run.early.len(),
                        run.control.pending(),
                        run.control.deliverable()
                    ),
                    (1, 1, 0, 0),
                    "premise: device {at} delivered its write ahead of any cover"
                );
            }
            let with = media(CAPACITY);
            with.borrow_mut().fill(0x5a);
            match named {
                true => substitute(&store, &with, &[&runs[0].control, &runs[1].control]),
                false => store.borrow_mut().copy_from_slice(&with.borrow()),
            }
            for (run, cut) in runs.iter().zip(cuts) {
                if cut {
                    run.control.cut(seed);
                }
            }
            let kept = *store.borrow() == *with.borrow();
            match (named, cuts) {
                (true, _) => assert!(
                    kept,
                    "seed {seed}: the cut of each named device keeps the substitute"
                ),
                (false, [first, _]) => undone[usize::from(!first)] |= !kept,
            }
        }
    }
    assert_eq!(
        undone, [true; 2],
        "control: a copy a device's cache never saw is undone by some cut of that device"
    );
}

#[test]
fn a_cut_after_a_reattach_keeps_a_write_the_earlier_device_s_cache_held() {
    let mut undone = false;
    for seed in 0..SEEDS {
        for reattached in [true, false] {
            let arena = arena();
            let mut run = Run::new(
                &arena,
                Kind::Reporting,
                REPORTED.cost,
                REPORTED.journal_bytes,
            );
            run.write(1, block(0));
            run.control.post(token(1));
            let written = run.control.device(0, CAPACITY as usize);
            let next = reattached.then(|| run.control.reattach(config(StatusForm::Nvme, MODELED)));
            run.control.cut(seed);
            let kept = run.control.device(0, CAPACITY as usize) == written;
            match reattached {
                true => assert!(kept, "seed {seed}: the reattach wrote the cache back"),
                false => undone |= !kept,
            }
            drop(next);
        }
    }
    assert!(
        undone,
        "control: with no reattach some cut undoes the cached write"
    );
}

#[test]
fn a_step_of_positive_cost_ends_when_the_clock_passes_it() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    run.control.advance_to(5);
    assert_eq!(
        run.control.deliverable(),
        1,
        "the step ended at 5 with no turn"
    );
    run.pick();
    run.assert_gate();
    assert!(run.cut(3).cut.sectors.is_empty());
}

#[test]
fn a_device_that_refuses_submits_still_flushes_the_writes_it_accepted() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.control.post(token(1));
    run.control.set_gone();
    run.control.tick(0);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.assert_gate();
}

#[test]
fn a_reset_stop_writes_back_the_journal_and_a_cut_loses_only_the_sectors_a_landing_changed() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    run.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(run.disk.quiesce(), QuiesceStatus::Stopped);
    assert!(run.control.events().contains(&Event::WrittenBack(token(1))));
    assert!(run.cut(3).cut.sectors.is_empty());
    let seeded = seeded();
    let mut restored = 0;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.land(2, block(1), 9);
        let landed = run.control.device(0, CAPACITY as usize);
        let cut = run.control.cut(seed);
        let media = run.control.device(0, CAPACITY as usize);
        let differing: Vec<u64> = (0..CAPACITY as usize / SECTOR)
            .map(|index| index * SECTOR)
            .filter(|&at| landed[at..at + SECTOR] != media[at..at + SECTOR])
            .map(|at| at as u64)
            .collect();
        assert_eq!(
            cut.sectors, differing,
            "seed {seed}: the cut returns the sectors it changed"
        );
        for &at in &cut.sectors {
            let at = at as usize;
            assert!(
                landed[at..at + SECTOR] != seeded[at..at + SECTOR],
                "seed {seed}: the cut changed sector {at}, which the landing kept old"
            );
            if media[at..at + SECTOR] == seeded[at..at + SECTOR] {
                restored += 1;
            }
        }
    }
    assert!(restored > 0, "a cut restores sectors the landing changed");
}

#[test]
fn a_short_write_on_a_reporting_device_is_delivered_as_today() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 1000, REPORTED.journal_bytes);
    run.write(1, block(1));
    run.script(1, Fault::Short { units: 1 });
    run.control.post(token(1));
    let (done, _) = pick(&mut run.disk, 4);
    assert_eq!(done.len(), 1);
    assert_eq!(
        done[0].status.classify(LEN),
        Classification::Short { transferred: 4096 }
    );
}

#[test]
fn a_read_returns_the_newest_bytes_of_an_uncovered_write() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 1000, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    run.read(2, block(0), &read);
    run.control.post(token(2));
    let offset = read.range(LEN).unwrap().offset();
    assert!(run.control.host(offset, LEN as usize) == pattern(1));
    let (done, _) = pick(&mut run.disk, 4);
    assert_eq!(done.len(), 1, "the read is delivered while the write waits");
    assert_eq!(done[0].token, token(2));
    assert_eq!(done[0].status.classify(LEN), Classification::Success);
    let waiting = arena.acquire(PoolKind::ReadResponse).unwrap();
    let memory = waiting.range(LEN).unwrap();
    run.control
        .write_host(memory.offset(), &[0xE7; LEN as usize]);
    run.read(3, block(7), &waiting);
    for seed in 0..SEEDS {
        let mut again = Run::new(&arena, Kind::Reporting, 1000, REPORTED.journal_bytes);
        again.write(1, block(0));
        again.control.post(token(1));
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let memory = buffer.range(LEN).unwrap();
        again
            .control
            .write_host(memory.offset(), &[0xE7; LEN as usize]);
        again.read(3, block(7), &buffer);
        again.cut(seed);
        assert!(
            again.control.host(memory.offset(), LEN as usize) == [0xE7; LEN as usize],
            "seed {seed}: the cut leaves the waiting read's memory as it was"
        );
        drop(buffer);
    }
    run.cut(1);
    assert!(
        run.control.host(memory.offset(), LEN as usize) == [0xE7; LEN as usize],
        "the cut leaves the waiting read's memory as it was"
    );
}

#[test]
#[should_panic(expected = "a cache setting with commands or uncovered writes on the device")]
fn a_cache_setting_waits_for_an_idle_device() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.set_cache(CacheSetting {
        delivery: Delivery::Hidden,
        ..REPORTED
    });
}

#[test]
fn a_cut_keeps_attributed_damage_and_gates_a_misdirected_success() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 1000, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.write(2, block(1));
    run.control.post(token(1));
    run.script(2, Fault::MisdirectedWrite { target: 0 });
    run.control.post(token(2));
    run.pick();
    assert!(
        run.delivered.is_empty(),
        "a misdirected success waits for its step"
    );
    let damaged = run.control.device(0, LEN as usize);
    assert!(
        damaged == pattern(2),
        "the target holds the misdirected bytes"
    );
    let cut = run.control.cut(11);
    assert!(
        cut.sectors.iter().all(|&at| at >= u64::from(LEN)),
        "the cut leaves the damaged target as it stands: {cut:?}"
    );
    assert!(run.control.device(0, LEN as usize) == damaged);
}

#[test]
fn a_newer_uncovered_write_over_a_covered_one_never_restores_the_seed() {
    let arena = arena();
    let seeded = seeded();
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Reporting, 10, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.write(2, block(0));
        run.control.post(token(1));
        run.control.advance_to(10);
        run.control.post(token(2));
        assert_eq!(run.durable(), HashSet::from([token(1)]));
        let media = run.cut(seed).media;
        for (index, sector) in media[..LEN as usize].chunks(SECTOR).enumerate() {
            assert!(
                sector != &seeded[index * SECTOR..][..SECTOR],
                "seed {seed}: sector {index}"
            );
        }
    }
}

#[test]
fn an_accepted_selection_and_each_tick_run_a_turn() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.write(2, block(1));
    run.control.execute_tick(1);
    assert!(run.control.events().contains(&Event::FlushBegan));
    run.control.select(Stage::Post, 0).unwrap();
    run.control.select(Stage::Post, 0).unwrap();
    run.control.select(Stage::Admit, 0).unwrap();
    run.control.select(Stage::Admit, 0).unwrap();
    run.control.tick(0);
    run.pick();
    assert_eq!(run.delivered.len(), 2, "{}", run.control.describe());
    run.assert_gate();
}

#[test]
fn a_turn_after_a_reset_stop_begins_no_flush_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 10, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    assert_eq!(run.control.next_due(), Some(10));
    run.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(run.disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(run.control.next_due(), None, "a reset ends the step");
    let before = steps_begun(&run.control);
    run.control.tick(0);
    run.control.advance_to(20);
    run.control.tick(0);
    assert_eq!(
        steps_begun(&run.control),
        before,
        "{}",
        run.control.describe()
    );
    assert_eq!(run.control.next_due(), None);
}

#[test]
fn a_device_gone_before_a_write_executes_still_flushes_it() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.control.set_gone();
    run.control.post(token(1));
    run.control.tick(0);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]), "{}", run.control.describe());
    run.assert_gate();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    });
    let refused = submit(
        &mut run.disk,
        Operation::Write,
        2,
        block(1),
        &run.buffers[0],
    );
    assert_eq!(refused.unwrap_err().reason, RefusalReason::DeviceGone);
    run.control.post(token(1));
    run.control.tick(0);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]), "{}", run.control.describe());
    run.assert_gate();
}

#[test]
fn a_step_whose_end_passes_the_clock_range_never_ends() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
    run.control.advance_to(u64::MAX - 2);
    run.write(1, block(0));
    run.control.post(token(1));
    assert_eq!(run.control.next_due(), None);
    run.control.advance_to(u64::MAX);
    run.control.tick(0);
    run.pick();
    assert!(run.delivered.is_empty(), "{}", run.control.describe());
    assert_eq!(run.control.deliverable(), 0);
}

#[test]
fn a_cut_keeps_bytes_written_to_the_media_after_a_journaled_write() {
    let arena = arena();
    let raw = vec![0xC3; LEN as usize];
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.control.post(token(1));
        run.raw(0, &raw);
        let outcome = run.cut(seed);
        assert!(outcome.cut.sectors.is_empty(), "seed {seed}");
        assert!(outcome.media[..LEN as usize] == raw, "seed {seed}");
    }
}

#[test]
fn a_cut_undoes_a_journaled_write_over_older_damage() {
    let arena = arena();
    let damaged: Vec<u8> = seeded()[..LEN as usize]
        .iter()
        .map(|byte| byte ^ DAMAGE_XOR)
        .collect();
    let mut restored = 0;
    let mut journaled = [0; 3];
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.control.damage(0, u64::from(LEN));
        run.base = run.control.device(0, CAPACITY as usize);
        run.write(1, block(0));
        run.control.post(token(1));
        let outcome = run.cut(seed);
        sum(&mut journaled, outcome.journaled);
        restored += (outcome.media[..LEN as usize].chunks(SECTOR))
            .zip(damaged.chunks(SECTOR))
            .filter(|(sector, old)| sector == old)
            .count();
    }
    assert!(
        restored > 0,
        "older damage leaves the newer write volatile, and an old landing restores the damaged bytes"
    );
    assert_eq!(
        journaled[0], restored,
        "the run counts a sector that holds the damaged bytes again as old: {journaled:?}"
    );
}

#[test]
fn a_cut_undoes_the_bytes_of_a_sector_that_an_unaligned_misdirection_leaves() {
    let arena = arena();
    let seeded = seeded();
    let mut restored = false;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.write(2, block(2));
        run.control.post(token(1));
        run.script(2, Fault::MisdirectedWrite { target: 256 });
        run.control.post(token(2));
        let damaged = run.control.device(256, LEN as usize);
        assert!(damaged == pattern(2));
        let ledger = run.control.damaged();
        let qualified = (run.control.profile()).is_some_and(|profile| profile.qualifies(block(0)));
        let (class, garbage) = Draw::of(seed, run.writes[0].ordinal).sector(0, qualified);
        let new = pattern(1);
        let cut = run.control.cut(seed);
        let media = run.control.device(0, CAPACITY as usize);
        let beside = match class {
            OLD => &seeded[..256],
            NEW => &new[..256],
            _ => &garbage[..256],
        };
        let report: &[u64] = if class == NEW { &[] } else { &[0] };
        assert_eq!(
            cut.sectors, report,
            "seed {seed}: the cut reports the one sector the draw changes beside the target"
        );
        let mut image = seeded.clone();
        image[..256].copy_from_slice(beside);
        image[256..256 + LEN as usize].copy_from_slice(&damaged);
        assert!(
            media == image,
            "seed {seed}: the half sector beside the target takes the journaled write's draw, the target keeps the misdirected bytes and every other byte its seeded value"
        );
        assert_eq!(
            run.control.damaged(),
            ledger,
            "seed {seed}: the cut keeps the damage record"
        );
        restored |= media[..256] == seeded[..256];
    }
    assert!(
        restored,
        "the journaled write's bytes beside the target take the cut"
    );
}

#[test]
fn a_write_past_the_whole_journal_keeps_its_bytes_and_waits_for_its_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 1000, LEN as usize / 2);
    run.write(1, block(0));
    run.control.post(token(1));
    run.pick();
    assert!(
        run.delivered.is_empty(),
        "a written-back success waits for its step"
    );
    let events = run.control.events();
    let executed = (events.iter()).position(
        |event| matches!(event, Event::Executed { token: done, .. } if *done == token(1)),
    );
    let written = (events.iter()).position(|event| *event == Event::WrittenBack(token(1)));
    assert!(
        executed.is_some() && written > executed,
        "a write logs its execution before its write-back: {events:?}"
    );
    assert!(run.cut(3).cut.sectors.is_empty());
    let mut run = Run::new(&arena, Kind::Reporting, 1000, LEN as usize / 2);
    run.write(1, block(0));
    run.control.post(token(1));
    run.control.advance_to(1000);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]), "the covering step delivers it");
    run.assert_gate();
}

#[test]
fn a_step_of_positive_cost_opens_the_gate_and_keeps_the_write_at_its_end_alone() {
    let arena = arena();
    for (now, ended) in [(4, false), (5, true), (6, true)] {
        let (mut changed, mut old) = (0, 0);
        for seed in 0..SEEDS {
            let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
            run.write(1, block(0));
            run.control.post(token(1));
            run.control.advance_to(now);
            assert_eq!(
                run.control.deliverable(),
                usize::from(ended),
                "clock {now} with no turn"
            );
            run.pick();
            assert_eq!(run.delivered.len(), usize::from(ended), "clock {now}");
            run.assert_gate();
            let outcome = run.cut(seed);
            changed += outcome.cut.sectors.len();
            old += outcome.journaled[0];
        }
        assert_eq!(
            changed > 0,
            !ended,
            "clock {now}: the cut changes {changed} sectors"
        );
        assert_eq!(old > 0, !ended, "clock {now}: sectors restored to the seed");
    }
}

#[test]
fn an_admit_of_a_completion_its_step_still_holds_is_reported_apart() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 10, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.select(Stage::Post, 0).unwrap();
    assert_eq!(run.control.ready(Stage::Admit), tokens(&[1]));
    let held = run.control.select(Stage::Admit, 0).unwrap();
    assert_eq!((held.token, held.effect), (token(1), Effect::Covering));
    run.pick();
    assert!(run.delivered.is_empty(), "the step still holds the write");
    run.control.advance_to(10);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.assert_gate();
}

#[test]
fn a_select_only_driver_delivers_a_write_at_cost_zero() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.control.select(Stage::Post, 0).unwrap();
    let admitted = run.control.select(Stage::Admit, 0).unwrap();
    assert_eq!(
        admitted.effect,
        Effect::Admitted,
        "{}",
        run.control.describe()
    );
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.assert_gate();
}

#[test]
fn a_step_of_cost_zero_reads_as_due_now() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.control.post(token(1));
    assert_eq!(run.control.next_due(), Some(run.control.now()));
    run.control.tick(0);
    assert_eq!(run.control.next_due(), None);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
}

#[test]
fn describe_names_the_cache_setting_and_the_cut_tag() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    run.control.cut(3);
    let text = run.control.describe();
    assert!(text.contains("delivery: Hidden"), "{text}");
    assert!(text.contains("Cut { seed: 3, report: Lying }"), "{text}");
}

#[test]
fn a_write_whose_completion_is_dropped_or_omitted_stays_in_the_journal() {
    let arena = arena();
    for fault in [Fault::DropCompletion, Fault::Omit(Omission::Episode)] {
        let mut journaled = [0; 3];
        for seed in 0..SEEDS {
            let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
            run.write(1, block(0));
            run.script(1, fault);
            run.control.post(token(1));
            sum(&mut journaled, run.cut(seed).journaled);
        }
        assert!(
            journaled.iter().all(|&count| count > 0),
            "{fault:?}: {journaled:?}"
        );
    }
}

#[test]
fn a_cut_lands_a_waiting_write_over_a_journaled_one() {
    let arena = arena();
    let seeded = seeded();
    let mut outcomes = HashSet::new();
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.control.post(token(1));
        run.write(2, block(0));
        let media = run.cut(seed).media;
        for (index, sector) in media[..LEN as usize].chunks(SECTOR).enumerate() {
            let bytes = index * SECTOR..(index + 1) * SECTOR;
            let outcome = if *sector == seeded[bytes.clone()] {
                "old"
            } else if *sector == pattern(1)[bytes.clone()] {
                "journaled"
            } else if *sector == pattern(2)[bytes] {
                "waiting"
            } else {
                "garbage"
            };
            outcomes.insert(outcome);
        }
    }
    assert_eq!(outcomes.len(), 4, "{outcomes:?}");
}

#[test]
fn a_cut_loses_part_of_an_executed_unposted_write_alone() {
    let arena = arena();
    let (mut journaled, mut mixed) = ([0; 3], 0);
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.control.execute(token(1));
        let outcome = run.cut(seed);
        sum(&mut journaled, outcome.journaled);
        mixed += outcome.mixed;
    }
    assert!(journaled.iter().all(|&count| count > 0), "{journaled:?}");
    assert!(mixed > 0, "one write ends in sectors of more than one kind");
}

#[test]
fn a_cut_through_a_reset_handle_keeps_the_bytes_a_successor_flushed() {
    let arena = arena();
    for seed in 0..SEEDS {
        let shared = seeded_media(CAPACITY);
        let mut run = Run::over(
            &arena,
            Kind::Reporting,
            1000,
            REPORTED.journal_bytes,
            Rc::clone(&shared),
        );
        run.write(1, block(0));
        run.control.post(token(1));
        run.control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(run.disk.quiesce(), QuiesceStatus::Stopped);
        let (mut disk, control) = device_over(Kind::Reporting, 0, REPORTED.journal_bytes, shared);
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let memory = buffer.range(LEN).unwrap();
        control.write_host(memory.offset(), &pattern(2));
        submit(&mut disk, Operation::Write, 2, block(0), &buffer).unwrap();
        control.post(token(2));
        control.tick(0);
        assert!(control.events().contains(&Event::Flushed));
        let cut = run.control.cut(seed);
        assert!(cut.sectors.is_empty(), "seed {seed}: {cut:?}");
        assert!(control.device(0, LEN as usize) == pattern(2), "seed {seed}");
    }
}

#[test]
fn a_cut_through_an_unreset_handle_lands_its_journaled_write_over_the_bytes_a_successor_flushed() {
    let arena = arena();
    let (seeded, flushed) = (seeded(), pattern(2));
    let mut lost = 0;
    for seed in 0..SEEDS {
        let shared = seeded_media(CAPACITY);
        let mut run = Run::over(
            &arena,
            Kind::Reporting,
            1000,
            REPORTED.journal_bytes,
            Rc::clone(&shared),
        );
        run.write(1, block(0));
        run.control.post(token(1));
        let (mut disk, control) = device_over(Kind::Reporting, 0, REPORTED.journal_bytes, shared);
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let memory = buffer.range(LEN).unwrap();
        control.write_host(memory.offset(), &flushed);
        submit(&mut disk, Operation::Write, 2, block(0), &buffer).unwrap();
        control.post(token(2));
        control.tick(0);
        assert!(control.events().contains(&Event::Flushed));
        assert!(control.device(0, LEN as usize) == flushed, "seed {seed}");
        let qualified = (run.control.profile()).is_some_and(|profile| profile.qualifies(block(0)));
        let draw = Draw::of(seed, run.writes[0].ordinal);
        let cut = run.control.cut(seed);
        let (after, sectors) = cut_image(
            &draw,
            qualified,
            &seeded[..LEN as usize],
            &flushed,
            &[true; LEN as usize / SECTOR],
        );
        let mut image = seeded.clone();
        image[..LEN as usize].copy_from_slice(&after);
        assert!(
            control.device(0, CAPACITY as usize) == image,
            "seed {seed}: each sector holds the predecessor's landing\n{}",
            run.control.describe()
        );
        let sectors: Vec<u64> = sectors
            .iter()
            .map(|index| (index * SECTOR) as u64)
            .collect();
        assert_eq!(cut.sectors, sectors, "seed {seed}");
        lost += cut.sectors.len();
    }
    assert!(
        lost > 0,
        "a seed lands the predecessor's write old or garbage over the successor's flushed bytes"
    );
}

#[test]
fn a_turn_after_a_cut_begins_no_flush_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 10, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    run.control.cut(3);
    let before = steps_begun(&run.control);
    run.control.tick(0);
    run.control.advance_to(20);
    run.control.tick(0);
    assert_eq!(
        steps_begun(&run.control),
        before,
        "{}",
        run.control.describe()
    );
    assert_eq!(run.control.next_due(), None);
}

#[test]
fn a_scripted_success_status_waits_for_its_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 1000, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.script(1, Fault::Status(DeviceStatus::Nvme(0x0001)));
    run.control.post(token(1));
    run.pick();
    assert!(
        run.delivered.is_empty(),
        "a scripted success waits for its step"
    );
    run.control.advance_to(1000);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    assert_eq!(run.statuses, [Classification::Success]);
    assert!(run.control.events().contains(&Event::Flushed));
    run.assert_gate();
}

#[test]
fn a_cut_with_no_pick_keeps_the_write_its_ended_step_covers() {
    let arena = arena();
    for now in [5, 6] {
        for seed in 0..SEEDS {
            let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
            run.write(1, block(0));
            run.control.post(token(1));
            run.control.advance_to(now);
            let cut = run.cut(seed).cut;
            assert!(cut.sectors.is_empty(), "clock {now}, seed {seed}: {cut:?}");
        }
    }
}

#[test]
fn a_write_that_moves_no_bytes_leaves_the_journal_empty() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.script(1, Fault::Status(DeviceStatus::Nvme(0x0001)));
    run.control.post(token(1));
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    assert_eq!(run.statuses, [Classification::Success]);
    run.control.set_cache(CacheSetting {
        delivery: Delivery::Hidden,
        ..REPORTED
    });
}

#[test]
#[should_panic(expected = "a sector inside the write's memory")]
fn a_sector_index_past_the_memory_is_refused_before_any_arithmetic() {
    super::sim::sector_offset(LEN as usize, usize::MAX);
}

#[test]
fn a_cut_keeps_the_bytes_of_an_attempt_landed_after_a_journaled_write() {
    let arena = arena();
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.control.post(token(1));
        let replay = super::sim::Attempt {
            start: 0,
            bytes: vec![0x3C; LEN as usize],
        };
        run.control.land_attempt(&replay);
        let cut = run.control.cut(seed);
        assert!(cut.sectors.is_empty(), "seed {seed}: {cut:?}");
        let mut image = seeded();
        image[..LEN as usize].copy_from_slice(&replay.bytes);
        assert!(run.control.device(0, CAPACITY as usize) == image);
    }
}

#[test]
fn an_attempt_at_the_capacity_s_edge_lands_and_one_that_passes_it_is_refused() {
    use super::sim::{Attempt, ScriptKind, ScriptReason, ScriptRefusal};
    let arena = arena();
    let sector = SECTOR as u64;
    let store = seeded_media(CAPACITY + sector);
    let run = Run::over(
        &arena,
        Kind::Hiding,
        0,
        REPORTED.journal_bytes,
        Rc::clone(&store),
    );
    let edge = CAPACITY - sector;
    let inside = Attempt {
        start: edge,
        bytes: vec![0xC3; SECTOR],
    };
    assert_eq!(run.control.try_land_attempt(&inside), Ok(()));
    let past = Attempt {
        start: edge,
        bytes: vec![0x3C; 2 * SECTOR],
    };
    assert_eq!(
        run.control.try_land_attempt(&past),
        Err(ScriptRefusal {
            kind: ScriptKind::Attempt,
            reason: ScriptReason::OutOfBounds {
                start: edge,
                len: 2 * sector,
            },
        })
    );
    let media = store.borrow();
    assert!(
        media[edge as usize..CAPACITY as usize] == [0xC3; SECTOR],
        "the attempt at the edge landed and the refused one left it"
    );
    assert!(
        media[CAPACITY as usize..] == [0; SECTOR],
        "the refusal leaves the media past the capacity as it was"
    );
    drop(media);
    let last = DeviceRange::new(CAPACITY - u64::from(LEN), LEN).unwrap();
    let mut exposed = 0;
    for seed in 0..SEEDS {
        let store = seeded_media(CAPACITY + sector);
        let mut run = Run::over(
            &arena,
            Kind::Hiding,
            0,
            REPORTED.journal_bytes,
            Rc::clone(&store),
        );
        run.write(1, last);
        run.control.post(token(1));
        assert!(run.control.try_land_attempt(&past).is_err());
        let draw = Draw::of(seed, run.writes[0].ordinal);
        let (class, _) = draw.sector(LEN as usize / SECTOR - 1, false);
        exposed += usize::from(class != NEW);
        run.cut(seed);
        assert!(store.borrow()[CAPACITY as usize..] == [0; SECTOR]);
    }
    assert!(
        exposed > 0,
        "a seed draws the write's last sector old or garbage, under the refused attempt's range"
    );
}

#[test]
fn a_step_whose_end_passes_during_a_halt_ends_when_the_device_resumes() {
    let arena = arena();
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.control.post(token(1));
        run.control.set_halted(true);
        run.control.advance_to(10);
        run.control.set_halted(false);
        run.pick();
        assert_eq!(run.delivered, tokens(&[1]), "{}", run.control.describe());
        run.assert_gate();
        assert!(run.cut(seed).cut.sectors.is_empty(), "seed {seed}");
    }
}

#[test]
#[should_panic(expected = "a cache delivery the facts contradict")]
fn a_cache_bit_reads_from_the_raw_identify_page_when_its_decode_fails() {
    let config = config(StatusForm::Nvme, MODELED);
    let facts = malformed_cd02();
    assert!(facts.identify.decoded().is_err());
    let (_disk, control) = sim_attached(config, media(CAPACITY), facts);
    control.set_cache(CacheSetting {
        delivery: Delivery::Hidden,
        ..REPORTED
    });
}

#[test]
fn a_step_that_ends_on_a_clock_advance_begins_the_next_one() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 10, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.write(2, block(1));
    run.control.post(token(1));
    run.control.advance_to(2);
    run.control.post(token(2));
    run.control.advance_to(10);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    assert_eq!(
        run.control.next_due(),
        Some(20),
        "{}",
        run.control.describe()
    );
    run.control.advance_to(20);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1, 2]));
    run.assert_gate();
}

#[test]
#[should_panic(expected = "a cache setting with commands or uncovered writes on the device")]
fn a_cache_setting_waits_for_a_running_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Early, 10, LEN as usize / 2);
    run.write(1, block(0));
    run.control.post(token(1));
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    assert!(run.control.events().contains(&Event::WrittenBack(token(1))));
    run.control.set_cache(CacheSetting {
        delivery: Delivery::Early,
        ..REPORTED
    });
}

#[test]
#[should_panic(expected = "a cache setting with commands or uncovered writes on the device")]
fn a_cache_setting_waits_for_a_step_that_is_owed_and_has_not_begun() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Early, 10, LEN as usize / 2);
    run.write(1, block(0));
    run.script(1, Fault::DropCompletion);
    run.control.set_halted(true);
    run.control.execute(token(1));
    assert_eq!(
        run.control.events(),
        [
            Event::Submitted(token(1), Operation::Write),
            Event::Executed {
                token: token(1),
                offset: run.buffers[0].range(LEN).unwrap().offset(),
                len: LEN as usize,
            },
            Event::WrittenBack(token(1)),
            Event::Lost(token(1)),
        ],
        "the halted device holds no command, no journaled write and no running step"
    );
    assert_eq!(run.control.outstanding(), 0);
    run.control.set_cache(CacheSetting {
        delivery: Delivery::Early,
        ..REPORTED
    });
}

#[test]
fn a_pick_after_coverage_waits_for_the_scripted_admission() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.control.select(Stage::Post, 0).unwrap();
    run.control.tick(0);
    assert!(run.control.events().contains(&Event::Flushed));
    run.pick();
    assert!(
        run.delivered.is_empty(),
        "the scripted gate holds the write"
    );
    let admitted = run.control.select(Stage::Admit, 0).unwrap();
    assert_eq!(admitted.effect, Effect::Admitted);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.assert_gate();
}

#[test]
fn a_cut_loses_a_write_executed_during_a_running_step_before_its_own_step_ends() {
    let arena = arena();
    for clock in [2, 10] {
        let mut journaled = [0; 3];
        for seed in 0..SEEDS {
            let mut run = Run::new(&arena, Kind::Reporting, 10, REPORTED.journal_bytes);
            run.write(1, block(0));
            run.write(2, block(5));
            run.control.post(token(1));
            run.control.advance_to(2);
            run.control.post(token(2));
            run.control.advance_to(clock);
            assert!(!run.durable().contains(&token(2)), "clock {clock}");
            sum(&mut journaled, run.cut(seed).journaled);
        }
        assert!(
            journaled.iter().all(|&count| count > 0),
            "clock {clock}: {journaled:?}"
        );
    }
}

#[test]
fn a_cut_changes_only_the_moved_prefix_of_a_short_write() {
    let arena = arena();
    let prefix = block(1).start()..block(1).start() + 4096;
    let mut changed = 0;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Reporting, 1000, REPORTED.journal_bytes);
        run.write(1, block(1));
        run.script(1, Fault::Short { units: 1 });
        run.control.post(token(1));
        let cut = run.cut(seed).cut;
        assert!(
            cut.sectors.iter().all(|at| prefix.contains(at)),
            "seed {seed}: {cut:?}"
        );
        changed += cut.sectors.len();
    }
    assert!(changed > 0, "the cut reaches the moved prefix");
}

#[test]
fn a_failed_status_takes_no_execution_number_and_begins_no_step() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.script(1, Fault::Status(DeviceStatus::Nvme(0x0004)));
    run.control.post(token(1));
    run.control.tick(0);
    assert!(
        !run.control.events().contains(&Event::FlushBegan),
        "{}",
        run.control.describe()
    );
    assert_eq!(run.control.next_due(), None);
}

#[test]
fn a_torn_or_short_write_that_moves_no_bytes_takes_no_execution_number() {
    let arena = arena();
    let expected = [
        (
            Fault::TornWrite { sectors: 0 },
            DeviceStatus::Nvme(0x0004),
            Classification::Failed,
        ),
        (
            Fault::Short { units: 0 },
            DeviceStatus::Kernel(0),
            Classification::Short { transferred: 0 },
        ),
    ];
    for (fault, status, class) in expected {
        let mut run = Run::new(
            &arena,
            Kind::Reporting,
            REPORTED.cost,
            REPORTED.journal_bytes,
        );
        run.write(1, block(0));
        run.script(1, fault);
        run.control.post(token(1));
        run.control.tick(0);
        assert!(
            !run.control.events().contains(&Event::FlushBegan),
            "{fault:?} begins no step\n{}",
            run.control.describe()
        );
        assert_eq!(run.control.next_due(), None, "{fault:?}");
        let (done, _) = pick(&mut run.disk, 4);
        assert_eq!(done.len(), 1, "{fault:?}");
        assert_eq!(
            (done[0].token, done[0].status, done[0].status.classify(LEN)),
            (token(1), status, class),
            "{fault:?}: a write that moved no bytes reports its failure"
        );
        assert!(
            run.control.device(0, CAPACITY as usize) == seeded(),
            "{fault:?} leaves the media as it was"
        );
    }
}

#[test]
fn a_device_with_a_malformed_page_and_its_cache_bit_set_gates_a_success() {
    let arena = arena();
    let config = config(StatusForm::Nvme, MODELED);
    let (mut disk, control) = sim_attached(config, media(CAPACITY), malformed_cd02());
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(LEN).unwrap();
    control.write_host(memory.offset(), &pattern(1));
    submit(&mut disk, Operation::Write, 1, block(0), &buffer).unwrap();
    control.post(token(1));
    assert!(
        pick(&mut disk, 4).0.is_empty(),
        "the step still holds the write"
    );
    control.tick(0);
    assert!(control.events().contains(&Event::Flushed));
    assert_eq!(pick(&mut disk, 4).0.len(), 1);
}

#[test]
fn the_runs_of_one_landing_fit_the_journal_together() {
    let arena = arena();
    let seeded = seeded();
    let block_one = LEN as usize..2 * LEN as usize;
    let (landed, changed) = landing(9, &seeded[block_one.clone()], &pattern(2));
    assert!(runs(&changed) > 1, "the landing changes {changed:?}");
    let mut journaled = 0;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.land(2, block(1), 9);
        let events = run.control.events();
        assert!(
            !events.contains(&Event::WrittenBack(token(2))),
            "the landing's runs fit the journal together"
        );
        assert!(
            run.control.device(LEN as usize, LEN as usize) == landed,
            "the landing holds each sector its fault seed draws"
        );
        let cut = run.control.cut(seed);
        let draw = Draw::of(seed, run.writes[0].ordinal);
        let (after, lost) = cut_image(&draw, false, &seeded[block_one.clone()], &landed, &changed);
        let mut image = seeded.clone();
        image[block_one.clone()].copy_from_slice(&after);
        assert!(
            run.control.device(0, CAPACITY as usize) == image,
            "seed {seed}: each changed sector takes the cut's draw"
        );
        let lost: Vec<u64> = (lost.iter())
            .map(|index| (block_one.start + index * SECTOR) as u64)
            .collect();
        assert_eq!(cut.sectors, lost, "seed {seed}");
        journaled += cut.sectors.len();
    }
    assert!(journaled > 0);
}

#[test]
fn a_write_that_reuses_a_token_after_a_rebase_stays_journaled_when_the_first_is_written_back() {
    let arena = arena();
    let seeded = seeded();
    let new = pattern(1);
    let mut lost = 0;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, 2 * LEN as usize);
        run.write(1, block(0));
        run.control.post(token(1));
        run.pick();
        assert_eq!(run.delivered, tokens(&[1]));
        run.rebase();
        run.write(1, block(1));
        run.control.post(token(1));
        assert_eq!(
            (run.writes[0].ordinal, run.writes[0].token),
            (run.writes[1].ordinal, run.writes[1].token),
            "the rebase gives the second write the first one's token and ordinal"
        );
        run.write(3, block(2));
        run.control.post(token(3));
        let written_back: Vec<Event> = (run.control.events().into_iter())
            .filter(|event| matches!(event, Event::WrittenBack(_)))
            .collect();
        assert_eq!(
            written_back,
            [Event::WrittenBack(token(1))],
            "the third write finds the journal full and writes the first one back"
        );
        let qualified = (run.control.profile()).is_some_and(|profile| profile.qualifies(block(1)));
        let draw = Draw::of(seed, run.writes[1].ordinal);
        let all = [true; LEN as usize / SECTOR];
        let (second, sectors) = cut_image(
            &draw,
            qualified,
            &seeded[LEN as usize..2 * LEN as usize],
            &new,
            &all,
        );
        let third = Draw::of(seed, run.writes[2].ordinal);
        let (third, _) = cut_image(
            &third,
            qualified,
            &seeded[2 * LEN as usize..3 * LEN as usize],
            &pattern(3),
            &all,
        );
        let mut image = seeded.clone();
        image[..LEN as usize].copy_from_slice(&new);
        image[LEN as usize..2 * LEN as usize].copy_from_slice(&second);
        image[2 * LEN as usize..3 * LEN as usize].copy_from_slice(&third);
        run.control.cut(seed);
        assert!(
            run.control.device(0, CAPACITY as usize) == image,
            "seed {seed}: the first write is written back, and the second and third take the cut's draw\n{}",
            run.control.describe()
        );
        lost += sectors.len();
    }
    assert!(lost > 0, "a seed draws a sector of the second write old");
}

#[test]
fn a_reset_stop_writes_back_a_landing_of_several_runs_once() {
    let arena = arena();
    let seeded = seeded();
    let old = &seeded[LEN as usize..2 * LEN as usize];
    let (landed, changed) = landing(9, old, &pattern(2));
    let runs = runs(&changed);
    assert!(runs > 1, "the landing changes {runs} runs of sectors");
    let mut image = seeded.clone();
    image[LEN as usize..2 * LEN as usize].copy_from_slice(&landed);
    image[3 * LEN as usize..4 * LEN as usize].copy_from_slice(&pattern(3));
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.land(2, block(1), 9);
        run.write(3, block(3));
        run.control.post(token(3));
        assert!(
            run.control.device(0, CAPACITY as usize) == image,
            "the landing holds each sector its fault seed draws"
        );
        let written_back = |run: &Run<'_>| -> Vec<Event> {
            (run.control.events().into_iter())
                .filter(|event| matches!(event, Event::WrittenBack(_)))
                .collect()
        };
        assert_eq!(written_back(&run), [], "the landing fits the journal");
        run.control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(run.disk.quiesce(), QuiesceStatus::Stopped);
        assert_eq!(
            written_back(&run),
            [Event::WrittenBack(token(2)), Event::WrittenBack(token(3))],
            "the stop writes each journaled write back once\n{}",
            run.control.describe()
        );
        let cut = run.control.cut(seed);
        assert!(cut.sectors.is_empty(), "seed {seed}: {cut:?}");
        assert!(
            run.control.device(0, CAPACITY as usize) == image,
            "seed {seed}: a cut behind the stop keeps every run of the landing"
        );
    }
}

#[test]
#[should_panic(expected = "a rebase with a flush step running or owed")]
fn a_rebase_waits_for_a_running_flush_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.script(1, Fault::DropCompletion);
    run.control.post(token(1));
    assert_eq!(run.control.outstanding(), 0);
    assert_eq!(steps_begun(&run.control), 1);
    run.control.rebase();
}

#[test]
fn a_landing_that_a_later_write_writes_back_keeps_every_run() {
    let arena = arena();
    let seeded = seeded();
    let old = &seeded[LEN as usize..2 * LEN as usize];
    let (landed, changed) = landing(9, old, &pattern(2));
    let runs = runs(&changed);
    assert!(runs > 1, "the landing changes {runs} runs of sectors");
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, LEN as usize);
        run.land(2, block(1), 9);
        assert!(
            !(run.control.events()).contains(&Event::WrittenBack(token(2))),
            "the landing's runs fit the journal together"
        );
        assert!(
            run.control.device(LEN as usize, LEN as usize) == landed,
            "the landing holds each sector its fault seed draws"
        );
        run.write(3, DeviceRange::new(3 * u64::from(LEN), 8192).unwrap());
        run.control.post(token(3));
        let written_back = (run.control.events().iter())
            .filter(|event| **event == Event::WrittenBack(token(2)))
            .count();
        let described = run.control.describe();
        let later = 3 * LEN as usize..3 * LEN as usize + 8192;
        let qualified =
            (run.control.profile()).is_some_and(|profile| profile.qualifies(run.writes[1].range));
        let draw = Draw::of(seed, run.writes[1].ordinal);
        let (expected, _) = cut_image(
            &draw,
            qualified,
            &seeded[later.clone()],
            &pattern(3)[..8192],
            &[true; 8192 / SECTOR],
        );
        let cut = run.control.cut(seed);
        let mut image = seeded.clone();
        image[LEN as usize..2 * LEN as usize].copy_from_slice(&landed);
        image[later.clone()].copy_from_slice(&expected);
        assert!(
            run.control.device(0, CAPACITY as usize) == image,
            "seed {seed}: the cut keeps every run of the written-back landing and the later write takes the cut over its own preimage: {cut:?}\n{described}"
        );
        assert_eq!(
            written_back, 1,
            "the write that fills the journal writes the landing back once\n{described}"
        );
    }
}

#[test]
fn a_held_admit_on_a_halted_device_waits_for_the_resume_and_the_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.select(Stage::Post, 0).unwrap();
    run.control.set_halted(true);
    let held = run.control.select(Stage::Admit, 0).unwrap();
    assert_eq!(held.effect, Effect::Covering);
    for now in [4, 5, 100] {
        run.control.advance_to(now);
        run.pick();
        assert!(run.delivered.is_empty(), "clock {now} while halted");
        assert_eq!(run.control.next_due(), None, "clock {now} while halted");
    }
    run.control.set_halted(false);
    run.pick();
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]), "{}", run.control.describe());
    run.assert_gate();
}

#[test]
fn a_held_admit_before_a_positive_deadline_is_delivered_at_the_due_time() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.select(Stage::Post, 0).unwrap();
    let held = run.control.select(Stage::Admit, 0).unwrap();
    assert_eq!(held.effect, Effect::Covering);
    run.pick();
    assert!(run.delivered.is_empty());
    let due = run.control.next_due().expect("the step's end");
    assert_eq!(due, 5);
    run.control.advance_to(due);
    run.pick();
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.assert_gate();
}

#[test]
fn a_driver_that_selects_and_follows_next_due_delivers_every_completion() {
    let arena = arena();
    let mut histories = HashSet::new();
    for seed in 0..SEEDS {
        let cost = 1 + seed % 4;
        let mut run = Run::new(&arena, Kind::Reporting, cost, REPORTED.journal_bytes);
        for raw in 1..=6 {
            run.write(raw, block(raw));
        }
        run.control.post(token(1));
        run.control.tick(1);
        let mut choice = seed;
        for _ in 0..200 {
            run.pick();
            let ready: Vec<(Stage, usize)> = [Stage::Execute, Stage::Post, Stage::Admit]
                .into_iter()
                .flat_map(|stage| (0..run.control.ready(stage).len()).map(move |at| (stage, at)))
                .collect();
            if let Some(&(stage, at)) = ready.get(choice as usize % ready.len().max(1)) {
                choice = choice
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1)
                    >> 3;
                run.control.select(stage, at).unwrap();
            } else if let Some(due) = run.control.next_due() {
                run.control.advance_to(due);
            } else {
                break;
            }
        }
        run.pick();
        let mut delivered = run.delivered.clone();
        delivered.sort_by_key(|token| token.raw());
        let all = tokens(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(delivered, all, "seed {seed}: {}", run.control.describe());
        run.assert_gate();
        histories.insert(format!("{:?}", (run.control.now(), run.control.events())));
    }
    assert!(
        histories.len() > SEEDS as usize / 2,
        "the seeds drive {} distinct clock and event histories",
        histories.len()
    );
}

#[test]
fn a_direct_execute_runs_a_turn() {
    let arena = arena();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.write(2, block(1));
    run.control.execute(token(1));
    assert_eq!(
        run.control.events().last(),
        Some(&Event::FlushBegan),
        "an execute begins the step its write owes"
    );
    run.control.execute(token(2));
    let events = run.control.events();
    assert!(
        events.contains(&Event::Flushed),
        "the next execute ends the step of cost 0"
    );
    assert_eq!(run.durable(), HashSet::from([token(1)]));
    assert_eq!(
        events.last(),
        Some(&Event::FlushBegan),
        "and begins the second write's step"
    );
}

fn kernel<'a>(arena: &'a BufferArena<TestPlatform>, kind: Kind) -> Run<'a> {
    let (cost, journal_bytes) = (REPORTED.cost, REPORTED.journal_bytes);
    let (form, store) = (StatusForm::Kernel, seeded_media(CAPACITY));
    Run::shaped(arena, kind, cost, journal_bytes, store, form, MODELED)
}

#[test]
fn a_kernel_count_of_a_write_shorter_than_a_block_waits_for_its_step() {
    let arena = arena();
    let mut run = kernel(&arena, Kind::Reporting);
    run.write(1, DeviceRange::new(0, 4096).unwrap());
    run.control.post(token(1));
    run.pick();
    assert!(
        run.delivered.is_empty(),
        "the full count waits for its step: {}",
        run.control.describe()
    );
    run.control.tick(0);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    assert_eq!(run.statuses, [Classification::Success]);
    run.assert_gate();
}

#[test]
fn a_scripted_kernel_count_that_moves_no_bytes_waits_for_its_step() {
    let arena = arena();
    let mut run = kernel(&arena, Kind::Reporting);
    run.write(1, DeviceRange::new(0, 4096).unwrap());
    run.script(1, Fault::Status(DeviceStatus::Kernel(4096)));
    run.control.post(token(1));
    assert!(
        run.control.device(0, CAPACITY as usize) == seeded(),
        "the scripted count moves no bytes"
    );
    run.pick();
    assert!(
        run.delivered.is_empty(),
        "the scripted count waits for its step: {}",
        run.control.describe()
    );
    run.control.tick(0);
    assert!(run.control.events().contains(&Event::Flushed));
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    assert_eq!(run.statuses, [Classification::Success]);
    run.assert_gate();
}

#[test]
#[should_panic(expected = "a write's success was delivered before a flush step covered it")]
fn the_early_setting_fails_the_gate_check_on_a_kernel_count() {
    let arena = arena();
    let mut run = kernel(&arena, Kind::Early);
    run.write(1, DeviceRange::new(0, 4096).unwrap());
    run.control.post(token(1));
    run.pick();
    run.assert_gate();
}

#[test]
fn a_cut_lands_a_waiting_write_from_its_memory_in_direct_mode() {
    let arena = arena();
    let mut waiting = [0; 3];
    for seed in 0..SEEDS {
        let (form, store) = (StatusForm::Nvme, seeded_media(CAPACITY));
        let mut run = Run::shaped(&arena, Kind::Bare, 0, 0, store, form, Mode::Direct);
        run.write(1, block(1));
        sum(&mut waiting, run.cut(seed).waiting);
    }
    assert!(
        waiting.iter().all(|&count| count > 0),
        "the waiting write ends old, new from its memory and garbage: {waiting:?}"
    );
}

#[test]
fn a_cut_changes_no_sector_of_a_misdirected_write_or_its_target() {
    let arena = arena();
    let seeded = seeded();
    for kind in [Kind::Reporting, Kind::Hiding] {
        for seed in 0..SEEDS {
            let mut run = Run::new(&arena, kind, 1000, REPORTED.journal_bytes);
            run.write(1, block(0));
            run.write(2, block(1));
            run.control.post(token(1));
            run.script(2, Fault::MisdirectedWrite { target: 0 });
            run.control.post(token(2));
            let ledger = run.control.damaged();
            assert_eq!(ledger.len(), 1, "the target's damage is attributed");
            let cut = run.control.cut(seed);
            assert!(cut.sectors.is_empty(), "{kind:?}, seed {seed}: {cut:?}");
            let media = run.control.device(0, 2 * LEN as usize);
            assert!(
                media[..LEN as usize] == pattern(2),
                "{kind:?}, seed {seed}: the target keeps the misdirected bytes"
            );
            assert!(
                media[LEN as usize..] == seeded[LEN as usize..2 * LEN as usize],
                "{kind:?}, seed {seed}: the intended block keeps its old bytes"
            );
            assert_eq!(
                run.control.damaged(),
                ledger,
                "the cut keeps the damage record"
            );
        }
    }
}

#[test]
fn a_corrupt_success_is_journaled_and_waits_for_its_step() {
    let arena = arena();
    let seeded = seeded();
    let flipped: Vec<u8> = pattern(1).iter().map(|byte| byte ^ DAMAGE_XOR).collect();
    let mut run = Run::new(
        &arena,
        Kind::Reporting,
        REPORTED.cost,
        REPORTED.journal_bytes,
    );
    run.write(1, block(0));
    run.script(1, Fault::CorruptSuccess);
    run.control.post(token(1));
    assert!(run.control.device(0, LEN as usize) == flipped);
    run.pick();
    assert!(
        run.delivered.is_empty(),
        "a corrupt success waits for its step"
    );
    run.control.tick(0);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    assert_eq!(run.statuses, [Classification::Success]);
    run.assert_gate();
    for kind in [Kind::Reporting, Kind::Hiding] {
        let (mut counts, mut journaled) = ([0; 3], [0; 3]);
        for seed in 0..SEEDS {
            let mut run = Run::new(&arena, kind, 1000, REPORTED.journal_bytes);
            run.write(1, block(0));
            run.script(1, Fault::CorruptSuccess);
            run.control.post(token(1));
            let outcome = run.cut(seed);
            sum(&mut journaled, outcome.journaled);
            let (cut, media) = (outcome.cut, outcome.media);
            assert!(media[LEN as usize..] == seeded[LEN as usize..]);
            for (index, sector) in media[..LEN as usize].chunks(SECTOR).enumerate() {
                let bytes = index * SECTOR..(index + 1) * SECTOR;
                let class = if *sector == seeded[bytes.clone()] {
                    0
                } else if *sector == flipped[bytes] {
                    1
                } else {
                    2
                };
                counts[class] += 1;
                assert_eq!(
                    cut.sectors.contains(&((index * SECTOR) as u64)),
                    class != 1,
                    "{kind:?}, seed {seed}, sector {index}"
                );
            }
        }
        assert!(
            counts.iter().all(|&count| count > 0),
            "{kind:?}: the flipped write ends old, flipped and garbage: {counts:?}"
        );
        assert_eq!(
            journaled, counts,
            "{kind:?}: the run classes each sector against the flipped bytes the script moved"
        );
    }
}

#[test]
fn a_cut_changes_no_sector_of_a_write_that_moved_no_bytes() {
    let arena = arena();
    let seeded = seeded();
    let unmoved = [
        Fault::DropCommand,
        Fault::Status(DeviceStatus::Nvme(0x0001)),
        Fault::Status(DeviceStatus::Nvme(0x0004)),
    ];
    for kind in [Kind::Reporting, Kind::Hiding] {
        for fault in unmoved {
            for seed in 0..SEEDS {
                let mut run = Run::new(&arena, kind, 1000, REPORTED.journal_bytes);
                run.write(1, block(0));
                run.script(1, fault);
                run.control.post(token(1));
                let dropped = fault == Fault::DropCommand;
                assert_eq!(run.control.outstanding(), usize::from(!dropped));
                let numbered = fault == Fault::Status(DeviceStatus::Nvme(0x0001));
                assert_eq!(
                    steps_begun(&run.control),
                    usize::from(kind == Kind::Reporting && numbered),
                    "{kind:?}, {fault:?}: a step begins for the write that takes an execution number"
                );
                let cut = run.cut(seed).cut;
                assert!(
                    cut.sectors.is_empty(),
                    "{kind:?}, {fault:?}, seed {seed}: {cut:?}"
                );
                assert!(
                    run.control.device(0, CAPACITY as usize) == seeded,
                    "{kind:?}, {fault:?}, seed {seed}"
                );
            }
        }
    }
}

#[test]
fn a_cut_lands_a_qualified_waiting_write_whole_over_a_journaled_one() {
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
        run.control.post(token(1));
        run.write(2, outer);
        let media = run.cut(seed).media;
        let (low, high) = (&media[..4096], &media[4096..8192]);
        let outcome = if *low == pattern(2)[..4096] && *high == pattern(2)[4096..8192] {
            "outer"
        } else if *low == seeded[..4096] && *high == pattern(1)[..4096] {
            "inner"
        } else if *low == seeded[..4096] && *high == seeded[4096..8192] {
            "old"
        } else {
            panic!("seed {seed}: a qualified waiting write ends torn");
        };
        outcomes.insert(outcome);
    }
    assert_eq!(outcomes.len(), 3, "{outcomes:?}");
}

#[test]
fn a_media_change_marks_the_bytes_of_the_journaled_write_it_lands_on() {
    let arena = arena();
    let raw = vec![0xC3; LEN as usize];
    let mut lost = 0;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.write(1, block(1));
        run.write(2, block(2));
        run.control.post(token(1));
        run.control.post(token(2));
        run.raw(2 * LEN as usize, &raw);
        let outcome = run.cut(seed);
        let cut = outcome.cut;
        assert!(
            outcome.media[2 * LEN as usize..3 * LEN as usize] == raw,
            "seed {seed}: the cut keeps the bytes written over the second write"
        );
        assert!(
            (cut.sectors.iter()).all(|&at| block(1).start() <= at && at < block(1).end()),
            "seed {seed}: {cut:?}"
        );
        lost += cut.sectors.len();
    }
    assert!(lost > 0, "the first write still takes the cut");
}

#[test]
fn a_write_that_leaves_the_journal_takes_its_marks_with_it() {
    let arena = arena();
    let raw = vec![0xC3; LEN as usize];
    for kind in [Kind::Hiding, Kind::Reporting] {
        let mut lost = 0;
        for seed in 0..SEEDS {
            let mut run = Run::new(&arena, kind, 10, 2 * LEN as usize);
            run.write(1, block(1));
            run.write(2, block(2));
            run.control.post(token(1));
            run.raw(LEN as usize, &raw);
            run.control.post(token(2));
            let left = if kind == Kind::Hiding {
                run.write(3, block(3));
                run.control.post(token(3));
                Event::WrittenBack(token(1))
            } else {
                run.control.advance_to(10);
                Event::Flushed
            };
            assert!(
                run.control.events().contains(&left),
                "{kind:?}: the first write left the journal\n{}",
                run.control.describe()
            );
            let outcome = run.cut(seed);
            let cut = outcome.cut;
            assert!(
                outcome.media[LEN as usize..2 * LEN as usize] == raw,
                "{kind:?}, seed {seed}: the write that left keeps the bytes written over it"
            );
            lost += (cut.sectors.iter())
                .filter(|&&at| block(2).start() <= at && at < block(2).end())
                .count();
        }
        assert!(
            lost > 0,
            "{kind:?}: the write behind the one that left still takes the cut"
        );
    }
}

#[test]
fn a_cut_lands_two_waiting_writes_of_one_block_newest_first() {
    let arena = arena();
    let mut outcomes = HashSet::new();
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.write(2, block(0));
        let media = run.cut(seed).media;
        for (index, sector) in media[..LEN as usize].chunks(SECTOR).enumerate() {
            let bytes = index * SECTOR..(index + 1) * SECTOR;
            if *sector == pattern(1)[bytes.clone()] {
                outcomes.insert("older");
            } else if *sector == pattern(2)[bytes] {
                outcomes.insert("newer");
            }
        }
    }
    assert_eq!(outcomes.len(), 2, "{outcomes:?}");
}

#[test]
fn a_cut_draws_each_sector_of_a_landing_by_its_place_in_the_write() {
    let arena = arena();
    let seeded = seeded();
    let (landed, changed) = landing(9, &seeded[LEN as usize..2 * LEN as usize], &pattern(2));
    let mut expected = seeded.clone();
    expected[LEN as usize..2 * LEN as usize].copy_from_slice(&landed);
    let mut classes = HashSet::new();
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.land(2, block(1), 9);
        assert!(
            run.control.device(0, CAPACITY as usize) == expected,
            "the landing holds each sector its fault seed draws and leaves the rest"
        );
        let draw = Draw::of(seed, run.writes[0].ordinal);
        run.control.cut(seed);
        let media = run.control.device(0, CAPACITY as usize);
        for (index, &changed) in changed.iter().enumerate() {
            let at = LEN as usize + index * SECTOR;
            let (old, new) = (&seeded[at..at + SECTOR], &expected[at..at + SECTOR]);
            let (class, garbage) = draw.sector(index, false);
            let expected = if !changed || class == OLD {
                old
            } else if class == NEW {
                new
            } else {
                &garbage[..]
            };
            assert!(
                media[at..at + SECTOR] == *expected,
                "seed {seed}: sector {index} lands by its place in the write"
            );
            if changed {
                classes.insert(class);
            }
        }
    }
    assert_eq!(classes.len(), 3, "{classes:?}");
}

#[test]
fn a_turn_on_a_halted_device_ends_and_begins_no_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.set_halted(true);
    run.control.execute(token(1));
    assert_eq!(
        steps_begun(&run.control),
        0,
        "a turn on a halted device begins no step while none runs and the executed write owes one\n{}",
        run.control.describe()
    );
    run.control.set_halted(false);
    assert_eq!(
        steps_begun(&run.control),
        1,
        "the resume begins the step the first write owes"
    );
    run.control.post(token(1));
    run.write(2, block(1));
    run.control.set_halted(true);
    run.control.advance_to(5);
    run.control.tick(0);
    run.control.execute(token(2));
    let events = run.control.events();
    assert!(
        !events.contains(&Event::Flushed),
        "a turn on a halted device ends no step\n{}",
        run.control.describe()
    );
    assert_eq!(
        steps_begun(&run.control),
        1,
        "a turn on a halted device begins no step"
    );
    run.pick();
    assert!(run.delivered.is_empty(), "{}", run.control.describe());
    run.control.set_halted(false);
    assert_eq!(run.durable(), HashSet::from([token(1)]));
    assert_eq!(
        steps_begun(&run.control),
        2,
        "the resume begins the step the second write owes"
    );
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.assert_gate();
}

#[test]
fn a_landing_too_large_for_the_journal_marks_the_older_write_it_changes() {
    let arena = arena();
    let seeded = seeded();
    let mut restored = false;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, 4096);
        run.write(1, DeviceRange::new(0, 4096).unwrap());
        run.control.post(token(1));
        let mut before = seeded[..LEN as usize].to_vec();
        before[..4096].copy_from_slice(&pattern(1)[..4096]);
        assert!(
            run.control.device(0, LEN as usize) == before,
            "the older write holds its bytes before the landing"
        );
        run.land(2, block(0), 9);
        assert!(
            run.control.events().contains(&Event::WrittenBack(token(2))),
            "the landing's runs pass the journal"
        );
        let (landed, changed) = landing(9, &before, &pattern(2));
        let inside = &changed[..4096 / SECTOR];
        assert!(
            inside.contains(&true) && inside.contains(&false),
            "the landing changes a sector of the older write and leaves one: {inside:?}"
        );
        assert!(
            run.control.device(0, LEN as usize) == landed,
            "the landing holds each sector its fault seed draws"
        );
        let older = run.writes[0].range;
        let qualified = (run.control.profile()).is_some_and(|profile| profile.qualifies(older));
        let left: Vec<bool> = changed[..4096 / SECTOR]
            .iter()
            .map(|&changed| !changed)
            .collect();
        let draw = Draw::of(seed, run.writes[0].ordinal);
        let (expected, lost) = cut_image(&draw, qualified, &seeded[..4096], &landed[..4096], &left);
        let cut = run.control.cut(seed);
        let after = run.control.device(0, CAPACITY as usize);
        assert!(
            after[4096..LEN as usize] == landed[4096..]
                && after[LEN as usize..] == seeded[LEN as usize..],
            "seed {seed}: the landing is written back and the media beyond it keeps its seeded bytes"
        );
        assert!(
            after[..4096] == expected,
            "seed {seed}: each sector the landing left takes the older write's draw, and each it changed keeps the landing's bytes\n{}",
            run.control.describe()
        );
        let lost: Vec<u64> = lost.iter().map(|index| (index * SECTOR) as u64).collect();
        assert_eq!(cut.sectors, lost, "seed {seed}");
        restored |= !lost.is_empty();
    }
    assert!(
        restored,
        "a sector the landing left still takes the older write's cut"
    );
}

#[test]
fn the_changed_sectors_of_a_landing_decide_its_fit_in_the_journal() {
    let arena = arena();
    let seeded = seeded();
    let (landed, changed) = landing(9, &seeded[LEN as usize..2 * LEN as usize], &pattern(2));
    let total = changed.iter().filter(|&&changed| changed).count() * SECTOR;
    assert!(
        SECTOR < total && total < LEN as usize,
        "the landing changes {total} of the command's {LEN} bytes"
    );
    for (journal, fits) in [(total, true), (total - SECTOR, false)] {
        for seed in 0..SEEDS {
            let mut run = Run::new(&arena, Kind::Hiding, 0, journal);
            run.land(2, block(1), 9);
            assert!(run.control.device(LEN as usize, LEN as usize) == landed);
            assert_eq!(
                run.control.events().contains(&Event::WrittenBack(token(2))),
                !fits,
                "a journal of {journal} bytes under a landing that changes {total}\n{}",
                run.control.describe()
            );
            let draw = Draw::of(seed, run.writes[0].ordinal);
            let old = &seeded[LEN as usize..2 * LEN as usize];
            let (after, lost) = match fits {
                true => cut_image(&draw, false, old, &landed, &changed),
                false => (landed.clone(), Vec::new()),
            };
            let mut image = seeded.clone();
            image[LEN as usize..2 * LEN as usize].copy_from_slice(&after);
            let lost: Vec<u64> = (lost.iter())
                .map(|index| u64::from(LEN) + (index * SECTOR) as u64)
                .collect();
            let cut = run.control.cut(seed);
            assert!(
                run.control.device(0, CAPACITY as usize) == image,
                "seed {seed}, journal {journal}: a journaled landing takes the cut's draw on each changed sector and a written-back one keeps its bytes"
            );
            assert_eq!(cut.sectors, lost, "seed {seed}, journal {journal}");
        }
    }
}

#[test]
fn a_cut_after_a_flush_step_retired_a_landing_of_several_runs_changes_no_sector() {
    let arena = arena();
    let seeded = seeded();
    let (landed, changed) = landing(9, &seeded[LEN as usize..2 * LEN as usize], &pattern(2));
    assert!(runs(&changed) > 1, "the landing changes {changed:?}");
    let mut image = seeded.clone();
    image[LEN as usize..2 * LEN as usize].copy_from_slice(&landed);
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
        run.land(2, block(1), 9);
        assert!(run.control.device(0, CAPACITY as usize) == image);
        assert!(!(run.control.events()).contains(&Event::WrittenBack(token(2))));
        assert_eq!(steps_begun(&run.control), 1);
        assert_eq!(run.control.next_due(), Some(5));
        run.control.advance_to(5);
        assert!(run.control.events().contains(&Event::Flushed));
        assert_eq!(run.control.next_due(), None);
        let cut = run.control.cut(seed);
        assert!(
            cut.sectors.is_empty(),
            "seed {seed}: the step retired every run of the landing: {cut:?}"
        );
        assert!(
            run.control.device(0, CAPACITY as usize) == image,
            "seed {seed}"
        );
    }
}

#[test]
fn a_cut_holds_a_journaled_landing_of_each_fault_seed_to_its_draws() {
    let arena = arena();
    let seeded = seeded();
    let old = &seeded[LEN as usize..2 * LEN as usize];
    let (mut first, mut last, mut lost) = (false, false, 0);
    for fault in 0..SEEDS {
        let (landed, changed) = landing(fault, old, &pattern(2));
        first |= changed[0];
        last |= changed[changed.len() - 1];
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.land(2, block(1), fault);
        assert!(
            run.control.device(LEN as usize, LEN as usize) == landed,
            "fault seed {fault}: the landing holds each sector its seed draws"
        );
        let seed = fault.wrapping_mul(7) + 1;
        let draw = Draw::of(seed, run.writes[0].ordinal);
        let (after, sectors) = cut_image(&draw, false, old, &landed, &changed);
        let mut image = seeded.clone();
        image[LEN as usize..2 * LEN as usize].copy_from_slice(&after);
        let sectors: Vec<u64> = (sectors.iter())
            .map(|index| u64::from(LEN) + (index * SECTOR) as u64)
            .collect();
        let cut = run.control.cut(seed);
        assert!(
            run.control.device(0, CAPACITY as usize) == image,
            "fault seed {fault}: each changed sector takes the cut's draw\n{}",
            run.control.describe()
        );
        assert_eq!(cut.sectors, sectors, "fault seed {fault}");
        lost += sectors.len();
    }
    assert!(
        first && last && lost > 0,
        "a fault seed changes the write's first sector, one its last, and a cut loses a sector"
    );
}

fn steps_begun(control: &SimControl) -> usize {
    (control.events().iter())
        .filter(|event| **event == Event::FlushBegan)
        .count()
}

#[test]
fn a_write_posted_by_a_tick_that_unwinds_owes_a_step_that_next_due_reports() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 5, REPORTED.journal_bytes);
    run.write(2, block(2));
    run.script(2, Fault::MisdirectedWrite { target: 0 });
    run.write(1, block(1));
    run.control.unwind_next_misdirection();
    let unwound = catch_unwind(AssertUnwindSafe(|| run.control.tick(2)));
    assert!(unwound.is_err(), "the tick unwinds inside the misdirection");
    assert!(
        run.control.events().contains(&Event::Posted(token(1))),
        "the tick posts the ordinary write ahead of the unwind\n{}",
        run.control.describe()
    );
    assert_eq!(
        steps_begun(&run.control),
        0,
        "the unwound turn begins no step"
    );
    run.pick();
    assert!(
        run.delivered.is_empty(),
        "the success waits for a step: {}",
        run.control.describe()
    );
    run.control.hold(token(2));
    for stage in [Stage::Execute, Stage::Post, Stage::Admit] {
        assert_eq!(run.control.ready(stage), tokens(&[]), "{stage:?}");
    }
    let now = run.control.now();
    assert_eq!(
        run.control.next_due(),
        Some(now),
        "the owed step is due at the device clock"
    );
    run.control.set_halted(false);
    assert_eq!(steps_begun(&run.control), 0);
    run.control.advance_to(now);
    assert_eq!(steps_begun(&run.control), 1);
    assert_eq!(run.control.next_due(), Some(now + 5));
    run.control.advance_to(now + 5);
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.assert_gate();
}

#[test]
fn a_step_of_cost_zero_follows_next_due_through_a_clock_advance_and_a_resume() {
    let arena = arena();
    for resume in [false, true] {
        let mut run = Run::new(&arena, Kind::Reporting, 0, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.control.post(token(1));
        let now = run.control.now();
        assert_eq!(run.control.next_due(), Some(now));
        run.pick();
        assert!(run.delivered.is_empty(), "{}", run.control.describe());
        if resume {
            run.control.set_halted(true);
            assert_eq!(
                run.control.next_due(),
                None,
                "a halted device advertises no step"
            );
            run.control.set_halted(false);
        } else {
            run.control.advance_to(now);
        }
        assert!(
            run.control.events().contains(&Event::Flushed),
            "resume {resume}: {}",
            run.control.describe()
        );
        assert_eq!(run.control.next_due(), None);
        run.pick();
        assert_eq!(run.delivered, tokens(&[1]), "resume {resume}");
        run.assert_gate();
    }
}

#[test]
fn a_script_on_a_token_used_again_behind_a_rebase_attaches_to_the_latest_write() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    run.pick();
    run.rebase();
    run.write(1, block(1));
    run.script(1, Fault::TornWrite { sectors: 4 });
    run.control.post(token(1));
    assert_eq!(
        (run.writes[0].moved, run.writes[1].moved),
        (LEN as usize, 4 * SECTOR),
        "the script names the write submitted behind the rebase"
    );
    let torn = (run.control.events().into_iter()).find_map(|event| match event {
        Event::Executed { len, .. } => Some(len),
        _ => None,
    });
    assert_eq!(torn, Some(run.writes[1].moved));
    let mut image = seeded();
    image[..LEN as usize].copy_from_slice(&pattern(1));
    image[LEN as usize..LEN as usize + 4 * SECTOR].copy_from_slice(&pattern(1)[..4 * SECTOR]);
    assert!(run.control.device(0, CAPACITY as usize) == image);
}

#[test]
fn a_pick_of_a_token_used_again_behind_a_rebase_classifies_by_the_latest_write_s_length() {
    let arena = arena();
    let mut run = kernel(&arena, Kind::Early);
    run.write(1, block(0));
    run.control.post(token(1));
    run.control.tick(0);
    run.pick();
    assert_eq!(run.statuses, [Classification::Success]);
    run.assert_gate();
    run.rebase();
    run.write(1, DeviceRange::new(0, 4096).unwrap());
    run.control.post(token(1));
    run.pick();
    assert_eq!(
        run.statuses,
        [Classification::Success; 2],
        "a kernel count of 4096 is the whole length of the write submitted behind the rebase"
    );
    assert_eq!(
        run.early,
        tokens(&[1]),
        "the early setting delivers that success before a flush step covers it\n{}",
        run.control.describe()
    );
}

#[test]
fn a_cut_lands_two_journaled_writes_of_one_block_latest_executed_first() {
    let arena = arena();
    let seeded = seeded();
    let mut outcomes = HashSet::new();
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.write(2, block(0));
        run.control.post(token(2));
        run.control.post(token(1));
        assert!(
            run.control.device(0, LEN as usize) == pattern(1),
            "the write accepted first executed last"
        );
        let media = run.cut(seed).media;
        for (index, sector) in media[..LEN as usize].chunks(SECTOR).enumerate() {
            let bytes = index * SECTOR..(index + 1) * SECTOR;
            if *sector == seeded[bytes.clone()] {
                outcomes.insert("seeded");
            } else if *sector == pattern(2)[bytes.clone()] {
                outcomes.insert("executed first");
            } else if *sector == pattern(1)[bytes] {
                outcomes.insert("executed last");
            }
        }
    }
    assert_eq!(outcomes.len(), 3, "{outcomes:?}");
}

#[test]
fn a_media_change_over_two_journaled_writes_marks_both() {
    let arena = arena();
    let raw = vec![0x6D; 2 * SECTOR];
    let at = LEN as usize - SECTOR;
    let mut exposed = 0;
    for seed in 0..SEEDS {
        let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
        run.write(1, block(0));
        run.write(2, block(1));
        run.control.post(token(1));
        run.control.post(token(2));
        run.raw(at, &raw);
        let (first, _) = Draw::of(seed, run.writes[1].ordinal).sector(0, false);
        exposed += usize::from(first != NEW);
        let outcome = run.cut(seed);
        let cut = outcome.cut;
        assert!(
            outcome.media[at..at + 2 * SECTOR] == raw,
            "seed {seed}: the change keeps its bytes in both writes: {cut:?}"
        );
        let kept = [at as u64, (at + SECTOR) as u64];
        assert!(
            cut.sectors.iter().all(|sector| !kept.contains(sector)),
            "seed {seed}: {cut:?}"
        );
    }
    assert!(
        exposed > 0,
        "a seed draws the second write's first sector old or garbage"
    );
}

#[test]
#[should_panic(expected = "the first sector that differs from the landing the seed draws")]
fn a_run_whose_ordinal_is_off_by_one_fails_the_image_comparison() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    run.writes[0].ordinal += 1;
    run.cut(1);
}

#[test]
#[should_panic(expected = "a cache setting with commands or uncovered writes on the device")]
fn a_cache_setting_waits_for_a_journaled_write_on_an_empty_queue() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    assert_eq!(run.control.outstanding(), 0);
    assert!(run.control.events().iter().all(|event| !matches!(
        event,
        Event::WrittenBack(_) | Event::FlushBegan | Event::Flushed
    )));
    run.control.set_cache(CacheSetting {
        delivery: Delivery::Hidden,
        ..REPORTED
    });
}

#[test]
#[should_panic(expected = "a sector inside the write's memory")]
fn the_first_sector_index_past_the_memory_is_refused() {
    let sectors = LEN as usize / SECTOR;
    assert_eq!(
        super::sim::sector_offset(LEN as usize, sectors - 1),
        LEN as usize - SECTOR
    );
    super::sim::sector_offset(LEN as usize, sectors);
}

#[test]
fn a_running_device_set_running_again_ends_no_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 0, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    assert_eq!(steps_begun(&run.control), 1);
    run.control.set_halted(false);
    assert!(
        !run.control.events().contains(&Event::Flushed),
        "a device that was running ends its step on a turn\n{}",
        run.control.describe()
    );
    run.pick();
    assert!(run.delivered.is_empty(), "{}", run.control.describe());
    run.control.tick(0);
    assert!(run.control.events().contains(&Event::Flushed));
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.assert_gate();
}

#[test]
fn a_landing_too_large_for_the_journal_takes_an_execution_number_and_its_flush_step() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Reporting, 10, 4096);
    run.land(2, block(0), 9);
    let events = run.control.events();
    let at = |event: Event| events.iter().position(|logged| *logged == event);
    let landed = at(Event::Landed {
        token: token(2),
        seed: 9,
    });
    let written_back = at(Event::WrittenBack(token(2)));
    assert!(
        landed.is_some() && landed < written_back,
        "the landing logs Landed, then WrittenBack\n{}",
        run.control.describe()
    );
    assert_eq!(
        steps_begun(&run.control),
        1,
        "the landing's turn begins the step the landing owes\n{}",
        run.control.describe()
    );
    assert_eq!(run.control.next_due(), Some(10));
    run.write(3, block(2));
    run.control.post(token(3));
    run.control.advance_to(10);
    run.pick();
    assert!(
        run.delivered.is_empty(),
        "the later write executed while the landing's step ran and waits for the next step\n{}",
        run.control.describe()
    );
    assert_eq!(steps_begun(&run.control), 2);
    assert_eq!(
        run.control.next_due(),
        Some(20),
        "the second step's end is due behind a first step whose one write was written back"
    );
    run.control.advance_to(20);
    run.pick();
    assert_eq!(run.delivered, tokens(&[3]));
    run.assert_gate();
}

#[test]
fn a_cut_lands_a_write_posted_behind_a_closed_admission_gate_by_its_draw() {
    let arena = arena();
    for kind in [Kind::Reporting, Kind::Hiding] {
        let mut journaled = [0; 3];
        for seed in 0..SEEDS {
            let mut run = Run::new(&arena, kind, 1000, REPORTED.journal_bytes);
            run.write(1, block(0));
            run.control.select(Stage::Post, 0).unwrap();
            assert_eq!(
                run.control.ready(Stage::Admit),
                tokens(&[1]),
                "{kind:?}: the posted completion waits for its admission"
            );
            run.pick();
            assert!(run.delivered.is_empty(), "{kind:?}");
            sum(&mut journaled, run.cut(seed).journaled);
        }
        assert!(
            journaled.iter().all(|&count| count > 0),
            "{kind:?}: the posted write ends old, new and garbage: {journaled:?}"
        );
    }
}

#[test]
#[should_panic(expected = "a token names one write between rebases")]
fn a_run_refuses_a_token_used_again_with_no_rebase_between() {
    let arena = arena();
    let mut run = Run::new(&arena, Kind::Hiding, 0, REPORTED.journal_bytes);
    run.write(1, block(0));
    run.control.post(token(1));
    run.pick();
    assert_eq!(run.delivered, tokens(&[1]));
    run.write(1, block(1));
}

/// The device takes a write from its queue behind the doorbell's ring alone, so a cut lands no byte of a write that stands unrung. The same write behind its ring is one the device holds, and a cut may land it.
#[test]
fn a_cut_lands_no_byte_of_a_write_whose_doorbell_never_rang() {
    let arena = arena();
    let seeded = seeded();
    for kind in [Kind::Bare, Kind::Qualified] {
        let mut landed = 0;
        for seed in 0..SEEDS {
            for rung in [false, true] {
                let mut run = Run::new(&arena, kind, 0, 0);
                run.write(1, block(1));
                run.disk.leave_unrung(token(1));
                if rung {
                    assert_eq!(run.disk.ring(false), 1, "the ring releases the write");
                }
                let cut = run.control.cut(seed);
                let changed = run.control.device(0, CAPACITY as usize) != seeded;
                if rung {
                    landed += usize::from(changed);
                } else {
                    assert!(
                        !changed && cut.sectors.is_empty(),
                        "{kind:?}, seed {seed}: the cut changed the range of a write the device never took: {:?}",
                        cut.sectors
                    );
                }
            }
        }
        assert!(
            landed > 0,
            "{kind:?}: a cut lands the write once its doorbell rang"
        );
    }
}
