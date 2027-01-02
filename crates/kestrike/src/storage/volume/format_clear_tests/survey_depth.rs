//! Each device kind's shares bound concurrent survey reads (SURVEY-DEPTH). The clear and the first root write follow delivery of the final survey completion (CLEAR-BEFORE-RESET).

use super::*;
use crate::bind::DeviceKind;
use crate::storage::AttachShape;
use crate::storage::ledger::EngineBudget;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume::Volume;
use crate::storage::volume::metadata::survey_reads;
use crate::storage::volume::volume_tests::CHUNK;
use crate::storage::volume_fixture::{OfKind, TICK};

/// One survey of `SMALL` takes 25 one-unit reads.
pub(super) const READS: usize = 25;
/// Survey read `LATE_READ` covers unit `LATE`.
const LATE: u64 = 35;
const LATE_READ: usize = 20;
const _: () = assert!(15 + LATE_READ as u64 == LATE);
const DEEP: u16 = 16;
pub(super) const FAILED: DeviceStatus = DeviceStatus::Kernel(-5);

pub(super) fn storage_reading(
    layout: Layout,
    (reads, metadata): (u32, u32),
) -> Storage<TestPlatform> {
    let grown = layout.units - 16;
    storage_changed(reads, |volume| {
        volume.metadata_units += grown;
        volume.raw_bytes += grown as usize * UNIT as usize;
        volume.metadata_commands = metadata;
    })
    .expect("valid")
}

pub(super) fn device_of(store: &Media, transfer: u32, depth: u16) -> (SimDisk, SimControl) {
    let capacity = store.borrow().len() as u64;
    let config = SimConfig {
        seed: 7,
        capacity,
        queue_depth: u32::from(depth),
        max_transfer: transfer,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    sim_attached(config, Rc::clone(store), facts_for(capacity, transfer))
}

pub(super) fn attach_deep<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    disk: SimDisk,
    (layout, depth): (Layout, u16),
) -> TestVolume<'s, 'a> {
    Volume::attach(
        storage,
        arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture().laid_out(layout),
        depth,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach")
}

pub(super) fn ended(control: &SimControl, token: CommandToken) -> usize {
    let delivered = super::super::bootstrap_tests::positions(control, token).1;
    delivered.expect("the read ended")
}

/// `surveys` and `held` list survey reads in submission order.
pub(super) struct Start<'v, 's, 'a> {
    pub(super) volume: &'v mut TestVolume<'s, 'a>,
    control: &'v SimControl,
    pub(super) probes: usize,
    seen: usize,
    pub(super) surveys: Vec<CommandToken>,
    pub(super) held: Vec<CommandToken>,
}

impl<'v, 's, 'a> Start<'v, 's, 'a> {
    pub(super) fn formatted(volume: &'v mut TestVolume<'s, 'a>, control: &'v SimControl) -> Self {
        assert_eq!(run(volume, control, 64), MetadataOutcome::Unformatted);
        let probes = commands(control).len();
        volume
            .format_from(fixture_format)
            .expect("two invalid roots");
        Self {
            volume,
            control,
            probes,
            seen: probes,
            surveys: Vec::new(),
            held: Vec::new(),
        }
    }

    /// `holds` receives a zero-based survey-read ordinal across rounds. The return value counts all commands accepted since the previous round.
    fn round(&mut self, holds: impl Fn(usize) -> bool) -> usize {
        self.round_of(Operation::Read, holds)
    }

    pub(super) fn round_of(&mut self, followed: Operation, holds: impl Fn(usize) -> bool) -> usize {
        let _ = self.volume.poll_storage(0, &mut Vec::with_capacity(16));
        let new = accepted(self.control).split_off(self.seen);
        self.seen += new.len();
        for (token, command) in &new {
            if command.0 == followed && region(command) {
                if holds(self.surveys.len()) {
                    self.control.hold(*token);
                    self.held.push(*token);
                }
                self.surveys.push(*token);
            }
        }
        self.control.tick(64);
        new.len()
    }

    pub(super) fn release(&mut self, token: CommandToken) {
        self.held.retain(|held| *held != token);
        self.control.release(token);
        self.control.tick(64);
    }

    pub(super) fn running(&self) -> bool {
        let bootstrapping = self.volume.metadata_outcome() == MetadataOutcome::Bootstrapping;
        bootstrapping && !self.volume.storage().is_closed()
    }

    pub(super) fn finish(&mut self) {
        for _ in 0..256 {
            if !self.running() {
                break;
            }
            self.round(|_| false);
        }
        let _ = self.volume.poll_storage(0, &mut Vec::with_capacity(16));
    }

    pub(super) fn sent(&self) -> Vec<(Operation, u64, u32)> {
        commands(self.control).split_off(self.probes)
    }

    fn first_write(&self) -> Option<usize> {
        let behind = accepted(self.control).split_off(self.probes);
        let write = behind
            .iter()
            .find(|(_, command)| command.0 == Operation::Write);
        write.map(|&(token, _)| super::super::bootstrap_tests::positions(self.control, token).0)
    }
}

fn readings(at: u64, count: u64, lens: (u32, u32), times: usize) -> Vec<(Operation, u64, u32)> {
    let once = runs(at, count, lens).into_iter();
    let once: Vec<_> = once.map(|(at, len)| (Operation::Read, at, len)).collect();
    (0..times).flat_map(|_| once.clone()).collect()
}

#[test]
fn a_first_start_holds_as_many_survey_reads_at_the_device_as_its_kind_s_read_and_metadata_shares_and_maintenance_buffers_give()
 {
    let kinds = [
        (DeviceKind::Hdd, 9, 17, 720),
        (DeviceKind::Ebs, 9, 17, 720),
        (DeviceKind::Nvme, 16, 33, 1_280),
    ];
    for (kind, bound, reads, cell_bytes) in kinds {
        let shape = AttachShape::expected(kind, CHUNK);
        let buffers = shape.maintenance();
        let (len, depth) = (shape.buffer_bytes, shape.table_depth);
        assert_eq!(
            survey_reads(shape.read_commands, shape.metadata_commands, buffers) as usize,
            bound,
            "{kind:?}: {shape:?} with {buffers} maintenance buffers"
        );
        let store = used_media(1 << 24);
        let (storage, arena) = (
            storage_reading(PLAN, (shape.read_commands, shape.metadata_commands)),
            arena_maintaining(buffers, len),
        );
        let _kind = match kind {
            DeviceKind::Hdd => OfKind::hold(|facts| facts.kind = DeviceKind::Hdd),
            DeviceKind::Ebs => OfKind::hold(|facts| facts.kind = DeviceKind::Ebs),
            DeviceKind::Nvme => OfKind::hold(|facts| facts.kind = DeviceKind::Nvme),
        };
        let (disk, control) = device_of(&store, len, depth);
        let mut volume = attach_deep(&storage, &arena, disk, (PLAN, depth));
        let attached = volume.table.attach_facts().map(|facts| facts.kind);
        assert_eq!(attached, Some(kind), "the kind that the volume attached");
        assert_eq!(volume.metadata.commands.len(), bound.max(3), "{kind:?}");
        assert_eq!(
            size_of_val(&*volume.metadata.commands),
            cell_bytes,
            "{kind:?}"
        );
        let mut start = Start::formatted(&mut volume, &control);
        let (mut quiet, mut batches) = (0, Vec::new());
        for _ in 0..256 {
            if !start.running() {
                break;
            }
            let submitted = start.round(|_| true);
            assert!(
                control.outstanding() <= bound,
                "{kind:?}: the device holds {} commands",
                control.outstanding()
            );
            quiet = if submitted == 0 { quiet + 1 } else { 0 };
            // The test treats three consecutive rounds with zero accepted commands as the batch boundary for held survey reads.
            if quiet == 3 && !start.held.is_empty() {
                batches.push(start.held.len());
                for token in start.held.clone() {
                    start.release(token);
                }
            }
        }
        start.finish();
        let probes = start.probes;
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open, "{kind:?}");
        let (whole, rest) = (reads as usize / bound, reads as usize % bound);
        let mut once = vec![bound; whole];
        once.extend((rest > 0).then_some(rest));
        assert_eq!(batches, [&once[..], &once[..]].concat(), "{kind:?}");
        assert_eq!(most_outstanding(&control, probes), bound, "{kind:?}");
        let tail = 4_206_592 - (reads - 1) * u64::from(len);
        let twice = readings(872_448, reads, (len, tail as u32), 2);
        let roots = ROOTS.map(|(at, len)| (Operation::Write, at, len));
        let sent = commands(&control).split_off(probes);
        assert_eq!(sent, [&twice[..], &roots[..]].concat(), "{kind:?}");
    }
}

pub(super) struct Rig {
    pub(super) store: Media,
    storage: Storage<TestPlatform>,
    arena: BufferArena<TestPlatform>,
    pub(super) bound: usize,
}

impl Rig {
    pub(super) fn over(store: Media, (metadata, buffers): (u32, u32)) -> Self {
        Self {
            store,
            storage: storage_reading(SMALL, (8, metadata)),
            arena: arena_maintaining(buffers, 4_096),
            bound: survey_reads(8, metadata, buffers) as usize,
        }
    }

    pub(super) fn attach(&self) -> (TestVolume<'_, '_>, SimControl) {
        let (disk, control) = device_of(&self.store, 16_384, DEEP);
        let volume = attach_deep(&self.storage, &self.arena, disk, (SMALL, DEEP));
        (volume, control)
    }
}

/// `SHARES` pairs each metadata share (one or two commands) with the maximum number of outstanding survey reads for eight read commands and sixteen maintenance buffers.
pub(super) const SHARES: [(u32, usize); 2] = [(1, 9), (2, 10)];

pub(super) fn once() -> Vec<(Operation, u64, u32)> {
    readings(SMALL_AT, READS as u64, (4_096, 4_096), 1)
}

#[test]
fn survey_reads_that_end_in_reverse_order_hold_the_second_survey_and_the_first_root_write_behind_the_last_end()
 {
    for (share, bound) in SHARES {
        let rig = Rig::over(used_media(1 << 22), (share, 16));
        assert_eq!(rig.bound, bound, "premise");
        let (mut volume, control) = rig.attach();
        let mut start = Start::formatted(&mut volume, &control);
        let mut batches = Vec::new();
        for _ in 0..256 {
            if !start.running() {
                break;
            }
            if start.round(|_| true) == 0 && !start.held.is_empty() {
                batches.push(start.held.clone());
                for token in start.held.clone().into_iter().rev() {
                    start.release(token);
                }
            }
        }
        start.finish();
        let (surveys, sent) = (start.surveys.clone(), start.sent());
        let first_write = start.first_write().expect("a root write");
        let probes = start.probes;
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
        assert_eq!(surveys.len(), 2 * READS);
        assert_eq!(batches[0].len(), bound, "the first batch fills the bound");
        for batch in &batches {
            let ends: Vec<usize> = batch.iter().map(|&token| ended(&control, token)).collect();
            assert!(
                ends.windows(2).all(|pair| pair[0] > pair[1]),
                "premise: a batch's reads end in the reverse of their submission: {ends:?}"
            );
        }
        let last = |reads: &[CommandToken]| reads.iter().map(|&token| ended(&control, token)).max();
        let second = super::super::bootstrap_tests::positions(&control, surveys[READS]).0;
        assert_eq!(
            (
                last(&surveys) < Some(first_write),
                last(&surveys[..READS]) < Some(second)
            ),
            (true, true),
            "a share of {share}: the first root write, and the second survey's first read, behind the last end"
        );
        let roots = ROOTS.map(|(at, len)| (Operation::Write, at, len));
        assert_eq!(sent, [&once()[..], &once()[..], &roots[..]].concat());
        assert_eq!(most_outstanding(&control, probes), bound);
        assert_eq!(generations(&rig.store), [Some(volume.session()); 2]);
    }
}

/// On return the device holds the last `bound` reads of survey `survey`, and every earlier survey read has ended.
fn hold_last_reads(start: &mut Start<'_, '_, '_>, (survey, bound): (usize, usize)) {
    let through = (survey + 1) * READS;
    let last = through - bound..through;
    for _ in 0..256 {
        let submitted = start.round(|read| last.contains(&read));
        if submitted == 0 && start.surveys.len() == through && start.held.len() == bound {
            return;
        }
        assert!(
            start.running(),
            "the start ended ahead of survey {survey}'s last reads"
        );
    }
    panic!("the device never held the last reads of survey {survey}");
}

/// After the `LATE` read ends, the remaining survey reads stay outstanding for three rounds and must all end before the first write. The return value is the capture position of the final survey read completion.
fn end_late_read_first(start: &mut Start<'_, '_, '_>, survey: usize, reversed: bool) -> usize {
    let late = start.surveys[survey * READS + LATE_READ];
    let out = start.held.len() - 1;
    start.release(late);
    for _ in 0..3 {
        start.round(|_| true);
        assert_eq!(start.first_write(), None, "a write with survey reads out");
        assert_eq!(start.held.len(), out);
    }
    let mut rest = start.held.clone();
    if reversed {
        rest.reverse();
    }
    for token in rest {
        assert_eq!(start.first_write(), None, "a write with survey reads out");
        start.release(token);
        start.round(|_| true);
    }
    start.finish();
    let reads = &start.surveys[survey * READS..(survey + 1) * READS];
    let ends = reads.iter().map(|&token| ended(start.control, token));
    ends.max().expect("a survey's reads")
}

#[test]
fn a_mark_of_the_second_survey_found_with_other_reads_out_begins_the_clear_behind_the_last_of_them()
{
    for ((share, bound), reversed) in SHARES
        .into_iter()
        .flat_map(|row| [(row, false), (row, true)])
    {
        let rig = Rig::over(used_media(1 << 22), (share, 16));
        let (mut volume, control) = rig.attach();
        let (shard, own) = (volume.tenure().shard(), volume.tenure().get());
        let mut start = Start::formatted(&mut volume, &control);
        hold_last_reads(&mut start, (1, bound));
        put(&rig.store, LATE, &block(BlockWrite::Atomic, shard, own));
        let last = end_late_read_first(&mut start, 1, reversed);
        let (clear, sent) = (start.first_write(), start.sent());
        assert!(
            Some(last) < clear,
            "{reversed}: the clear begins behind the last end"
        );
        let zeros = [(Operation::Write, LATE * UNIT, 4_096)];
        let expected = [&once()[..], &once()[..], &zeros[..], &once()[..]].concat();
        assert_eq!(sent, expected, "{reversed}");
        assert_eq!(volume.report().read_errors, 1, "{reversed}");
        let bootstrapping = MetadataOutcome::Bootstrapping;
        ended_ahead_of_its_roots(&mut volume, &control, (&rig.store, bootstrapping));
        assert!(unit_of(&rig.store, LATE).iter().all(|&byte| byte == 0));
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Ended {
    sent: Vec<(Operation, u64, u32)>,
    outcome: MetadataOutcome,
    closed: bool,
    media: Vec<u8>,
}

fn ended_as(start: &Start<'_, '_, '_>, store: &Media) -> Ended {
    Ended {
        sent: start.sent(),
        outcome: start.volume.metadata_outcome(),
        closed: start.volume.storage().is_closed(),
        media: store.borrow().to_vec(),
    }
}

/// A run with one maintenance buffer for each metadata command supplies the expected `Ended` value for both concurrent completion orders.
fn within_the_metadata_share_with_a_failed_read(share: u32) -> Ended {
    let rig = Rig::over(used_media(1 << 22), (share, share));
    let (mut volume, control) = rig.attach();
    let mut start = Start::formatted(&mut volume, &control);
    for _ in 0..256 {
        start.round(|read| read == LATE_READ);
        if let [token] = start.held[..] {
            control.fault(token, Fault::Status(FAILED));
            start.release(token);
            break;
        }
    }
    start.finish();
    let within = most_outstanding(&control, start.probes);
    assert_eq!(within, share as usize, "premise");
    ended_as(&start, &rig.store)
}

#[test]
fn a_survey_read_that_fails_with_other_reads_out_ends_the_start_as_a_start_whose_reads_stay_within_its_metadata_share()
 {
    for ((share, bound), reversed) in SHARES
        .into_iter()
        .flat_map(|row| [(row, false), (row, true)])
    {
        let today = within_the_metadata_share_with_a_failed_read(share);
        let zeros = [(Operation::Write, LATE * UNIT, 4_096)];
        assert_eq!(today.sent, [&once()[..], &zeros[..], &once()[..]].concat());
        assert_eq!(
            (today.outcome, today.closed),
            (MetadataOutcome::Bootstrapping, true)
        );
        let rig = Rig::over(used_media(1 << 22), (share, 16));
        let (mut volume, control) = rig.attach();
        let mut start = Start::formatted(&mut volume, &control);
        hold_last_reads(&mut start, (0, bound));
        control.fault(start.surveys[LATE_READ], Fault::Status(FAILED));
        let last = end_late_read_first(&mut start, 0, reversed);
        assert!(
            Some(last) < start.first_write(),
            "{reversed}: the clear begins behind the last end"
        );
        assert_eq!(ended_as(&start, &rig.store), today, "{reversed}");
        assert_eq!(most_outstanding(&control, start.probes), bound);
        let bootstrapping = MetadataOutcome::Bootstrapping;
        ended_ahead_of_its_roots(&mut volume, &control, (&rig.store, bootstrapping));
        drop(volume);

        let next = Rig::over(Rc::clone(&rig.store), (share, 16));
        let (mut volume, control) = next.attach();
        let mut start = Start::formatted(&mut volume, &control);
        start.finish();
        let roots = ROOTS.map(|(at, len)| (Operation::Write, at, len));
        assert_eq!(
            start.sent(),
            [&once()[..], &once()[..], &roots[..]].concat()
        );
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    }
}

#[test]
fn a_device_lost_with_survey_reads_out_ends_the_start_and_their_later_ends_bring_no_write() {
    let rig = Rig::over(used_media(1 << 22), (1, 16));
    let (mut volume, control) = rig.attach();
    let mut start = Start::formatted(&mut volume, &control);
    for _ in 0..8 {
        if start.round(|_| true) == 0 && start.held.len() == rig.bound {
            break;
        }
    }
    assert_eq!(start.held.len(), rig.bound, "premise");
    control.set_gone();
    // The released read's terminal frees a cell, and the gone device refuses the next survey read's submit.
    start.release(start.held[0]);
    for _ in 0..4 {
        start.round(|_| true);
    }
    assert_eq!(
        start.held.len(),
        rig.bound - 1,
        "survey reads are out at the loss"
    );
    assert!(start.volume.is_lost() && start.volume.storage().is_closed());
    for token in start.held.clone() {
        start.release(token);
    }
    start.finish();
    assert_eq!(start.sent(), once()[..rig.bound]);
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
    for _ in 0..4 {
        tick(&mut volume, &control);
    }
    assert_eq!(written(&control), []);
    assert_eq!(generations(&rig.store), [None; 2]);
}
