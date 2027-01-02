//! The runs of this directory's cases over a simulated device in SPDK's place, which states what a bound io2 volume
//! states and the simulated rig of the cycle leaves out: reservation limits with their gate, a queue above the table's
//! depth, the Identify values of an EBS volume with its atomic unit of 16,384 bytes and its largest transfer, and
//! authorities from the soak store.

use std::rc::Rc;

use super::*;
use crate::bind::mappings_tests::sample;
use crate::storage::device::BlockWrite;
use crate::storage::device::identify_fixture::{RESERVING_EBS, facts_sized};
use crate::storage::device::sim::{Media, QuiesceMode, SimConfig, SimControl, media, sim_attached};
use crate::storage::gate_fixture::{self, Reserving, reserving_as};
use crate::storage::volume_fixture::{MEDIA, config_for};
use crate::storage::{PoolKind, QuiesceProgress, QuiesceStatus, ReservationLimits};

/// The rig [`Spdk`] with a simulated device in SPDK's place. One registry holds the volume's registrations across its
/// drivers, as the volume does.
struct Stated<'a> {
    arena: &'a BufferArena<TestPlatform>,
    media: Media,
    registry: gate_fixture::Control,
    control: Option<SimControl>,
    limits: ReservationLimits,
    queue_depth: u32,
    form: BlockWrite,
    attaches: usize,
}

impl<'a> Stated<'a> {
    fn new(arena: &'a BufferArena<TestPlatform>) -> Self {
        Self {
            arena,
            media: media(MEDIA),
            registry: gate_fixture::registry(),
            control: None,
            limits: ReservationLimits::new(2, 2, 10, 10).unwrap(),
            queue_depth: CONFIG.queue_depth,
            form: BlockWrite::Atomic,
            attaches: 0,
        }
    }

    /// A fresh driver of the medium, which takes reads and writes as SPDK's does once its canary was read.
    fn started(&mut self) -> Reserving {
        assert!(self.control.is_none(), "one driver at a time");
        let mut facts = facts_sized(RESERVING_EBS, MEDIA / 512);
        facts.block_write = self.form;
        let config = SimConfig {
            queue_depth: self.queue_depth,
            max_transfer: RESERVING_EBS.limits.command,
            ..config_for(7)
        };
        let (disk, control) = sim_attached(config, Rc::clone(&self.media), facts);
        self.control = Some(control);
        self.attaches += 1;
        reserving_as(disk, &self.registry, gate_fixture::own(), 10)
            .with_limits(self.limits)
            .with_medium_open()
    }

    /// Ends a driver that holds no command by its proven stop. Every buffer of the arena is free behind it.
    fn halted(&mut self, mut disk: Reserving) {
        let control = self.control.take().expect("an attached disk");
        control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
        for kind in [
            PoolKind::ReadResponse,
            PoolKind::ReceiveWrite,
            PoolKind::Maintenance,
            PoolKind::Reservation,
        ] {
            let report = self.arena.report(kind);
            assert_eq!(report.free, report.count, "{kind:?}");
        }
    }
}

impl<'a> Rig<'a> for Stated<'a> {
    type Disk = Reserving;

    const PATIENCE: Patience = <Spdk<'_, '_> as Rig<'_>>::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        let disk = self.started();
        tenured(storage, self.arena, disk, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.control.as_ref().expect("an attached disk").tick(64);
        let _ = volume.poll_storage(0, out);
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, _: Captured) {
        self.close(volume);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        let (started, mut out) = (Instant::now(), Vec::with_capacity(8));
        let (quiesced, disk) = close_and_release(
            volume,
            |ticks| Self::PATIENCE.allows(ticks, started.elapsed()),
            |volume| {
                self.step(volume, &mut out);
                out.clear();
            },
        );
        assert_eq!(quiesced, Quiesced::AllReturned);
        drop(out);
        self.halted(disk);
    }
}

impl<'a> AtRest<'a> for Stated<'a> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.arena
    }

    fn table(&mut self) -> CommandTable<'a, Self::Disk> {
        let disk = self.started();
        rested(self.arena, disk)
    }

    fn poll(&mut self, table: &mut CommandTable<'a, Self::Disk>, out: &mut Vec<Terminal<'a>>) {
        self.control.as_ref().expect("an attached disk").tick(64);
        table.poll(out);
    }

    fn end(&mut self, mut table: CommandTable<'a, Self::Disk>) {
        let quiesced = table.quiesce(&mut Vec::new());
        assert_eq!(quiesced, QuiesceProgress::Quiesced(Quiesced::AllReturned));
        let Ok(disk) = table.release_idle() else {
            panic!("a quiesced table holds no command");
        };
        self.halted(disk);
    }

    fn admitted(&self) -> bool {
        false
    }
}

/// A state directory of its own that names a volume, for the draw of sessions.
fn state() -> std::path::PathBuf {
    let base = crate::bind::fixture::disk_temp_base();
    let state = crate::scratch::own_dir(&base, "damage-sessions", 0o700);
    sample(None).write(&state.join("mappings")).unwrap();
    state
}

/// The case of the rows and the three runs hold in turn over one volume that states what a bound one states, under the
/// limits, the queue, the transfer, the blocks, the buffers, the budget, the clocks and the patience of [`Spdk`]. Each
/// run's sessions ascend above those of the one ahead of it, though it takes the owner lock anew. Each tenure passes
/// its gate by three reservation commands, which count the tenures. The attaches, and the end of the bytes written to
/// the unit, are those that the module of the cases states.
#[test]
fn each_run_holds_over_a_device_that_states_what_a_bound_volume_states() {
    let _live = crate::bind::fixture::Live::enter();
    let state = state();
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Stated::new(&arena);
    let mut sessions = Vec::new();
    let (mut commands, mut attaches) = (0, 0);
    for (run, tenures, attached, end) in [
        (Run::Rows, 12, 25, 385_024),
        (Run::Arms(0), 62, 112, 311_296),
        (Run::Arms(1), 112, 187, 385_024),
        (Run::Arms(2), 52, 94, 311_296),
    ] {
        let before = rig.media.borrow().clone();
        let mut lock = OwnerLock::acquire(&state).unwrap();
        let mut authority = drawn(run, &mut lock);
        drop(lock);
        let authority = || {
            let authority = authority();
            sessions.push(authority.session().get());
            authority
        };
        let mut lines = 0;
        run.over(&mut rig, authority, |line| {
            eprintln!("{line}");
            lines += 1;
        });
        assert_eq!(lines, 2, "{run:?}");
        commands += 3 * tenures;
        attaches += attached;
        assert_eq!(rig.registry.borrow().log.len(), commands, "{run:?}");
        assert_eq!(rig.attaches, attaches, "{run:?}");
        let media = rig.media.borrow();
        let last = (0..media.len()).rfind(|&at| before[at] != media[at]);
        let last = last.expect("the run writes");
        assert!((end - 4096..end).contains(&last), "{run:?}: byte {last}");
    }
    assert!(sessions.is_sorted_by(|one, next| one < next));
    std::fs::remove_dir_all(&state).unwrap();
}

/// A volume that states a value under which no cycle reaches its load ends its run ahead of the run's first line, by a
/// message that names the value: a reservation share as large as the table, more reservation commands or longer Reports
/// than the arena's buffers hold, a queue below the table's depth, and blocks that take a seal.
#[test]
fn a_volume_that_no_cycle_runs_on_ends_its_run_ahead_of_the_first_line() {
    let limits = |registrants, commands| {
        ReservationLimits::new(registrants, commands, 10, 10).expect("limits of a driver")
    };
    type Edit<'e> = &'e dyn Fn(&mut Stated<'_>);
    let wrong: [(&str, Edit<'_>); 5] = [
        ("ReservationReserve", &|rig| {
            rig.limits = limits(2, u32::from(DEPTH))
        }),
        ("ReservationReserve", &|rig| rig.limits = limits(2, 3)),
        ("ReservationReserve", &|rig| rig.limits = limits(63, 2)),
        ("DepthExceedsDevice", &|rig| {
            rig.queue_depth = u32::from(DEPTH) - 1
        }),
        ("the volume takes the blocks", &|rig| {
            rig.form = BlockWrite::Sealed
        }),
    ];
    for (named, edit) in wrong {
        let arena = arena_on(TestPlatform::heap(4096));
        let mut rig = Stated::new(&arena);
        edit(&mut rig);
        let mut lines = Vec::new();
        let ran = std::panic::AssertUnwindSafe(|| {
            let authority = || unreachable!("a tenure starts under {named}");
            Run::Rows.over(&mut rig, authority, |line| lines.push(line));
        });
        let failed = std::panic::catch_unwind(ran).expect_err("the run ends");
        let message = failed.downcast_ref::<String>().expect("a message");
        assert!(message.contains(named), "{named}: {message}");
        assert_eq!(lines, Vec::<String>::new(), "{named}");
    }
}
