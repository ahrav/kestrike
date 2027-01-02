//! Each per-shard owner incarnation that reads its role is one call of `host::incarnation::begin`, the phase the
//! hardware's driver runs first: it publishes its `Starting` status, reads its role and runs its sequence through a
//! `host::Fencer` over its host's `Reserving` device double on the shard's media. A role read that names the host
//! standby reaches the standby branch inside that call, which the fleet cuts at its first view period. Each later
//! view period of a named standby runs `host::incarnation::standby`, the branch `begin` dispatches to, and no
//! `begin` ([`stand_by`]). The fencer and every host's device
//! double of one volume share the cell's reservation table (`World::reservation`), so a fencer's commands and a
//! tenure's Reports read one table. `host::serve::start_up_with_nonce`, the steps of `start_up` under the boot nonce
//! the fleet scripts from the cell's count of tenures served, starts the tenure `begin` returns, and each of its
//! owner turns in the round loop is one `host::serve::turn_up` until the bring-up reads `Live` or ends short of it.
//! The fleet steps many owners on one thread, so it drives the phases and not the two loops of the hardware's
//! driver, `host::serve::bring_up` and `host::serve::serve`.
//! A blank volume's format ID is the one `turn_up` draws from the operating system. In a host scenario a rising
//! tenure joins the fleet's bring-ups in progress ([`Rise`]) and the host loop goes on with its queued work, so a
//! second recovery of the same host starts while the first loads and the round loop steps both loads in each round.
//! Each bring-up's recovery is accounted once its client session is active.

use std::cell::{Cell as Slot, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;

use crate::bind::NvmeBinding;
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::ControlPlane;
use crate::failover::evidence::Pair;
use crate::failover::fresh::{LocalRecords, Refusals};
use crate::failover::poll::Holder;
use crate::failover::record::LocalRecord;
use crate::failover::records::{Host, Reach, Record, ShardRecord, VolumeRecord, VolumeState};
use crate::failover::report::{RecoveryCheck, RecoveryRefusal};
use crate::failover::restart::tests::Stored;
use crate::failover::restart::{Local, LocalSource};
use crate::failover::retire::Target;
use crate::failover::single_reach::{HoldRecords, HoldSource};
use crate::host::fencer::{Admitted, Connect};
use crate::host::incarnation::{Begun, Single};
use crate::host::link::Run;
use crate::host::recover_reach_tests::{admission_on, compared, mapped_at, past_the_wait};
use crate::host::time_namespace::Source;
use crate::host::{self, Exit, HostGate, Role};
use crate::oracle::Tenure;
use crate::storage::SpdkAttachError;
use crate::storage::device::connect::ConnectError;
use crate::storage::device::sim::{Captured, SimControl, SimDisk, sim_attached};
use crate::storage::device::{CommandToken, CompletionSink, DeviceRange, Disk, DmaRange, IO_UNIT};
use crate::storage::gate_fixture::{OwnerClock, Reserving, limits, reserving_as};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{
    Alarm, Client, Key, RecordClass, Regression, Store, StoreError, Tallied, WatermarkLog,
};
use crate::storage::volume_fixture::{BUFFER, DEPTH, TICK, config_for, facts};
use crate::storage::{EngineBudget, Operation, ServingClock};

use super::super::super::link::{Faults, network};
use super::super::super::owner::Keys;
use super::super::super::owner_tests::{Mux, PRINCIPALS, composed_owner, entries};
use super::super::{Grounds, Pools, ROUND_US, Serving};
use super::plane::TakeoverPlane;
use super::supervised::{HAND_OVER_TRIES, Supervised, Wire};
use super::topology::Member;
use super::{Cell, Fleet, Live, Stopped, fleet_instance};

/// After `drive` attaches a `SimControl`, each `now_us` call ticks that device, so a held command completes or times
/// out as the readings advance. A [`Released`] guard drops the clock's handle once the fencing that read it has
/// returned or unwound.
#[derive(Default)]
pub(crate) struct FencerClock {
    control: RefCell<Option<SimControl>>,
    now: Slot<u64>,
}

impl FencerClock {
    fn drive(&self, control: &SimControl) {
        *self.control.borrow_mut() = Some(control.clone());
    }
}

/// Drops a fencer clock's device handle when the guard drops, on return and on unwind. Each function that drives a
/// clock binds the guard ahead of the drive, so a clock that outlives the call, as a thread's shared grounds do
/// ([`WAITS`]), ticks no device of a call that has ended.
struct Released<'g>(&'g FencerClock);

impl Drop for Released<'_> {
    fn drop(&mut self) {
        self.0.control.borrow_mut().take();
    }
}

impl ServingClock for FencerClock {
    fn now_us(&self) -> Option<u64> {
        if let Some(control) = self.control.borrow().as_ref() {
            control.tick(64);
        }
        let now = self.now.get();
        self.now.set(now + 1);
        Some(now)
    }
}

pub(super) type Hold = Rc<Slot<bool>>;

pub(super) struct OwnerLocal(pub(super) Stored, pub(super) Hold);

impl LocalSource for OwnerLocal {
    fn local(&self) -> Result<LocalRecord, Local> {
        self.0.local()
    }
}

impl LocalRecords for OwnerLocal {
    fn persist(
        &mut self,
        _: &Holder,
        _: u32,
        _: crate::failover::identity::Key,
    ) -> Result<LocalRecord, AdmissionError> {
        Err(AdmissionError::AttemptConsumed)
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

impl HoldSource for OwnerLocal {
    fn held(&self, _: &LocalRecord) -> Result<bool, Local> {
        Ok(self.1.get())
    }

    fn release_held(&self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.1.set(false);
        Ok(())
    }
}

impl HoldRecords for OwnerLocal {
    fn hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!(
            "an owner of single reach restarts, and only a single-reach fresh sequence writes the hold"
        )
    }

    fn release_hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!(
            "an owner of single reach restarts, and only a single-reach fresh sequence releases the hold"
        )
    }
}

pub(super) enum Incarnation<'w> {
    Tenure(
        Box<host::Tenure<'w, TestPlatform, Reserving>>,
        SimControl,
        Rc<Slot<u64>>,
    ),
    Ended(Exit, Option<RecoveryRefusal>),
    Waits(Role),
    Unread(StoreError),
}

/// The names of the reservation commands `table` logged from `from` on, in order.
pub(super) fn commands_since(
    table: &crate::storage::gate_fixture::Control,
    from: usize,
) -> Vec<&'static str> {
    use crate::storage::ReservationCommand as C;
    (table.borrow().log[from..].iter())
        .map(|command| match command {
            C::Register { .. } => "register",
            C::Report { .. } => "report",
            C::Acquire { .. } => "acquire",
            C::PreemptAndAbort(_) => "preempt",
            C::PreemptLineage(_) => "lineage",
            C::PreemptEnded(_) => "ended",
        })
        .collect()
}

/// The device double of the host issuing as `pair` on `cell`'s media and reservation table. A pair the table holds
/// keeps its controller ID; another takes the next. While the volume is stalled or lost, the table delivers no
/// reservation completion, so a sequence's first command times out. Under [`Cell::stray_read`](super::Cell) the double
/// accepts and ends that one read ahead of every command of the process, where the cell asks no write ahead of it.
fn device(cell: &Cell, pair: Pair) -> (Reserving, SimControl) {
    let world = &cell.world;
    let (mut disk, control) = sim_attached(config_for(7), Rc::clone(&world.a.media), facts(BUFFER));
    if let Some((unit, false)) = cell.stray_read {
        read_unit(&mut disk, &control, unit);
    }
    let mut table = world.reservation.borrow_mut();
    let held = table.entries.iter().find(|entry| entry.pair == pair);
    let next = (table.entries.iter())
        .map(|entry| entry.cntlid)
        .max()
        .unwrap_or(0)
        + 1;
    let cntlid = held.map_or(next, |entry| entry.cntlid);
    table.budget = (cell.device != super::volumes::Device::Up).then_some(0);
    drop(table);
    let disk = reserving_as(disk, &world.reservation, pair, cntlid);
    if cell.reach == Reach::Shared {
        return (disk, control);
    }
    control.state_single_reach(pair, cell.reach);
    (disk.without_reservations(), control)
}

/// One read of device unit `unit`, submitted to `disk`, executed and picked before the driver is handed on.
fn read_unit(disk: &mut SimDisk, control: &SimControl, unit: u32) {
    const LEN: u32 = IO_UNIT as u32;
    let mut page = vec![0_u8; IO_UNIT];
    let memory = DmaRange::new(NonNull::from(&mut page[..]).cast(), 0, LEN);
    let range = DeviceRange::new(u64::from(unit) * u64::from(LEN), LEN);
    let token = CommandToken::from_raw(u64::MAX);
    // SAFETY: `page` outlives the command, whose completion is picked below, and no reference to its bytes is formed
    // meanwhile. The two ranges have one length, a multiple of the block size, and the new driver holds no other
    // token.
    let read = unsafe { disk.submit_read(token, range.expect("a whole unit"), memory) };
    assert_eq!(read, Ok(()), "the device accepts the read");
    control.execute(token);
    control.post(token);
    let mut picked = Vec::with_capacity(1);
    disk.pick_completions(&mut CompletionSink::new(&mut picked, 1));
    let ended = matches!(picked.as_slice(), [completion] if completion.token == token);
    assert!(ended, "the read ended");
}

/// The captured submits of one write of device unit `unit` and, behind it, of one read of the unit's first `read`
/// bytes.
pub(super) fn written_and_read(unit: u32, read: u32) -> [Captured; 2] {
    const LEN: u32 = IO_UNIT as u32;
    let start = u64::from(unit) * u64::from(LEN);
    [(Operation::Write, LEN), (Operation::Read, read)].map(|(operation, len)| Captured::Submitted {
        token: CommandToken::from_raw(u64::MAX),
        operation,
        device: DeviceRange::new(start, len).expect("whole blocks of the unit"),
        host: 0,
        ordinal: 0,
    })
}

/// What an incarnation is started with: the fleet's round, the run its supervisor's core gave it, the exit
/// label of the run ahead of it as the fleet carries it ([`Fleet::behind`](super::Fleet::behind)), which its
/// `Starting` status and each ordinary status of the run carry, and its volume's link on its host, which it
/// announces on ([`Fleet::wire`](super::Fleet::wire)).
pub(super) type Started = (u64, Run, Option<crate::failover::report::Ended>, Rc<Wire>);

/// The incarnation of the owner process of `of`, issuing as `pair`, for `cell` at fleet round `round`, publishing as
/// `run`: [`host::incarnation::begin`] over the fleet's doubles, whose role read goes through `client` and whose
/// sequence runs through a fencer over the host's device double, on the arena and clock of `grounds`, under the
/// cell's bounds and serving clock.
///
/// # Panics
///
/// The incarnation panics when `begin` ends `Rerun(Unwound)` for a restart or a fresh activation.
pub(super) fn incarnate<'w, S, L, R, K>(
    cell: (&Cell, Member, Pair),
    started: Started,
    grounds: &'w Grounds,
    client: &mut Client<S, L>,
    sources: (&mut R, &mut K, &mut Refusals),
) -> Incarnation<'w>
where
    S: Store,
    L: WatermarkLog,
    R: HoldSource + HoldRecords,
    K: ControlPlane,
{
    incarnate_read(cell, started, grounds, client, sources).0
}

/// What a store client shows of a failed read ahead of a role read: its alarm, and the reads of the volume and
/// shard classes it tallied unavailable.
pub(super) fn read_state<S: Store, L: WatermarkLog>(client: &Client<S, L>) -> (Alarm, u64) {
    let tally = client.outcomes();
    let unavailable = [RecordClass::Volume, RecordClass::Shard]
        .map(|class| tally.get(class, Tallied::Unavailable));
    (client.alarm(), unavailable.iter().sum())
}

/// The error of the role read that `begin` ended `Rerun::Records` on. `begin` keeps no value of that error, so the
/// fleet names it from what the read left on `client` since `before` ([`read_state`]): a client that was withdrawn
/// ahead of the read refused it, an alarm the read raised names its withdrawal, and a read the client tallied
/// unavailable returned no value. Each alarm names the one regression the client raises it for: `Regression` a
/// value below the mark, named by the shard record's key, since the fleet's store faults regress no volume record,
/// and `Checkpoint` a shard record below the checkpoint the client adopted. A read that left neither, an absent
/// record or one that does not decode, is not rebuilt: it fails the test, since no fleet scenario stores such a
/// record.
pub(super) fn unread<S: Store, L: WatermarkLog>(
    client: &Client<S, L>,
    before: (Alarm, u64),
    shard: crate::net::ownership::Shard,
) -> StoreError {
    let (alarm, unavailable) = read_state(client);
    if before.0 != Alarm::Clear {
        return StoreError::Withdrawn;
    }
    match alarm {
        Alarm::Clear if unavailable > before.1 => StoreError::Unavailable,
        Alarm::Clear => {
            panic!("a role read failed and left no alarm and no unavailable read on its client")
        }
        Alarm::Regression => StoreError::Regression(Regression::Value(Key::Shard(shard))),
        Alarm::Checkpoint => StoreError::Regression(Regression::Checkpoint(shard)),
        Alarm::Namespace => StoreError::Namespace,
        Alarm::Log => StoreError::Log,
    }
}

/// [`incarnate`], with the role its role read returned, none for a role read that failed, and the tenure that read
/// named for the host as owner ahead of a restart's bump: the tenure of the shard record the role read returned,
/// as `begin` hands it to its vetting step, when the role is `Role::Restart`. A restart that ends ahead of the
/// vetting step names none. A fresh role names none,
/// since its record holds no attempt of the host for a restart to bump, and
/// neither does a waiting or retired role or a role read that failed.
///
/// The incarnation publishes its `Starting` status to its volume's link on its host and waits one reading of its
/// turn clock for the take. That reading takes the status as the link side does ahead of an agent's turn
/// ([`Wire::take`]), so the host's agent receives it at its next turn, and the cell's supervision log
/// ([`Supervised::Starting`]) keeps the run, the phase and the exit label it carried with the store requests and
/// the reservation
/// commands the volume counted between the incarnation's start and the take, which the Starting-order oracle
/// reads. The store requests are the reads and writes of the shard's record and of the volume's record, the two
/// records the role read reads, and the log keeps the same two counts at the return of the role read and the
/// sequence ([`Supervised::Recovered`]). Every reading of the turn clock is the round's time. The `Starting`
/// status carries `ended`, the label the run was started with. A restart that ends held behind its bump hands
/// its held status over to the same cell, where it stands for the agent's next turn
/// ([`Fleet::announced`](super::Fleet::announced)).
///
/// # Panics
///
/// When `begin` returns a held status unpublished: the fleet takes the cell on the incarnation's own thread, so
/// no publish try finds it held.
pub(super) fn incarnate_read<'w, S, L, R, K>(
    (cell, of, pair): (&Cell, Member, Pair),
    started: Started,
    grounds: &'w Grounds,
    client: &mut Client<S, L>,
    sources: (&mut R, &mut K, &mut Refusals),
) -> (Incarnation<'w>, Option<Role>, Option<Tenure>)
where
    S: Store,
    L: WatermarkLog,
    R: HoldSource + HoldRecords,
    K: ControlPlane,
{
    let (disk, control) = device(cell, pair);
    let lost = cell.reach != Reach::Shared && cell.device != super::volumes::Device::Up;
    let gone =
        lost || super::ended::absent(cell.placement.volume, of.host) || unattached(cell, of.host);
    let connect = move || match gone {
        true => Err(ConnectError::Attach(SpdkAttachError::Connect)),
        false => Ok((disk, pair)),
    };
    if cell.reach == Reach::Shared {
        let device = (connect, None, control);
        return incarnate_over((cell, of), started, grounds, client, sources, device);
    }
    let mapped = NvmeBinding {
        volume: cell.placement.volume.as_str().to_owned(),
        ..mapped_at(cell.reach)
    };
    let _supplied = crate::storage::device::assume_supplies(mapped.kind);
    let entry = mapped.clone();
    let record = cell.local.0.clone().expect("the owner's local record");
    let single = Single {
        mapped,
        admit: Box::new(move |_| Ok(admission_on(record.clone(), entry.clone()))),
    };
    let connect = Admitted(move |_| connect().map(|(disk, pair)| (disk, pair, compared())));
    let device = (connect, Some(single), control);
    incarnate_over((cell, of), started, grounds, client, sources, device)
}

fn incarnate_over<'w, S, L, R, K, C>(
    (cell, of): (&Cell, Member),
    (round, run, ended, wire): Started,
    grounds: &'w Grounds,
    client: &mut Client<S, L>,
    (local, plane, refusals): (&mut R, &mut K, &mut Refusals),
    (connect, single, control): (C, Option<Single<'w>>, SimControl),
) -> (Incarnation<'w>, Option<Role>, Option<Tenure>)
where
    S: Store,
    L: WatermarkLog,
    R: HoldSource + HoldRecords,
    K: ControlPlane,
    C: Connect<Reserving>,
{
    let volume = cell.placement.volume;
    let holder = crate::failover::takeover::tests::holder_on(volume, of.host, of.instance);
    let shard = cell.placement.shard;
    let before = read_state(client);
    let inputs = host::Inputs::new(shard, holder, cell.world.bounds, limits(), 4)
        .expect("limits that agree with the bounds");
    let now = Rc::new(Slot::new(round * ROUND_US));
    let clock = OwnerClock {
        strategy: cell.world.strategy,
        now: Rc::clone(&now),
    };
    let clock: Box<dyn ServingClock> = Box::new(clock);
    let unlabeled = cell.reach != Reach::Shared && cell.record_read().label.is_none();
    let clock = match unlabeled {
        true => past_the_wait(clock, control.clone()),
        false => clock,
    };
    let released = Released(&grounds.fencer);
    grounds.fencer.drive(&control);
    let gate = HostGate::qualified();
    let standby = crate::failover::reconcile::StandbyGate::qualified();
    let announce = host::incarnation::Announce {
        link: &wire.link,
        run,
        ended,
        unsettled: wire.unsettled(),
        tries: HAND_OVER_TRIES,
        taken_us: 1,
    };
    let device = host::incarnation::Device {
        connect,
        arena: &grounds.buffers,
        clock: &grounds.fencer,
        single,
    };
    let sources = host::Sources {
        client: &mut *client,
        local,
        plane,
        refusals,
    };
    // What the volume counted when the incarnation started: the store's requests for the two records the role
    // read reads, reads and writes alike, and the reservation commands.
    let counted = || {
        let store = cell.world.records.0.borrow();
        let requests = store.requests(&Key::Shard(shard)) + store.requests(&Key::Volume(volume));
        (requests, cell.world.reservation.borrow().log.len())
    };
    let from = counted();
    // The incarnation starts at the round's time on the host agents' clock, which dates its report entry. A
    // reading that finds a status in the volume's cell is the link side's take of it.
    let now_us = || {
        if let Some(status) = wire.take() {
            let (requests, commands) = counted();
            cell.supervised.borrow_mut().push(Supervised::Starting {
                host: of.host,
                run: status.run(),
                phase: status.phase,
                ended: status.ended,
                requests: requests - from.0,
                commands: commands - from.1,
            });
        }
        round * ROUND_US
    };
    let mut recovery = cell.marked(of.host);
    let execution = crate::failover::single_reach::execution(b"fleet");
    // The fleet's owners vet nothing beside the role read: the vetting step passes every record. It keeps the
    // tenure a restart's role read named, from the shard record that read returned.
    let named = std::cell::Cell::new(None);
    let vet = |_: &mut Client<S, L>, role: Role, _: &VolumeRecord, record: &ShardRecord| {
        if matches!(role, Role::Restart) {
            named.set(Some(tenure_at(Target::of(record))));
        }
        Ok(())
    };
    // A standby role's incarnation is cut at its first view period: the period signal sets the stop flag at its
    // first call, so the standby branch returns `Exit::Stopped` behind the role read with no period run, no
    // witness read and nothing persisted. Each later view period of the process enters the branch ([`stand_by`]).
    let cut = std::sync::atomic::AtomicBool::new(false);
    let waiting = host::incarnation::Waiting {
        stop: &cut,
        period: |_| {
            cut.store(true, std::sync::atomic::Ordering::Release);
            true
        },
        now: || round * ROUND_US,
        window_us: ROUND_US,
        persist: |_| Err(AdmissionError::AttemptConsumed),
        attached: &mut || false,
    };
    let (begun, kept) = keeping(cell, || {
        host::incarnation::begin(
            (&gate, &standby, &Source::INITIAL),
            &announce,
            (&inputs, &fleet_instance, execution, vet),
            sources,
            device,
            clock,
            (&mut recovery, now_us),
            waiting,
        )
    });
    cell.mark(of.host, recovery);
    cell.keep_unheld(of.host, None);
    // The fencer reads its clock only inside `begin`.
    drop(released);
    let (requests, commands) = counted();
    let recovered = Supervised::Recovered {
        host: of.host,
        run,
        requests: requests - from.0,
        commands: commands - from.1,
    };
    cell.supervised.borrow_mut().push(recovered);
    let named = named.get();
    match begun {
        Begun::Tenure { tenure, role } => {
            (Incarnation::Tenure(tenure, control, now), Some(role), named)
        }
        Begun::Ended(ended) => {
            let host::incarnation::Unbegun {
                exit,
                device,
                refusal,
                role,
                unpublished,
                unheld,
                unrepaired,
                ..
            } = *ended;
            assert!(
                unrepaired.is_none(),
                "the fleet steps no park on a record that no host can complete on"
            );
            cell.keep_unheld(of.host, unheld);
            assert!(
                unpublished.is_none(),
                "the volume's cell refused the held status of an incarnation on every try"
            );
            // A standby role's incarnation ended at the cut of its first view period, with no device connected:
            // its process waits, and the fleet reads it as the waiting incarnation.
            if let Some(role @ (Role::Standby { .. } | Role::Unnamed)) = role {
                assert_eq!(
                    exit,
                    Exit::Stopped,
                    "a wait's incarnation ends at the cut of its first view period"
                );
                let unconnected = matches!(device, host::fencer::Release::Unconnected);
                assert!(
                    unconnected && cut.load(std::sync::atomic::Ordering::Acquire),
                    "the cut ran in the branch's view period, and the branch connected no device"
                );
                return (Incarnation::Waits(role), Some(role), None);
            }
            // A table that still owns a command ends through the proven stop, which returns its buffers to the
            // arena the slot's next tenure attaches over.
            if let host::fencer::Release::Outstanding(table) = device {
                stop_kept(table, &control, cell, kept);
            }
            // `begin` contains an unwind of its role read and of its sequence and ends `Rerun(Unwound)`. The
            // incarnation fails here, outside that boundary, so a sequence that panicked fails its test; the
            // message names the role read.
            let unwound = exit == Exit::Rerun(host::Rerun::Unwound);
            let Some(role) = role else {
                // An end ahead of the role is a role read that failed: the volume's cell is taken on the
                // incarnation's own thread alone and takes its `Starting` status, and the volume read returns
                // the holder's own volume record. An
                // unwind ahead of the role ends `Rerun(Unwound)` and fails here with its exit.
                assert_eq!(
                    exit,
                    Exit::Rerun(host::Rerun::Records),
                    "an incarnation ended ahead of its role"
                );
                let error = unread(client, before, shard);
                return (Incarnation::Unread(error), None, None);
            };
            assert!(!unwound, "the {role:?} sequence unwound");
            (Incarnation::Ended(exit, refusal), Some(role), named)
        }
    }
}

/// Runs `recovery` with the fencer's `KEEPS_COMMAND` set from `cell`'s kept command, through a guard that clears the
/// flag and returns an untaken arm to the cell on return and on unwind. A fencer that built no table, or whose table
/// refused the Report, leaves the arm for the cell's next recovery. Once a release took it, the device completes no
/// further command, so the kept command stays outstanding until the proven stop, and the returned budget is the one
/// [`stop_kept`] restores after that stop; `None` when no release took the arm.
fn keeping<T>(cell: &Cell, recovery: impl FnOnce() -> T) -> (T, Option<Option<usize>>) {
    struct Armed<'c>(&'c Cell);
    impl Drop for Armed<'_> {
        fn drop(&mut self) {
            let untaken = host::fencer::KEEPS_COMMAND.replace(false);
            self.0.keeps.set(self.0.keeps.get() || untaken);
        }
    }
    let keeps = cell.keeps.take();
    host::fencer::KEEPS_COMMAND.set(keeps);
    let armed = Armed(cell);
    let recovered = recovery();
    let untaken = host::fencer::KEEPS_COMMAND.get();
    drop(armed);
    let kept = (keeps && !untaken).then(|| {
        let mut table = cell.world.reservation.borrow_mut();
        table.budget.replace(0)
    });
    (recovered, kept)
}

/// Ends `table` through the proven stop, then restores the reservation budget `kept` saved when a kept command held
/// the device ([`keeping`]).
fn stop_kept(
    table: crate::storage::CommandTable<'_, Reserving>,
    control: &SimControl,
    cell: &Cell,
    kept: Option<Option<usize>>,
) {
    stop_table(table, control);
    if let Some(budget) = kept {
        cell.world.reservation.borrow_mut().budget = budget;
    }
}

/// What one view period of a standby's or unnamed host's wait returned.
pub(super) enum Stood<'w> {
    /// The tenure the period's takeover acquired, its device's control, and its serving clock's true-time cell.
    Tenure(
        Box<host::Tenure<'w, TestPlatform, Reserving>>,
        SimControl,
        Rc<Slot<u64>>,
    ),
    /// The exit the wait ended with: `Exit::Stopped` once the period passed with no takeover that acquired a tenure
    /// or ended the incarnation.
    Ended(Exit, Option<RecoveryRefusal>),
}

/// One view period of the wait of the owner process of `of`, a named standby issuing as `pair`, for `cell` at
/// fleet round `round`: `host::incarnation::standby`, the branch that `begin` dispatches to for a standby role,
/// over `client` and `local`, whose `period` passes at each call and sets the stop flag on its second. The
/// process's `begin` was cut at its first view period ([`incarnate_read`]), or the fleet started the process at
/// a period ([`Fleet::run_or_start`](super::Fleet::run_or_start)); the fleet's one thread steps the arm a view
/// period a call, and a `begin` a period would publish `Starting` and read the role again. The branch builds the
/// fencer, unconnected, from the period's connect, and takes its nominations from the inbox of a link of this
/// period, which holds `witness`. The wait publishes its status to that link's cell, and the period keeps the last
/// one under `of`'s host in the cell's `published`, which `Fleet::statuses` turns over to that host's agent. The
/// period reads `witness` at the time it carries, and the takeover it starts
/// runs through a fencer over the host's device double on the arena and clock of `grounds`. Its connect records
/// whether the shard record already names `of`'s host owner with no standby, read from `store` with no request, and,
/// with `acked`, whether the period's own last write of the shard record had an acknowledged `Committed` reply;
/// `client` then writes through an [`AckLogged`] store over that log, and a period with no witness passes `None`,
/// under which any device call fails the assertion. Once the branch returns the period asserts that every
/// device call followed the committed takeover (CAS-BEFORE-DEVICE, [`follows`]) and that no takeover unwound. Under
/// `early`, the branch's plant starts the fencer's device ahead of the arm and before any takeover write. With a
/// witness that early call fails the assertion. With no witness the wait returns the device with `Exit::Fault`
/// before its first period, and the period skips the assertion for that exit.
pub(super) fn stand_by<'w, S, L>(
    (cell, of, pair): (&Cell, Member, Pair),
    ((round, run, settling), store): (
        (u64, Run, &mut host::Settling),
        &crate::storage::store::sim::Shared,
    ),
    grounds: &'w Grounds,
    (client, plane, local): (&mut Client<S, L>, &mut TakeoverPlane, &Stored),
    (witness, early, acked): (
        Option<(crate::failover::detect::host::Revalidated, u64)>,
        bool,
        Option<&Acked>,
    ),
    persist: impl FnMut(crate::failover::identity::Key) -> Result<LocalRecord, AdmissionError>,
) -> Stood<'w>
where
    S: Store,
    L: WatermarkLog,
{
    let volume = cell.placement.volume;
    let holder = crate::failover::takeover::tests::holder_on(volume, of.host, of.instance);
    let shard = cell.placement.shard;
    let inputs = host::Inputs::new(shard, holder, cell.world.bounds, limits(), 4)
        .expect("limits that agree with the bounds")
        .stating(crate::storage::warm_sim::stated(&grounds.storage));
    let now = Rc::new(Slot::new(round * ROUND_US));
    let clock = OwnerClock {
        strategy: cell.world.strategy,
        now: Rc::clone(&now),
    };
    let gate = HostGate::qualified();
    let (store, host) = (store.clone(), of.host);
    // The device double is made at the connect, the takeover's first device call, so a period that starts no
    // takeover makes none. The record a device call met before the committed takeover is judged once
    // the production entry returns, outside its unwind boundary.
    let connected: RefCell<Option<SimControl>> = RefCell::new(None);
    // The record the connect met: its owner and standby, or `None` for an absent or undecodable record or one of
    // another shard, each of which the assertion after the production entry's return fails.
    type Met = Option<(Host, Option<Host>)>;
    let early_call: Slot<Option<Met>> = Slot::new(None);
    // The connect drives the grounds' clock, and the fencer reads it only inside the production entry.
    let released = Released(&grounds.fencer);
    let connect = || {
        let met = {
            let store = store.0.borrow();
            (store.current(&crate::storage::store::Key::Shard(shard)))
                .and_then(|item| ShardRecord::decode(&item.value).ok())
                .filter(|record| record.shard == shard)
                .map(|record| (record.owner, record.standby))
        };
        // A period with no write log takes no witness, so a device call it makes follows no takeover of its own.
        let own = acked.is_some_and(|acked| acked.last_acknowledged(shard));
        if !follows(met, host, own) {
            early_call.set(Some(met));
        }
        if super::ended::absent(cell.placement.volume, host) || unattached(cell, host) {
            return Err(ConnectError::Attach(SpdkAttachError::Connect));
        }
        let (disk, control) = device(cell, pair);
        grounds.fencer.drive(&control);
        *connected.borrow_mut() = Some(control);
        Ok((disk, pair))
    };
    let stop = std::sync::atomic::AtomicBool::new(false);
    let periods = Slot::new(0_u32);
    let period = |_| {
        periods.set(periods.get() + 1);
        if periods.get() > 1 {
            stop.store(true, std::sync::atomic::Ordering::Release);
        }
        true
    };
    let waiting = witness.is_none();
    let read_at = witness.as_ref().map_or(round * ROUND_US, |(_, at)| *at);
    // The link of this period: the wait publishes to its cell, and a standby's branch takes the period's
    // witness from its inbox, as an owner process takes its host agent's nominations.
    let link = host::Link::default();
    let boots = !cell.started(of.host);
    let mut recovery = cell.marked(of.host);
    let recorded = {
        let store = store.0.borrow();
        (store.current(&crate::storage::store::Key::Volume(volume)))
            .and_then(|item| VolumeRecord::decode(&item.value).ok())
            .and_then(|record| record.enrolled(of.host))
    };
    if let Some(recorded) = recorded.filter(|_| boots) {
        recovery.settle(recorded, crate::failover::report::Barrier::Settled);
    }
    let mut attached = || sees(cell, of.host);
    let standby = crate::failover::reconcile::StandbyGate::qualified();
    let (stood, kept) = {
        if let Some((witness, _)) = witness {
            let delivered = link.inbox.deliver(host::Inbound::Nominate(witness));
            assert!(delivered, "an empty inbox takes the period's witness");
        }
        let device = host::incarnation::Device {
            connect,
            arena: &grounds.buffers,
            clock: &grounds.fencer,
            single: None,
        };
        let waiting = host::incarnation::Waiting {
            stop: &stop,
            period,
            now: || read_at,
            // The fleet's detector window is one round.
            window_us: ROUND_US,
            persist,
            attached: &mut attached,
        };
        let _planted = host::incarnation::Early::set(early);
        keeping(cell, || {
            host::incarnation::standby(
                (&gate, &standby, &Source::INITIAL),
                (&link, run, settling),
                (&inputs, &fleet_instance, &mut |_, _, _, _| Ok(())),
                (client, plane, local),
                device,
                Box::new(clock),
                &mut recovery,
                waiting,
            )
        })
    };
    cell.mark(of.host, recovery);
    drop(released);
    // The status the wait published last: the host's agent turns it over through `Fleet::statuses`.
    let status = link.status.take();
    cell.period_published.set(status.is_some());
    if let Some(status) = status {
        assert_eq!(
            (status.pid, status.incarnation),
            run,
            "a wait's status carries the run its period was given"
        );
        let mut published = cell.published.borrow_mut();
        published.retain(|(host, _)| *host != of.host);
        published.push((of.host, status));
    }
    // A wait with no witness whose fencer already held a device returns it with `Exit::Fault` before any period, the
    // production refusal of a waiting phase that holds a device; the caller lists that exit.
    let refused =
        early && waiting && matches!(&stood, Err(ended) if matches!(ended.exit, Exit::Fault(_)));
    if !refused {
        assert_eq!(
            early_call.get(),
            None,
            "the first device call follows its own acknowledged takeover write"
        );
    }
    let control = connected.into_inner();
    match stood {
        Ok(tenure) => Stood::Tenure(tenure, control.expect("a takeover's device"), now),
        Err(ended) => {
            let host::recover::Ended {
                exit,
                device,
                refusal,
                ..
            } = *ended;
            if let host::fencer::Release::Outstanding(table) = device {
                let control = control.as_ref().expect("a connected device");
                stop_kept(table, control, cell, kept);
            }
            // The production entry contains a takeover's unwind and ends `Rerun(Unwound)`. The period fails here,
            // outside that boundary.
            assert_ne!(
                exit,
                Exit::Rerun(host::Rerun::Unwound),
                "the takeover unwound"
            );
            Stood::Ended(exit, refusal)
        }
    }
}

/// A bring-up in progress in a host scenario: the tenure `tenure` of cell `at` rising since round `since` from the
/// source it carries (`Fleet::opened`), whose client session the fleet opens once the bring-up reads `Live`
/// (`opened`), and what the host loop does once the session is active (`then`). A rise whose cell no longer holds
/// its tenure ends with no recovery.
pub(super) struct Rise {
    pub(super) at: usize,
    pub(super) tenure: Tenure,
    /// The member whose process started the rise: the cell's holder when the rise was queued.
    pub(super) member: usize,
    /// The round the rise's present phase started: its bring-up, then its client session.
    pub(super) since: u64,
    pub(super) opened: bool,
    /// The round after the turn in which the bootstrap first read ended ([`Fleet::note_rises`]).
    pub(super) booted_at: Option<u64>,
    /// The round after the turn in which the opened session first read active ([`Fleet::note_rises`]).
    pub(super) active_at: Option<u64>,
    pub(super) then: Then,
}

/// What the host loop does once a rise's client session is active, or once the rise ended with no tenure.
#[derive(Debug, Clone, Copy)]
pub(super) enum Then {
    /// `member`'s takeover of a shard lost at round `lost_at`; `lineage` when the next incarnation after its refused
    /// takeover restarted through the lineage arm.
    TakeOver {
        member: usize,
        lost_at: u64,
        lineage: bool,
    },
    /// `member`'s restart, whose recovery counts its rounds from `lost_at` and arms the loss plants when
    /// `after_loss`; `lineage` when it restarted through the lineage arm, `from` the record's attempt count read just
    /// before it, and `returned` when it is a returning host's restart.
    Restart {
        member: usize,
        lost_at: u64,
        after_loss: bool,
        lineage: bool,
        from: u32,
        returned: bool,
    },
    /// The owner's fresh activation on a replacement volume, after the loss at round `lost_at`.
    Fresh { lost_at: u64 },
}

impl Fleet<'_> {
    /// Emits the `Fenced` step of the tenure that `member`'s takeover of cell `at` acquired, at the shard record's
    /// generation and attempt count once its compare-and-swap committed and its preempt returned. Every turn the
    /// fleet runs after it, the deposed tenure's included, comes after the successor's fence in the volume's steps,
    /// and [`Fleet::rise`] starts that tenure without a second `Fenced` step. Each call finds no fence pending on the
    /// cell: `rise` takes the one the takeover before it left, whatever the bring-up's result.
    pub(super) fn fence_committed(&mut self, at: usize, member: usize) {
        let record = self.record_now(at);
        assert_eq!(
            record.owner, self.topology.members[member].host,
            "the committed takeover's record names its host"
        );
        let tenure = tenure_at(Target::of(&record));
        let cell = &mut self.cells[at];
        cell.world.fence_tenure(tenure);
        assert_eq!(
            cell.fenced.replace(tenure),
            None,
            "one pending takeover fence at a time"
        );
    }

    /// Starts the tenure `recover` returned through `host::serve::start_up` and puts it into `live[at]` with its
    /// bring-up rising. A takeover's [`Fleet::fence_committed`] already emitted the tenure's `Fenced` step, and `rise`
    /// asserts that the started tenure is that one; on every other path `rise` emits the step itself. Returns the
    /// tenure, or `None` when the bring-up ended before the owner's first poll, which is the cell's blocker. A
    /// bring-up refused there reaches no `host::incarnation::settle`: the arm notes the exit for the process's
    /// supervisor ([`Fleet::note_exit`]) and drops the value, a stated limit of the fleet. The one refusal that
    /// the fleet's cases and scenarios reach is a tenure whose record handle a plant withholds
    /// ([`Plant::RenewalWithheld`](super::Plant)): it ends `Held` with the bare driver in custody, as a facade
    /// already issued, a refused attach shape and a refused attach end a fault. For that refusal the
    /// product's settlement keeps the checkpoint with no store request and returns the driver as it came, so the
    /// settled refusal would read the same in every history. The limit leaves unshown what the product does
    /// behind a setup fault, which none of them reaches: the final status `host::serve::bring_up` hands over
    /// ahead of the settlement, which this arm does not build, and the drain of a volume or the teardown of an
    /// owner that a refused registration, owner start, start of the body checks or coverage install leaves in
    /// custody. A scenario that reaches a setup fault brings that status and that release with it.
    ///
    /// # Panics
    ///
    /// On a thread whose inline-recovery flag is unset, before the bring-up starts: the store lane it starts on such
    /// a thread runs its jobs on a thread of its own, as the recovery pool of the incarnation before it did. Every
    /// caller that brings an owner up ends here, `Fleet::recover`'s restart, `Fleet::restart_by`, a fresh activation
    /// and a host's takeover, so a test that boots or restarts an owner outside `play_within` binds `Inline` first.
    pub(super) fn rise<'w>(
        &mut self,
        live: &mut Live<'w>,
        (grounds, pools): (&'w Grounds, &'w Pools<'w>),
        (at, own): (usize, Pair),
        (tenure, control, now): (
            host::Tenure<'w, TestPlatform, Reserving>,
            SimControl,
            Rc<Slot<u64>>,
        ),
    ) -> Option<Tenure> {
        assert!(
            crate::storage::INLINE_RECOVERY.with(std::cell::Cell::get),
            "a fleet's owner rises under inline recovery"
        );
        let gate = HostGate::qualified();
        let (client_end, owner_end, net) = network(64, 8400, 21, [Faults::default(); 2]);
        let clock = match self.clock_clear == Some(at) && tenure.warm().is_some() {
            true => crate::storage::portable::scripted::ScriptedClock::untrusted(),
            false => {
                use crate::storage::portable::scripted::{ScriptedClock, TEST_EARLIEST};
                let (clock, readings) = ScriptedClock::with_script();
                let earliest = TEST_EARLIEST + self.clock_ahead_ns;
                readings.trusted(earliest, earliest + 2_000_000);
                clock
            }
        };
        let attachment = host::Attachment {
            storage: &grounds.storage,
            clock,
            depth: DEPTH,
            grant: crate::storage::HostGrant::UNSTATED,
            tick: TICK,
        };
        let entries = entries();
        let endpoint = host::Endpoint {
            config: composed_owner(),
            keys: Keys {
                principals: &PRINCIPALS[..1],
                entries: &entries[..1],
                epoch: 1,
                put: &[],
            },
            transport: Mux::new(vec![owner_end]),
            receive: &pools.receive,
            body_check_cpus: Vec::new(),
        };
        let mut budget = EngineBudget::new(1 << 26);
        let cell = &mut self.cells[at];
        let restores = tenure.warm().map(crate::storage::WarmSource::named);
        let journal = tenure.named().map(|read| {
            let record = read.value();
            (record.cut, record.ancestry)
        });
        // The owner's boot nonce is the one of the count this tenure takes once it has started.
        let nonce = super::super::boot_nonce(cell.world.served + 1, 1);
        let mut renewal = (cell.reach != Reach::Shared).then(|| {
            let client = crate::storage::store_tests::client(&self.store);
            host::Renewal::new(Box::leak(Box::new(client)))
        });
        if self.config.planted_at(super::Plant::RenewalWithheld, at) {
            self.planted |= renewal.take().is_some();
        }
        let started = host::serve::start_up_with_nonce(
            &gate,
            tenure,
            attachment,
            endpoint,
            (&mut budget, renewal.as_mut()),
            nonce,
        );
        cell.blocked = false;
        let fenced = cell.fenced.take();
        let owner = match started {
            Ok(owner) => owner,
            Err(unbrought) => {
                let holder = cell.holder;
                cell.refuse(format!("{:?}", unbrought.exit), false);
                self.note_exit(holder, at, &unbrought.exit);
                return None;
            }
        };
        let target = owner.tenure().target();
        let tenure = tenure_at(target);
        match fenced {
            Some(fenced) => assert_eq!(fenced, tenure, "the committed takeover's tenure starts"),
            None => cell.world.fence_tenure(tenure),
        }
        let host = self.topology.members[cell.holder].host;
        self.activations
            .push((at, tenure, host, super::BringUp::Rising));
        cell.world.served += 1;
        let registry = Rc::clone(&cell.world.reservation);
        let mut serving = Serving::started(
            &cell.world,
            (grounds, pools),
            (owner, control, registry, own),
            (tenure, now, self.round),
            (client_end, net),
        );
        serving.rising = Some(target);
        serving.renewal = renewal;
        serving.restores = restores;
        serving.journal = journal.unwrap_or_default();
        live[at] = Some(serving);
        Some(tenure)
    }

    /// Joins `tenure`'s bring-up on cell `at`, which [`Fleet::rise`] started, to the bring-ups in progress; `None`
    /// runs `then` at once with no tenure, as a bring-up that ended before its first poll. An incarnation the
    /// caller logged for this bring-up ([`Fleet::restart_rising`]) takes the bring-up's tenure for its key.
    pub(super) fn queue_rise(
        &mut self,
        live: &mut Live<'_>,
        at: usize,
        tenure: Option<Tenure>,
        then: Then,
    ) -> Result<(), Stopped> {
        self.restart_queued(at, tenure);
        let Some(tenure) = tenure else {
            return self.risen(live, at, None, then, self.round);
        };
        let member = self.cells[at].holder;
        // Two takeover loads of one host: a restart's load lends no overlap.
        let beside = matches!(then, Then::TakeOver { .. }) && self.loads_beside(at);
        self.log.overlapped += u32::from(beside);
        self.rises.push(Rise {
            at,
            tenure,
            member,
            since: self.round,
            opened: false,
            booted_at: None,
            active_at: None,
            then,
        });
        Ok(())
    }

    /// Stamps each rise whose present phase has ended with the present round, once: a bootstrap that left its
    /// initializing states, and an opened client session that reads active. `Fleet::turn` calls it after each
    /// round, so a phase that ends while the host loop sweeps another recovery keeps the round it ended in.
    pub(super) fn note_rises(&mut self, live: &Live<'_>) {
        for rise in &mut self.rises {
            let held = live[rise.at].as_ref();
            let Some(serving) = held.filter(|serving| serving.tenure == rise.tenure) else {
                continue;
            };
            if !rise.opened {
                let booted = serving.rising.is_none() && !serving.owner.readiness().initializing();
                if booted && rise.booted_at.is_none() {
                    rise.booted_at = Some(self.round);
                }
            } else if rise.active_at.is_none()
                && serving.client.state() == crate::net::client::SessionState::Active
            {
                rise.active_at = Some(self.round);
            }
        }
    }

    /// The cells of the listed takeover rises, in the order the loads started: a load in progress, and one that
    /// ended and has yet to run its `then`.
    pub(super) fn takeover_loads(&self) -> impl Iterator<Item = usize> + '_ {
        (self.rises.iter())
            .filter(|rise| matches!(rise.then, Then::TakeOver { .. }))
            .map(|rise| rise.at)
    }

    /// Whether the member that holds cell `at` has a takeover load in progress at another cell: a listed takeover
    /// rise that member started, whose client session has not read active after a round (`Rise::active_at`) and
    /// whose cell still names the member holder. A load whose session is active waits only for the host loop's
    /// look, and a load of a cell another member has since taken is that member's no longer.
    pub(super) fn loads_beside(&self, at: usize) -> bool {
        let member = self.cells[at].holder;
        self.rises.iter().any(|rise| {
            matches!(rise.then, Then::TakeOver { .. })
                && rise.active_at.is_none()
                && self.cells[rise.at].holder == rise.member
                && rise.member == member
                && rise.at != at
        })
    }

    /// Whether a bring-up of cell `at` is in progress.
    pub(super) fn rising_at(&self, at: usize) -> bool {
        self.rises.iter().any(|rise| rise.at == at)
    }

    /// Advances each bring-up in progress, in the order they started: one whose bootstrap left its initializing
    /// states activates its load and opens its client session (`Fleet::opened`), and one whose session is active, or
    /// that ended short, runs its `then`. A rise whose cell no longer holds its tenure (a crash or a takeover dropped
    /// it) runs its `then` with no tenure. A `then` that swept its recovery ran fleet turns, in which a rise ahead in
    /// the list may have ended its phase, so the pass starts again from the first rise after each sweep: it returns
    /// once it has looked at every listed rise with no fleet turn in between.
    ///
    /// # Errors
    ///
    /// `Stopped::Stalled` naming the shard and the phase when a phase is still pending `Fleet::wait` rounds after it
    /// started, or ended later than that, the bound of a synchronous bring-up (`Fleet::turns_while`); a phase is
    /// judged by the round it ended in, however late this look. Also whatever a `then`'s sweep stops with.
    pub(super) fn step_rises(&mut self, live: &mut Live<'_>) -> Result<(), Stopped> {
        let mut index = 0;
        while index < self.rises.len() {
            let Rise {
                at,
                tenure,
                since,
                opened,
                booted_at,
                active_at,
                then,
                ..
            } = self.rises[index];
            let wait = u64::from(self.wait);
            let late = self.round - since >= wait;
            let cell = &self.cells[at];
            let record = cell.record_read();
            let (ended, marked) = (
                cell.fenced_tenure(tenure, &record),
                cell.marked_tenure(tenure, &record),
            );
            let here = live[at].as_ref().filter(|serving| serving.tenure == tenure);
            let rising = here.is_some_and(rises_on);
            let risen = here
                .is_some_and(|serving| matches!(serving.risen, Some(host::serve::Rising::Live)));
            let fenced = ended && (marked || late || !rising);
            let Some(serving) = here.filter(|_| !fenced) else {
                if fenced {
                    let opens = risen && !rising && !marked && !opened;
                    if !opens || self.opened(live, at) {
                        self.brought_up(at, tenure, super::BringUp::Fenced);
                        self.cells[at].look(tenure);
                    }
                }
                self.rises.remove(index);
                self.restart_risen(at, tenure, false);
                self.risen(live, at, None, then, self.round)?;
                continue;
            };
            if !opened {
                if rises_on(serving) {
                    if late {
                        return Err(self.stalled(Some(at), "the bootstrap"));
                    }
                    index += 1;
                    continue;
                }
                if booted_at.unwrap_or(self.round) - since > wait {
                    return Err(self.stalled(Some(at), "the bootstrap"));
                }
                if !self.opened(live, at) {
                    self.rises.remove(index);
                    self.restart_risen(at, tenure, false);
                    self.risen(live, at, None, then, self.round)?;
                    continue;
                }
                (self.rises[index].opened, self.rises[index].since) = (true, self.round);
                index += 1;
                continue;
            }
            if serving.client.state() != crate::net::client::SessionState::Active {
                if late {
                    return Err(self.stalled(Some(at), "the client session"));
                }
                index += 1;
                continue;
            }
            // The recovery ends in the round its session became active, which a sweep ahead of it leaves behind.
            let active = active_at.unwrap_or(self.round);
            if active - since > wait {
                return Err(self.stalled(Some(at), "the client session"));
            }
            self.rises.remove(index);
            self.restart_risen(at, tenure, true);
            self.risen(live, at, Some(tenure), then, active)?;
            // The sweep ran fleet turns, so a rise ahead of this one may have ended its phase.
            index = 0;
        }
        Ok(())
    }

    /// What the host loop does once cell `at`'s bring-up ended: with the tenure whose session opened, its recovery's
    /// sweep and accounting, the recovery's rounds ending at `active`, the round its session became active; with
    /// none, the hosts' reread of the record alone. The zone's hosts reread the record once the bring-up ended. The
    /// first tenure whose session opens on a replacement volume counts the replacement's cold start
    /// (`VolumeLog::cold`), ahead of its sweep.
    fn risen(
        &mut self,
        live: &mut Live<'_>,
        at: usize,
        tenure: Option<Tenure>,
        then: Then,
        active: u64,
    ) -> Result<(), Stopped> {
        self.reread_hosts(at);
        let Some(tenure) = tenure else {
            return Ok(());
        };
        // The first tenure that serves a replacement volume is its cold start, counted once a replacement: the
        // fresh activation's tenure, or, where a crash dropped that tenure before it served, the restart's or the
        // takeover's that followed. The replacement's record names no checkpoint until a tenure of it publishes
        // one, so that first tenure carries no warm source and attached cold.
        let cold = std::mem::take(&mut self.cells[at].cold_start_due);
        if cold {
            self.volumes.cold.push(self.cells[at].placement.shard.get());
        }
        // The member of a returning host's restart and the attempts its restart read, for the return's accounting.
        let returned = match then {
            Then::TakeOver {
                member,
                lost_at,
                lineage,
            } => {
                if self.config.planted_at(super::Plant::TwinStart, at) {
                    let attempts = u32::try_from(tenure.a / 2 - 1).expect("an attempt count");
                    let session = crate::storage::session_at(tenure.g, attempts);
                    assert_eq!(super::tenure_of(session.get()), tenure);
                    let _twin = crate::storage::ServingAuthority::fixture_under(session);
                    let owner = self.cells[at].placement.owner;
                    let other = (0..self.topology.members.len())
                        .find(|&other| other != member && other != owner)
                        .expect("a third host");
                    let other = self.topology.members[other].host;
                    self.activations
                        .push((at, tenure, other, super::BringUp::Rising));
                    self.log.twin_started += 1;
                    self.planted = true;
                }
                // A member that serves holds nothing: a hold of its own that stood through its takeover ends
                // here with its device hold, as a restart's does.
                self.cells[at].device_holds.remove(&member);
                if lineage {
                    let shard = self.cells[at].placement.shard.get();
                    let host = self.topology.members[member].host.get();
                    let round = self.round - self.host_start;
                    self.volumes.arm.push((shard, host, round));
                }
                self.unhold(at);
                let rounds = active - lost_at;
                self.recovered(live, at, tenure, rounds, (true, true))?;
                None
            }
            Then::Restart {
                member,
                lost_at,
                after_loss,
                lineage,
                from,
                returned,
            } => {
                // The guard reads the owner's present state, as `failover::zone_loop::plan` does: a member that
                // serves holds at no device step.
                self.cells[at].device_holds.remove(&member);
                let shard = self.cells[at].placement.shard.get();
                let host = self.topology.members[member].host.get();
                if lineage {
                    let round = self.round - self.host_start;
                    self.volumes.arm.push((shard, host, round));
                }
                self.unhold(at);
                let rounds = active - lost_at;
                self.recovered(live, at, tenure, rounds, (after_loss, after_loss))?;
                returned.then_some((member, from))
            }
            Then::Fresh { lost_at } => {
                self.unhold(at);
                self.recovered(live, at, tenure, active - lost_at, (true, true))?;
                None
            }
        };
        if cold && self.cells[at].reach != Reach::Shared {
            self.refill(live, at)?;
        }
        // A tenure that serves over a volume that is up closes the cell's stall window, whichever of a restart, a
        // takeover or a first activation brought it up: the host loop runs a queued takeover ahead of the restart a
        // cleared stall queued, and that restart then finds its owner serving and runs nothing.
        if self.cells[at].device == super::volumes::Device::Up {
            self.close_stall(self.cells[at].placement.shard);
            self.close_fault(self.cells[at].placement.shard);
        }
        if let Some((member, from)) = returned {
            self.restart_served(live, at, member, (tenure, from));
        }
        Ok(())
    }
}

fn rises_on(serving: &super::Serving<'_>) -> bool {
    let short = matches!(serving.risen, Some(host::serve::Rising::Short(_)));
    serving.rising.is_some() || (serving.owner.readiness().initializing() && !short)
}

/// One extended Report issued as `pair` through a fencer over the host's device double on `cell`, on the arena and
/// clock of `grounds`. The fencer's table ends with no command before the call returns or unwinds: a Report the
/// device did not complete stays with the table, which ends through the proven stop ahead of the assertion.
///
/// # Panics
///
/// The call panics when the Report did not complete, as on a volume that is stalled or lost.
pub(super) fn report_as(cell: &Cell, pair: Pair, grounds: &Grounds) {
    use crate::failover::restart::Device;
    let (disk, control) = device(cell, pair);
    let released = Released(&grounds.fencer);
    grounds.fencer.drive(&control);
    let gate = HostGate::qualified();
    let mut fencer = host::fencer::Fencer::new(
        &gate,
        move || Ok((disk, pair)),
        limits(),
        &grounds.buffers,
        &grounds.fencer,
    );
    let reported = fencer.start().is_ok() && fencer.ready().is_ok() && fencer.report().is_ok();
    drop(released);
    if let host::fencer::Release::Outstanding(table) = fencer.release() {
        stop_table(table, &control);
    }
    assert!(reported, "the device double completes a Report");
}

/// [`report_as`] on the arena and clock the standby waits' view periods take.
pub(super) fn report_in_wait(cell: &Cell, pair: Pair) {
    WAITS.with(|grounds| report_as(cell, pair, grounds));
}

/// Resets `control`'s device and drains `table`, which then holds no command.
fn stop_table(mut table: crate::storage::CommandTable<'_, Reserving>, control: &SimControl) {
    use crate::storage::{QuiesceProgress, Quiesced};
    control.set_quiesce(crate::storage::device::sim::QuiesceMode::Reset);
    let mut out = Vec::with_capacity(8);
    let stopped = table.quiesce(&mut out);
    assert_eq!(stopped, QuiesceProgress::Quiesced(Quiesced::DeviceStopped));
    assert!(
        table.release_idle().is_ok(),
        "a stopped table holds no command"
    );
}

pub(super) fn tenure_at(target: Target) -> Tenure {
    Tenure {
        g: target.generation.get(),
        a: u64::from(target.attempts) * 2,
    }
}

/// Whether a role read that returned `volume` and `shard` names `host` standby, by the rule of `host::survey`: the
/// volume is the shard's active volume, and the shard record names another owner and `host` standby. A volume in
/// another state, or one that contradicts the shard record, makes the role retired or unnamed.
fn reads_standby(host: Host, volume: &VolumeRecord, shard: &ShardRecord) -> bool {
    let active = crate::failover::flip::volume_state(shard, volume) == Ok(VolumeState::Active);
    active && shard.owner != host && shard.standby == Some(host)
}

/// The first value a read of each key returned, by key.
pub(super) type Returned =
    std::collections::BTreeMap<crate::storage::store::Key, crate::storage::store::Item>;

/// The store version the last acknowledged `Committed` reply to a write of each key carried, by key.
pub(super) type Written =
    std::collections::BTreeMap<crate::storage::store::Key, crate::storage::store::Version>;

/// Whether a device call that met `met`, the shard record's owner and standby (`None` for no decodable record of the
/// shard), follows the committed takeover of `host`: the record names `host` owner with no standby, and `own`, the
/// takeover period's last write of the shard record had an acknowledged `Committed` reply. A takeover write whose
/// reply was unknown leaves the record naming `host` when it committed, and no device call may follow it. `own`
/// reads the store's reply alone: a `Committed` reply that the client then refuses, at its watermark log, reads as
/// acknowledged here, and the client's own refusal ends the takeover before any device call.
pub(super) fn follows(met: Option<(Host, Option<Host>)>, host: Host, own: bool) -> bool {
    met == Some((host, None)) && own
}

/// The shard-record writes a takeover period's store client made, each with whether its reply was an acknowledged
/// `Committed` and the record its value decodes as, in order.
#[derive(Default)]
pub(crate) struct Acked(RefCell<Vec<(crate::net::ownership::Shard, bool, Option<ShardRecord>)>>);

impl Acked {
    /// The shard-record writes the period issued, whatever their replies.
    pub(super) fn writes(&self) -> usize {
        self.0.borrow().len()
    }

    /// Whether the last write of `shard`'s record had an acknowledged `Committed` reply.
    pub(super) fn last_acknowledged(&self, shard: crate::net::ownership::Shard) -> bool {
        let writes = self.0.borrow();
        let last = writes.iter().rev().find(|(of, ..)| *of == shard);
        last.is_some_and(|(_, acknowledged, _)| *acknowledged)
    }

    /// The record the period's last write of `shard`'s record carried, with whether its reply was an acknowledged
    /// `Committed`: `None` for a period that issued no such write, and for a last write whose value decodes as no
    /// shard record.
    pub(super) fn last_written(
        &self,
        shard: crate::net::ownership::Shard,
    ) -> Option<(ShardRecord, bool)> {
        let writes = self.0.borrow();
        let last = writes.iter().rev().find(|(of, ..)| *of == shard)?;
        last.2.map(|record| (record, last.1))
    }
}

/// A store that logs each shard-record write's reply into an [`Acked`] log, which a takeover period's client makes
/// its compare-and-swap through.
pub(crate) struct AckLogged<'a, S> {
    pub(crate) inner: S,
    pub(crate) log: &'a Acked,
}

impl<S: Store> Store for AckLogged<'_, S> {
    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        let outcome = self.inner.write(key, write);
        if let crate::storage::store::Key::Shard(shard) = key {
            let committed = matches!(outcome, crate::storage::store::Outcome::Committed(_));
            let (crate::storage::store::Write::Create(value)
            | crate::storage::store::Write::Exact { value, .. }) = write;
            let record = ShardRecord::decode(value).ok();
            self.log.0.borrow_mut().push((*shard, committed, record));
        }
        outcome
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// A store that keeps the first value a read of each key returned. A standby wait's client reads through it above
/// the fault layer, so it holds the replies that client received, and a period's role read is its first read of each
/// record: a later read of the same key in the period, such as `enroll_standby`'s, leaves the kept value as it is.
/// It also keeps the store version of each key's last write that the store acknowledged as committed, as that reply
/// carried it.
pub(crate) struct Returning<S> {
    pub(crate) inner: S,
    pub(crate) returned: Rc<RefCell<Returned>>,
    pub(crate) written: Rc<RefCell<Written>>,
}

impl<S: Store> Store for Returning<S> {
    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        let read = self.inner.read(key);
        if let Ok(Some(item)) = &read {
            let mut returned = self.returned.borrow_mut();
            returned.entry(*key).or_insert_with(|| item.clone());
        }
        read
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        let outcome = self.inner.write(key, write);
        if let crate::storage::store::Outcome::Committed(version) = outcome {
            self.written.borrow_mut().insert(*key, version);
        }
        outcome
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// A standby period's store. The first read of `fence`'s shard record that returns an item consumes `fence`; where the
/// item decodes to a record of `fence`'s target, `fence_ahead` runs over the shared store before the read returns, and
/// `commits` counts the volume-record commits `fence_ahead` makes.
pub(crate) struct Fencing<S> {
    pub(crate) inner: S,
    pub(crate) fence: Option<(
        crate::storage::store::sim::Shared,
        crate::net::ownership::Shard,
        Host,
        Target,
    )>,
    pub(crate) commits: Rc<Slot<usize>>,
}

impl<S: Store> Store for Fencing<S> {
    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        use crate::storage::store::Key;
        let read = self.inner.read(key);
        let due = self
            .fence
            .as_ref()
            .filter(|fence| *key == Key::Shard(fence.1));
        if let (Ok(Some(item)), Some((store, shard, standby, target))) = (&read, due) {
            let record = ShardRecord::decode(&item.value);
            if record.is_ok_and(|record| Target::of(&record) == *target) {
                let volumes = || {
                    let store = store.0.borrow();
                    let keys = store.keys().filter(|key| matches!(key, Key::Volume(_)));
                    keys.map(|key| store.commit_count(key)).sum::<usize>()
                };
                let before = volumes();
                super::super::fence_ahead(store, *shard, *standby);
                self.commits.set(self.commits.get() + volumes() - before);
            }
            self.fence = None;
        }
        read
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// A store that lists the key of each read whose returned value fails the rule `Client::fetch` applies to a volume
/// record, a shard record or a coverage page: `Tracked::decoded`, the record's own decode, and then `Tracked::names`,
/// whether the decoded record names the key it was read under. A read of a census or receipt key that returns a value
/// is listed, since the layer holds no decode for it.
pub(crate) struct Decoding<S> {
    pub(crate) inner: S,
    pub(crate) failed: Rc<RefCell<Vec<crate::storage::store::Key>>>,
}

impl<S: Store> Store for Decoding<S> {
    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        use crate::failover::records::CoveragePage;
        use crate::storage::store::{Item, Key, Tracked};
        /// Whether `item` decodes as an `R` that names `key`.
        fn names<R: Tracked>(key: &Key, item: &Item) -> bool {
            R::decoded(item.value.clone()).is_ok_and(|record| record.names(key))
        }
        let read = self.inner.read(key);
        if let Ok(Some(item)) = &read {
            let named = match key {
                Key::Volume(_) => names::<VolumeRecord>(key, item),
                Key::Shard(_) => names::<ShardRecord>(key, item),
                Key::Page(..) => names::<CoveragePage>(key, item),
                Key::Standbys(_) | Key::Replacement(_) => false,
            };
            if !named {
                self.failed.borrow_mut().push(*key);
            }
        }
        read
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// The check `refusal`'s class names, as a held restart's status reads it.
pub(super) fn check_of(refusal: RecoveryRefusal) -> Option<RecoveryCheck> {
    super::volumes::Held::of_restart(Some(refusal))
        .status()
        .recovery(0)
        .check
}

/// The blocker an incarnation that ended with `exit` reports: the check its sequence's refusal class names, and the
/// exit when no sequence refused.
pub(super) fn blocker(exit: &Exit, refusal: Option<RecoveryRefusal>) -> String {
    match refusal.and_then(check_of) {
        Some(check) => format!("{check:?}"),
        None => format!("{exit:?}"),
    }
}

/// `WaitCounts` holds the reads and the writes of one view period of a standby wait, by key.
#[derive(Default)]
pub(crate) struct WaitCounts {
    pub(crate) keys: super::DutyCounts,
    /// The first value the period's client received from a read of each key ([`Returning`]).
    pub(crate) returned: Rc<RefCell<Returned>>,
}

impl WaitCounts {
    /// The period's reads and writes over every key.
    fn tally(&self) -> (u64, u64) {
        let counts = self.keys.borrow();
        counts
            .values()
            .fold((0, 0), |(reads, writes), (read, written)| {
                (reads + read, writes + written)
            })
    }

    /// The period's requests on `key`.
    pub(crate) fn on(&self, key: &crate::storage::store::Key) -> u64 {
        let counts = self.keys.borrow();
        counts.get(key).map_or(0, |(reads, writes)| reads + writes)
    }
}

/// The kind of a standby process's view period, which names the exits the fleet models for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wait {
    /// A period of a named standby's wait with no witness (`Fleet::standby_waits`).
    Idle,
    /// A period with a nomination's witness (`Fleet::take_over`).
    Nominated,
    /// A period of an attached host the volume record does not enroll (`Fleet::unnamed_waits`).
    Unnamed,
}

impl Wait {
    /// Whether the fleet models `exit` of a period of this kind: `Stopped`, and the role read's `Rerun(RoleChanged)`
    /// and `Rerun(Records)`, each of whose next incarnation the host loop runs; for a period with a witness also its
    /// takeover's `Rerun(Takeover)` and `Held`; for an idle period also `Fault`, which the waiting-phase rule fails
    /// by name (`hosts::WAIT_DEVICE`). A modeled exit may still fail its run: an idle period's rerun exit does
    /// unless a handoff scripts it (`hosts::unscripted_wait`).
    pub(super) fn models(self, exit: &Exit) -> bool {
        use crate::host::Rerun;
        let read = matches!(
            exit,
            Exit::Stopped | Exit::Rerun(Rerun::RoleChanged | Rerun::RoleUnsettled | Rerun::Records)
        );
        read || match self {
            Self::Idle => matches!(exit, Exit::Fault(_)),
            Self::Nominated => matches!(exit, Exit::Rerun(Rerun::Takeover) | Exit::Held { .. }),
            Self::Unnamed => false,
        }
    }
}

/// One view period of a shard's standby wait with no witness that ended other than `Exit::Stopped`
/// (`Fleet::standby_waits`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WaitExit {
    /// The round since the hosts started.
    pub(crate) round: u64,
    /// The host of the waiting process.
    pub(crate) host: u64,
    pub(crate) exit: Exit,
}

impl Cell {
    /// Lists `exit` of a standby period of kind `wait` in `Cell::unmodeled_waits` when the fleet does not model it.
    /// The list only grows: a later period, a nomination that acquires the shard included, removes nothing.
    pub(super) fn note_wait_exit(&mut self, wait: Wait, exit: &Exit) {
        if !wait.models(exit) {
            self.unmodeled_waits.push(format!("{wait:?} {exit:?}"));
        }
    }

    /// Whether `member`'s process waits on the cell, as its standby or as the target of a planned handoff beside it.
    fn waits_for(&self, member: usize) -> bool {
        let waits = [self.waiting, self.target_waits].into_iter().flatten();
        waits.into_iter().any(|(of, ..)| of == member)
    }
}

thread_local! {
    /// The arena and fencer clock a standby's view period with no witness takes: such a period starts no takeover
    /// and nothing attaches over them. Its fencer connects only under `Plant::WaitDevice`, which starts the device
    /// over these grounds before each period of the planted wait. Each thread builds its own at its first period and
    /// drops it when the thread ends, so a period's result leaves the borrow as an owned exit.
    static WAITS: Grounds = Grounds::over(crate::storage::warm_sim::storage(1));

    static AHEAD: RefCell<Option<Ahead>> = const { RefCell::new(None) };
}

/// `Ahead` tracks standby view periods for one cell before the zone double lists the waiting hosts' instances.
#[derive(Debug, Default)]
pub(super) struct Ahead {
    cell: usize,
    /// At each wait tick, `unattached` records live hosts whose bound instance is missing from the zone double's
    /// attachment list for the cell's volume.
    unattached: Vec<Host>,
    enrolled: Vec<(u64, u64, bool)>,
    withheld: Vec<(u64, u64)>,
    unread: bool,
}

pub(super) struct AheadRun;

impl Ahead {
    pub(super) fn run(cell: usize) -> AheadRun {
        let ahead = Ahead {
            cell,
            ..Self::default()
        };
        AHEAD.with(|run| *run.borrow_mut() = Some(ahead));
        AheadRun
    }

    pub(super) fn unread(cell: usize) -> AheadRun {
        let run = Self::run(cell);
        AHEAD.with(|ahead| ahead.borrow_mut().as_mut().expect("the run").unread = true);
        run
    }

    pub(super) fn enrolled() -> Vec<(u64, u64, bool)> {
        AHEAD
            .with(|run| run.borrow().as_ref().map(|ahead| ahead.enrolled.clone()))
            .unwrap_or_default()
    }

    pub(super) fn withheld() -> Vec<(u64, u64)> {
        AHEAD
            .with(|run| run.borrow().as_ref().map(|ahead| ahead.withheld.clone()))
            .unwrap_or_default()
    }
}

impl Drop for AheadRun {
    fn drop(&mut self) {
        AHEAD.with(|run| *run.borrow_mut() = None);
    }
}

pub(super) fn refuse_armed(entry: &str) {
    let armed = AHEAD.with(|run| run.borrow().is_some());
    assert!(
        !armed,
        "a wait-ahead run is armed, and {entry} stands for a run under no case"
    );
}

fn unattached(cell: &Cell, host: Host) -> bool {
    let at = cell.placement.shard.get() as usize - 1;
    AHEAD.with(|run| {
        let run = run.borrow();
        run.as_ref()
            .is_some_and(|ahead| ahead.cell == at && ahead.unattached.contains(&host))
    })
}

fn sees(cell: &Cell, host: Host) -> bool {
    let unread = AHEAD.with(|run| run.borrow().as_ref().is_some_and(|ahead| ahead.unread));
    unread || !unattached(cell, host)
}

impl Fleet<'_> {
    pub(super) fn takeover_plane(&self, at: usize, member: usize) -> TakeoverPlane {
        let zoned = self
            .zones
            .iter()
            .any(|double| double.zone == self.zone_of(at));
        TakeoverPlane {
            listings: self.listings.clone(),
            holder: self.config.scenario.hosted().then_some(member as u32),
            fenced: (!zoned).then(|| self.store.clone()),
        }
    }

    pub(super) fn retry_at_mark(
        &self,
        at: usize,
        member: usize,
    ) -> Option<crate::failover::detect::host::Revalidated> {
        let record = self.record_now(at);
        let host = self.topology.members[member].host;
        if record.standby != Some(host) || crate::host::recover::NO_RETRY.with(std::cell::Cell::get)
        {
            return None;
        }
        let store = self.store.0.borrow();
        let volume = store.current(&crate::storage::store::Key::Volume(record.active));
        let volume = volume.and_then(|item| VolumeRecord::decode(&item.value).ok())?;
        volume.enrolled(host)?;
        volume.deposed(record.owner)?;
        Some(crate::failover::detect::host::Revalidated {
            shard: record.shard,
            target: Target::of(&record),
            until_us: 0,
        })
    }

    /// One view period of every standby wait: each running host the shard record names standby of a shard it does
    /// not hold, and whose nomination queue holds no witness for the shard's active volume, runs `host::stand_by`
    /// for one period with no witness, over its own store client, whose requests the
    /// client counts by key for that period ([`WaitCounts`]). `Cell::excuse` adds the period's requests on the
    /// shard's records to `Cell::waited`, by key. Each
    /// period's reads and writes join the shard's wait tally (`Cell::waits`), and a period that ended other than
    /// `Exit::Stopped` is listed with its round and its host (`Cell::wait_exits`), where the host scenario's outcome
    /// judges a rerun exit (`hosts::unscripted_wait`), and ends its process: the supervisor reads that child's
    /// end, once and under the exit's label, where the host next runs the process, at the wait's next period
    /// or at the rerun the period queued ([`Fleet::note_waited`]), under a start of its own, and a period that
    /// ended `Stopped` keeps its child. A process that ended at a rerun exit and whose next incarnation is
    /// queued runs no period here until that incarnation's turn ([`Fleet::awaits_rerun`]). The untouched-shard rule
    /// bounds every period at two reads and
    /// no write. Under [`super::Plant::StandbyExtraRead`] the standby of the shard the index names reads a shard
    /// record once more in each period: its own, or the one the index also names. A waiting process whose host the record names owner while another
    /// member holds the cell, the target of a planned handoff, keeps its period too: that period reads the restart
    /// role and ends `Rerun(RoleChanged)`, the host log lists the role change, and the process's next incarnation is
    /// queued ([`Fleet::queue_rerun`]), as it is after a period that ended `Rerun(Records)` under such a record. When
    /// the record also names a running standby, the tick runs that standby's period and then the target's, each a
    /// process of its own host. A parked process runs no
    /// period here: it is one process, its park's view periods read its role ([`Fleet::park_periods`]), and the role
    /// read of its next incarnation, which the park's end queues, starts its wait.
    pub(super) fn standby_waits(&mut self) {
        for at in 0..self.cells.len() {
            let record = self.record_now(at);
            let runs = |member: usize| {
                self.cells[at].holder != member
                    && self.hosts[member].up == super::hosts::Up::Running
                    && !self.parked_on(at).contains(&member)
            };
            let standby = (record.standby)
                .and_then(|standby| self.member_of(standby))
                .filter(|&member| runs(member));
            // A waiting process whose host the record names owner at a tenure the cell's holder does not hold, the
            // planned handoff's target, keeps its period, which reads the restart role.
            let (waiting, beside) = (self.cells[at].waiting, self.cells[at].target_waits);
            let candidate = (beside.or(waiting))
                .map(|(of, ..)| of)
                .filter(|&of| self.topology.members[of].host == record.owner && runs(of));
            // The plant withholds that period, and marks the run, where the period would run. A wait that runs no
            // period here stands under the plant as it does without it.
            let ran = |of| self.runs_period(at, of, record.active);
            let withheld = self.config.planted_at(super::Plant::TargetUnwaited, at)
                && candidate.is_some_and(ran);
            self.planted |= withheld;
            let target = candidate.filter(|_| !withheld);
            // A process that the record stopped naming standby, that holds the shard, or whose host stopped publishes
            // no `Standby` for the shard: its wait reads another role, or no wait runs.
            for (of, ..) in [waiting, beside].into_iter().flatten() {
                if ![standby, target].contains(&Some(of)) {
                    self.end_wait(at, of);
                }
            }
            for member in [standby, target].into_iter().flatten() {
                self.wait_period(at, member, record.active);
            }
        }
    }

    /// Whether `member`'s process runs a period with no witness for cell `at`, on the shard's `active` volume.
    fn runs_period(
        &self,
        at: usize,
        member: usize,
        active: crate::failover::records::VolumeId,
    ) -> bool {
        // A process that ended at a rerun exit runs no period ahead of its queued incarnation, whose role
        // read starts its wait again.
        if self.awaits_rerun(member, at) {
            return false;
        }
        // A process whose inbox holds a nomination for the shard's active volume runs its period with the
        // witness, in `Fleet::take_over`, and one whose period holds the witness it read runs no other period.
        let inbox = (member, active);
        let held = (self.held_witness).is_some_and(|((of, on, ..), _)| (of, on) == inbox);
        let nominated = (self.nominated.iter()).any(|(of, on, ..)| (*of, *on) == inbox);
        !held && !nominated && self.cells[at].local_of(member).is_some()
    }

    /// One view period of the wait of `member`'s process for cell `at`, on the shard's `active` volume
    /// ([`Fleet::standby_waits`]).
    fn wait_period(
        &mut self,
        at: usize,
        member: usize,
        active: crate::failover::records::VolumeId,
    ) {
        if !self.runs_period(at, member, active) {
            return;
        }
        let cell = &self.cells[at];
        let Some((pair, local)) = cell.local_of(member) else {
            return;
        };
        let of = self.topology.members[member];
        if let Some(witness) = self.retry_at_mark(at, member) {
            self.retries.insert((member, at));
            let received = self.detector_now();
            (self.nominated).push_back((member, active, witness, received));
            return;
        }
        let counts = WaitCounts::default();
        let mut client = self.standby_client(member, &counts);
        // A read cell outside the layout names no record, and the control plants nothing.
        let extra = self.config.standby_extra_read(at);
        if let Some(read) = extra.and_then(|read| self.cells.get(read)) {
            self.planted = true;
            let key = crate::storage::store::Key::Shard(read.placement.shard);
            let _ = client.read::<crate::failover::records::ShardRecord>(key);
            counts.returned.borrow_mut().clear();
        }
        let refused = |_| Err(AdmissionError::AttemptConsumed);
        let early = self.config.planted_at(super::Plant::WaitDevice, at);
        self.planted |= early;
        let owes = {
            use crate::failover::report::Barrier;
            let enrolled = self.volume_read(at).1.enrolled(of.host);
            let stage = enrolled.map(|pair| cell.marked(of.host).barrier(pair));
            cell.started(of.host) && matches!(stage, Some(Barrier::Unread | Barrier::Owed(_)))
        };
        let mut plane = self.takeover_plane(at, member);
        let exit = WAITS.with(|grounds| {
            let (round, run, mut settling) = self.period(member, at);
            let stood = stand_by(
                (cell, of, pair),
                ((round, run, &mut settling), &self.store),
                grounds,
                (&mut client, &mut plane, &local),
                (None, early, None),
                refused,
            );
            self.keep_settling(member, at, run, settling);
            let Stood::Ended(exit, _) = stood else {
                panic!("a view period with no witness acquired a tenure");
            };
            exit
        });
        drop(client);
        let (reads, writes) = counts.tally();
        let after = self.record_now(at);
        let cell = &mut self.cells[at];
        cell.excuse(&counts);
        cell.waits.push((reads, writes));
        if owes {
            cell.starts.push(cell.waits.len() - 1);
        }
        cell.note_wait_exit(Wait::Idle, &exit);
        if exit != Exit::Stopped {
            let round = self.round - self.host_start;
            cell.wait_exits.push(WaitExit {
                round,
                host: of.host.get(),
                exit: exit.clone(),
            });
            let shard = cell.placement.shard.get();
            self.end_wait(at, member);
            // The period's exit is its process's, and the process ended there: the supervisor reads the
            // child's end under that label where the host next runs the process, the wait's next
            // period or its rerun, which takes a start of its own from the core.
            self.note_waited(member, at, &exit);
            use crate::host::Rerun;
            let changed = matches!(exit, Exit::Rerun(Rerun::RoleChanged | Rerun::RoleUnsettled));
            let rerun = changed || exit == Exit::Rerun(Rerun::Records);
            if rerun && after.owner == of.host && !self.refused.contains_key(&(at, member)) {
                if changed {
                    self.log.role_changes.push((round, shard, of.host.get()));
                }
                self.queue_rerun(at, member, &exit, false);
                self.rerun_starts.insert((at, member), self.round);
            }
        } else {
            self.publish_read(at, member, &counts.returned);
        }
    }

    /// One view period of the wait of each attached host that the shard's volume record does not enroll: a running
    /// host of the shard's zone whose live attach the record binds to its own instance and whose instance the zone
    /// double lists attached, so its owner process runs for the volume. The period is `host::stand_by` with no
    /// witness over the host's enrollment client (`Fleet::enroll_client`), whose requests the untouched-shard rule
    /// counts as the reconcilers' and enrollments'. Its unnamed or standby arm calls `enroll_standby` when the role
    /// read's records admit the host, and `persist` makes the host's local record durable before that call's
    /// enrollment write. Once the volume record enrolls the pair the persisted record carries, the cell keeps it as
    /// the host's local record. In an enrollment crash cell the period's enrollment write, the one write a wait
    /// issues, ends as the cell names when the cell is the repaired one and the host the one the loop's status names
    /// for its need. A period that ends with another exit than `Exit::Stopped` ends its process: the supervisor
    /// reads that child's end where the host next runs the process, under a start of its own
    /// ([`Fleet::note_waited`]), and a period that ended `Stopped` keeps its child. A period that leaves
    /// its enrollment write in the store unapplied, as a delayed or parked write,
    /// panics by name: the cell keeps no persisted record for a write that commits after its period.
    pub(super) fn unnamed_waits(&mut self) {
        use super::hosts::{Scenario, Up};
        use super::reconcile::{Call, Status};
        let mut due = Vec::new();
        let waited = std::mem::take(&mut self.roleless);
        for at in 0..self.cells.len() {
            let placement = self.cells[at].placement;
            let volume = self.volume_now(at);
            let record = {
                let store = self.store.0.borrow();
                let item = store.current(&crate::storage::store::Key::Shard(placement.shard));
                item.and_then(|item| ShardRecord::decode(&item.value).ok())
            };
            let unnamed = |host| {
                let named =
                    |record: &ShardRecord| record.owner == host || record.standby == Some(host);
                record.as_ref().is_some_and(|record| !named(record))
            };
            let attached = |host| {
                let member = self.member_of(host)?;
                let of = self.topology.members[member];
                let seq = volume.live(host)?;
                let bound = volume.event(seq).and_then(|entry| entry.instance) == Some(of.instance);
                let running = self.hosts[member].up == Up::Running;
                (bound && running && of.zone == placement.zone).then_some((member, of.instance))
            };
            let unenrolled = (volume.live_hosts())
                .filter(|&host| volume.enrolled(host).is_none())
                .filter_map(attached);
            let unenrolled: Vec<_> = unenrolled.collect();
            let ahead = AHEAD.with(|run| {
                let mut run = run.borrow_mut();
                let ahead = run.as_mut().filter(|ahead| ahead.cell == at)?;
                let double = (self.zones.iter()).find(|double| double.zone == placement.zone);
                let rows = double.and_then(|double| {
                    let listed = (double.volumes.iter()).find(|row| row.volume == placement.volume);
                    listed.map(|row| &row.attachments)
                });
                let shown = |host: Host| {
                    let bound = volume
                        .live(host)
                        .and_then(|seq| volume.event(seq)?.instance);
                    (bound.zip(rows))
                        .is_some_and(|(bound, rows)| rows.iter().any(|id| id == bound.as_str()))
                };
                ahead.unattached = volume.live_hosts().filter(|&host| !shown(host)).collect();
                Some(ahead.unattached.clone())
            });
            let roleless = (volume.live_hosts())
                .filter(|&host| volume.enrolled(host).is_some())
                .filter(|&host| unnamed(host))
                .filter_map(attached);
            let roleless: Vec<_> = roleless.map(|(member, _)| member).collect();
            for member in roleless {
                let waits = self.cells[at].holder != member
                    && !self.parked_on(at).contains(&member)
                    && self.cells[at].local_of(member).is_some();
                if waits {
                    due.push((at, member));
                }
            }
            if unenrolled.is_empty() {
                continue;
            }
            // The cell's first unenrolled host checks the volume's attachments, and the others read its listing.
            let checking = self.topology.members[unenrolled[0].0].host;
            let double = self
                .double(placement.zone)
                .expect("a repairing fleet's zone double");
            let mut check = double.enrollment_check(checking);
            let listed =
                ControlPlane::attachments(&mut check, &placement.volume).unwrap_or_default();
            self.plane_enroll(placement.zone, checking, placement.volume);
            for (member, instance) in unenrolled {
                let host = self.topology.members[member].host;
                if listed.iter().any(|attached| attached == instance.as_str())
                    || ahead.as_ref().is_some_and(|hosts| hosts.contains(&host))
                {
                    due.push((at, member));
                }
            }
        }
        for (at, member) in due {
            // A process that ended at a rerun exit runs no period ahead of its queued incarnation.
            if self.awaits_rerun(member, at) {
                continue;
            }
            let of = self.topology.members[member];
            let placement = self.cells[at].placement;
            let enrolled = self.volume_now(at).enrolled(of.host).is_some();
            let aimed = || {
                let (repaired, need) = self.repaired()?;
                let named = (self.cells[at].planned.iter()).any(|(host, _)| *host == of.host);
                (repaired == at && named).then_some(need)
            };
            let cell = match self.config.scenario {
                Scenario::Crash(cell)
                    if cell.call == Call::Enroll
                        && !enrolled
                        && self.recon.crashed.is_empty()
                        && self.log.host_losses > 0
                        && self.reconcilers[0].status == Status::Running =>
                {
                    aimed().map(|need| (cell, need))
                }
                _ => None,
            };

            let key = crate::storage::store::Key::Volume(placement.volume);
            let before = self.store.0.borrow().commit_count(&key);
            // The cell's arm stands behind every write arm an episode queued for the member, under its own ticket.
            let armed = cell.map(|(cell, _)| {
                let mut faults = self.faults.store.borrow_mut();
                faults.arm_write(member as u32, cell.ending.arm())
            });
            // A host with no local record reads `Absent` until its enrollment's `persist`; the pair is the fencer's
            // issuing pair, which a period with no witness never connects with.
            let held = self.cells[at].local_of(member);
            let (pair, local) = match held {
                Some(held) => held,
                None => (self.cells[at].pair, Stored(Err(Local::Absent))),
            };
            let early = self.config.planted_at(super::Plant::WaitDevice, at);
            self.planted |= early;
            let failed = Rc::new(RefCell::new(Vec::new()));
            let mut client = self.enroll_client(member, &failed);
            let mut persisted = None;
            let persist = |key| Ok(persisted.insert(self.local_record(at, member, key)).clone());
            let mut plane = self.takeover_plane(at, member);
            let exit = WAITS.with(|grounds| {
                let (round, run, mut settling) = self.period(member, at);
                let stood = stand_by(
                    (&self.cells[at], of, pair),
                    ((round, run, &mut settling), &self.store),
                    grounds,
                    (&mut client, &mut plane, &local),
                    (None, early, None),
                    persist,
                );
                self.keep_settling(member, at, run, settling);
                let Stood::Ended(exit, _) = stood else {
                    panic!("an unnamed host's view period with no witness acquired a tenure");
                };
                exit
            });
            assert!(
                !client.withdrawn(),
                "host {member}'s enrollment client of s{at} was withdrawn"
            );
            drop(client);
            self.cells[at].note_wait_exit(Wait::Unnamed, &exit);
            // A period that ended `Stopped` ends no process and keeps its child. Every other exit is its
            // process's, and the process ended there: its wait ends, as an idle period's does, so the agent's
            // turn builds no status of the wait and takes no start for one, and the supervisor reads the
            // child's end under that label where the host next runs the process, which takes a start of its
            // own from the core.
            if exit != Exit::Stopped {
                self.end_wait(at, member);
                self.note_waited(member, at, &exit);
            } else if enrolled {
                self.roleless.insert((at, member));
            }
            assert!(
                failed.borrow().is_empty(),
                "host {member}'s view period of s{at} read values the layer cannot decode under their keys: {:?}",
                failed.borrow()
            );
            if let (Some((cell, need)), Some(ticket)) = (cell, armed) {
                // The period's enrollment took the cell's arm when its ticket is gone from the queue. An arm it left
                // is withdrawn by that ticket, and an episode's arms for the member stay queued.
                let untaken = (self.faults.store.borrow_mut()).withdraw(member as u32, ticket);
                if !untaken {
                    self.recon.crash_aim = Some((placement.shard.get(), need));
                    let after = self.store.0.borrow().commit_count(&key);
                    self.recon.crashed.push(cell.name());
                    self.recon.crash_writes.push((before, after));
                    self.drop_loop(0);
                }
            }
            // The store holds no write of the persisted pair that it has yet to apply. Such a write can enroll the
            // host at a later request, after the cell dropped the record this period persisted, and the fleet models
            // no enrollment that commits after its period.
            if let Some(local) = &persisted {
                use crate::storage::store::Write;
                let store = self.store.0.borrow();
                let deferred = store.deferred(&key).any(|write| {
                    let (Write::Create(value) | Write::Exact { value, .. }) = write;
                    let next = VolumeRecord::decode(value).ok();
                    next.and_then(|next| next.enrolled(of.host)) == Some(local.pair())
                });
                assert!(
                    !deferred,
                    "host {member}'s enrollment write of s{at} is deferred past its period"
                );
            }
            // The host persists its local record before the volume write. Once the volume record enrolls the pair
            // that record carries, after an acknowledged write or one whose unknown reply committed, the cell keeps
            // it; an uncommitted write leaves the host unenrolled for a later period.
            let pair = self.volume_now(at).enrolled(of.host);
            let round = self.round - self.host_start;
            let stepped = |ahead: &&mut Ahead| ahead.cell == at;
            let asked = !enrolled && persisted.is_none();
            if let (Some(local), Some(pair)) = (persisted, pair)
                && local.pair() == pair
            {
                self.cells[at].enrolled(member, pair, Stored(Ok(local)));
                AHEAD.with(|run| {
                    if let Some(ahead) = run.borrow_mut().as_mut().filter(stepped) {
                        let listed = !ahead.unattached.contains(&of.host);
                        ahead.enrolled.push((round, of.host.get(), listed));
                    }
                });
            } else if asked {
                AHEAD.with(|run| {
                    if let Some(ahead) = run.borrow_mut().as_mut().filter(stepped)
                        && ahead.unattached.contains(&of.host)
                    {
                        ahead.withheld.push((round, of.host.get()));
                    }
                });
            }
        }
        for (at, member) in waited {
            let named = self.cells[at].waits_for(member);
            if !named && !self.roleless.contains(&(at, member)) {
                self.forget_published(at, member);
            }
        }
    }

    /// Publishes or ends `member`'s `Standby` status for cell `at` from the two records a period's role read returned
    /// to its client, the volume record first and then the shard record: the member waits as the standby they name,
    /// or reads another role and publishes no `Standby`. A period whose role read returned no value for the volume
    /// record or for the shard record, and one whose returned records do not decode as the cell's volume and shard
    /// records, leaves the status as it is. Both a view period of the waits and a takeover's period with its witness
    /// publish through it. A period whose records name the member standby and whose production wait published no
    /// status at that target counts in `HostLog::unpublished_waits`.
    pub(super) fn publish_read(&mut self, at: usize, member: usize, returned: &RefCell<Returned>) {
        let placement = self.cells[at].placement;
        let read = {
            let mut returned = returned.borrow_mut();
            let volume = returned.remove(&crate::storage::store::Key::Volume(placement.volume));
            let shard = returned.remove(&crate::storage::store::Key::Shard(placement.shard));
            volume.zip(shard)
        };
        let Some((volume, shard)) = read else {
            return;
        };
        let host = self.topology.members[member].host;
        // A reply that does not decode as the cell's own records reads no role, as the production wait refuses it.
        let volume = VolumeRecord::decode(&volume.value).ok();
        let volume = volume.filter(|volume| volume.volume == placement.volume);
        let shard = ShardRecord::decode(&shard.value).ok();
        let shard = shard.filter(|shard| shard.shard == placement.shard);
        let (Some(volume), Some(shard)) = (volume, shard) else {
            return;
        };
        if reads_standby(host, &volume, &shard) {
            // STANDBY-PUBLISHES: a period whose role read names the host standby publishes that read's status.
            let target = Target::of(&shard);
            let published = self.cells[at].period_published.get()
                && (self.cells[at].published.borrow().iter())
                    .any(|(of, status)| *of == host && status.target == Some(target));
            self.log.unpublished_waits += u32::from(!published);
            self.stand_waiting(at, (member, target, shard.active));
        } else {
            self.end_wait(at, member);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Config, Draws, WAIT_ROUNDS};
    use super::*;

    /// A period that unwinds after it drove a thread's shared fencer clock leaves the clock with no device handle:
    /// the guard bound ahead of the drive releases it as the unwind passes, so a later period on the thread ticks no
    /// device of the ended one.
    #[test]
    fn a_period_that_unwinds_after_its_drive_releases_the_shared_fencer_clock() {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let fleet = seeded.expect("a recorded topology");
        let cell = &fleet.cells[0];
        let driven = || WAITS.with(|grounds| grounds.fencer.control.borrow().is_some());
        let period = || {
            WAITS.with(|grounds| {
                let _released = Released(&grounds.fencer);
                let (_disk, control) = device(cell, cell.pair);
                grounds.fencer.drive(&control);
                assert!(driven(), "the clock ticks the period's device");
                panic!("a period that unwinds");
            })
        };
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(period));
        let unwound = unwound.expect_err("the period unwinds");
        assert_eq!(
            unwound.downcast_ref::<&str>().copied(),
            Some("a period that unwinds")
        );
        assert!(!driven(), "the unwound period released the clock");
    }
}
