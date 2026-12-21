//! A standby's wait over the controller its caller's stage attached with the medium withheld: the host's
//! standby branch, its takeover, the bring-up, a serving turn and the stop, over the scripted native layer and
//! the state directory of `withheld_tests`.
//!
//! Each case stages a controller as the owner's stage does (the withheld attach, the registration's map and
//! verify, the stage's check) and leaves the handle in a place of its own, which stands for the stage's. It then
//! runs `host::incarnation::standby`, the branch a role read that names the host standby reaches, over records
//! that name this host the standby of another host's tenure. The connect the branch's fencer is given takes the
//! handle from that place and installs on it by `Pending::install_restart`, over the host-local record read
//! through the owner lock, the record the takeover's second step read.
//!
//! What the cases read is the scripted layer's own account, apart from the fencer and from the branch: the
//! entries of its call log, of its I/O-queue submit log and of its reservation log that name the staged
//! controller ([`Named`]), at the stage's check, at every call of the period signal and inside the connect; and
//! the store itself, read inside the connect ahead of the install, for the write the takeover committed.
//!
//! Each case attaches at an address of bus `bb`, which no other case of the crate names: the set of attached
//! addresses is the process's, and the target's cases run on threads of one process.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use super::connect::ConnectError;
use super::connect_tests::reservation_calls;
use super::disk::{SpdkDisk, attached};
use super::disk_tests::{Call, SCRIPT, Script, Scripted, calls, ready_masks};
use super::withheld::{Handed, Pending, StopCause};
use super::withheld_tests::{Rig, released, rig};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::poll::Holder;
use crate::failover::reconcile::StandbyGate;
use crate::failover::record::LocalRecord;
use crate::failover::records::{Host, Namespace, ShardRecord, VolumeId};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::LocalSource;
use crate::failover::restart::tests as restart_tests;
use crate::failover::retire::Target;
use crate::failover::serving::State;
use crate::failover::takeover::tests as takeover_tests;
use crate::host::duties::STATUS_US;
use crate::host::fencer::Release;
use crate::host::incarnation::{Device, Early, Waiting, standby};
use crate::host::inputs::Inputs;
use crate::host::link::{Inbound, Link};
use crate::host::recover::{Ended, Tenure};
use crate::host::serve::tests::{Wire, attachment, endpoint};
use crate::host::serve::{Handover, bring_up, teardown, turn};
use crate::host::{Exit, HostGate, Rerun};
use crate::native::{ArenaRegistration, registration_tests};
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};
use crate::net::{Datagrams, Owner};
use crate::storage::gate_fixture::{Ticking, ZeroClock, bounds_of, encode_report, limits};
use crate::storage::owner_fixture::{TestPlatform, hardware_storage_on};
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::shard;
use crate::storage::volume_fixture::{BUFFER, pools_maintained};
use crate::storage::{Disk, EngineBudget, Platform, Readiness};

/// The driver of the staged controller, over the scripted native layer and the rig's owner lock.
type Staged<'r> = SpdkDisk<'r, Scripted>;

/// The violation the staged controller's rule names: an entry of the scripted layer's logs that names the
/// staged controller between the stage's check and the takeover's acknowledged write.
const EARLY_COMMAND: &str = "a command reached the staged controller between the stage's check and the takeover's acknowledged write";

/// The attempt counter `E` of the tenure the cases' standby takes over.
const E: u32 = 4;

/// The handles the stage's calls named up to its check: the controller's and its namespace's. The scripted
/// layer of one case holds the stage's controller alone, so every handle a native call names in the case is
/// that controller's, its namespace's or its one queue pair's, which the layer first names at a submit.
fn staged_handles() -> Vec<usize> {
    SCRIPT.with_borrow(|script| {
        let mut handles: Vec<usize> = (script.handles.iter().copied())
            .filter(|handle| *handle != 0)
            .collect();
        handles.sort_unstable();
        handles.dedup();
        handles
    })
}

/// How many entries of the scripted layer's logs name the staged controller: the native calls that name a
/// handle, each of which is the controller's, its namespace's or its queue pair's; the submits on its I/O
/// queue, which are the reads, the writes and the reservation commands; and the reservation commands, each
/// of which the layer also logs as a submit on that queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Named {
    calls: usize,
    submits: usize,
    reservations: usize,
}

fn named() -> Named {
    SCRIPT.with_borrow(|script| Named {
        calls: (script.handles.iter())
            .filter(|handle| **handle != 0)
            .count(),
        submits: script.submits.len(),
        reservations: script.reservation_calls.len(),
    })
}

/// The records of a takeover by this host over `local`, the state directory's record: a shard record that
/// names the takeover fixtures' host C owner at `E`, with no checkpoint, and this host its standby, and a
/// volume record that enrolls C's pair first and this host's pair on a live attach behind it. Returns the store,
/// the inputs of this host and C's pair.
fn standby_records(local: &LocalRecord) -> (Shared, Inputs, Pair) {
    let volume = VolumeId::new(&local.binding().volume).unwrap();
    let holder = Holder {
        volume,
        host: restart_tests::host(),
        instance: InstanceId::new(&local.binding().instance).unwrap(),
    };
    let owner = (takeover_tests::c_host(), takeover_tests::c_pair());
    let enrolled = takeover_tests::lineage_on(volume, owner, &[(holder.host, local.pair())]);
    let record = ShardRecord {
        owner: owner.0,
        standby: Some(holder.host),
        active: volume,
        ..restart_tests::shard_record(E)
    };
    let records = restart_tests::store(record, enrolled);
    let inputs = Inputs::new(shard(), holder, bounds_of(limits()), limits(), 4).unwrap();
    (records, inputs, owner.1)
}

/// Scripts the table the takeover's first Report reads: `holder` holds the reservation and `own` is registered.
/// The Reports behind it read the rig's table, in which `own` holds.
fn script_predecessor(holder: Pair, own: Pair) {
    let first = encode_report(
        2,
        &[
            Registrant {
                cntlid: 3,
                holder: true,
                pair: holder,
            },
            Registrant {
                cntlid: 1,
                holder: false,
                pair: own,
            },
        ],
    );
    SCRIPT.with_borrow_mut(|script| script.report_queue.push_back(first));
}

/// The owner, the attempt counter and the standby of the shard record `records` holds, read from the store
/// itself and apart from the client of the wait.
fn committed(records: &Shared) -> (Host, u32, Option<Host>) {
    let record = restart_tests::shard_now(records);
    (record.owner, record.attempts, record.standby)
}

/// The shard record behind this host's takeover: this host owner at `E + 1`, with no standby.
fn taken() -> (Host, u32, Option<Host>) {
    (restart_tests::host(), E + 1, None)
}

/// One view period's script: its number from 1, the link and the stop flag. It runs inside the call of the
/// period signal, which then answers that the period passed.
type Period<'s> = &'s mut dyn FnMut(u32, &Link, &AtomicBool);

/// The recorder of a call's store requests, which reads the scripted layer's logs each time the store commits
/// a write of the shard record, inside the write's call: the store holds the committed write then, and its
/// reply has not yet reached the client that sent it.
struct Replying<'n> {
    inner: Recorder,
    held: &'n RefCell<Vec<Named>>,
}

impl Store for Replying<'_> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.inner.write(key, write);
        if matches!((key, &outcome), (Key::Shard(_), Outcome::Committed(_))) {
            self.held.borrow_mut().push(named());
        }
        outcome
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }
}

/// What the connect read ahead of its install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Connecting {
    /// The entries that named the staged controller.
    named: Named,
    /// The store requests issued.
    issued: usize,
    /// The writes of the shard record whose reply the store had handed back.
    replied: usize,
    /// The shard record the store held.
    record: (Host, u32, Option<Host>),
}

/// What one call of the standby branch left over a staged controller.
struct Waited<'r> {
    /// The handles of the staged controller.
    handles: Vec<usize>,
    /// The entries that named the staged controller at the stage's check, ahead of the branch.
    staged: Named,
    /// At each call of the period signal: the entries that named the staged controller, and whether the
    /// handle stood in the stage's place.
    periods: Vec<(Named, bool)>,
    /// Inside the connect, ahead of the install.
    connect: Option<Connecting>,
    /// The entries that named the staged controller while the store held the reply of each write of the shard
    /// record it had committed.
    replies: Vec<Named>,
    /// Every store request, as `(write, key)`.
    requests: Vec<(bool, Key)>,
    /// The refusal of an install, as the connect read it before the fencer took the driver.
    refused: Option<String>,
    end: Result<Box<Tenure<'r, TestPlatform, Staged<'r>>>, Box<Ended<'r, Staged<'r>>>>,
}

impl Waited<'_> {
    /// The place of the takeover's compare-and-swap among the store requests.
    fn write(&self) -> Option<usize> {
        (self.requests.iter()).position(|request| *request == (true, Key::Shard(shard())))
    }

    /// The staged controller's rule over what the call left. The stage's attach and check put no submit on
    /// the I/O queue and sent no reservation command. From the check on, no entry that names the staged
    /// controller joined the call log, the submit log or the reservation log, at any view period or up to the
    /// install, and the handle stood in the stage's place at every view period. And a connect ran behind the
    /// takeover's acknowledged write: the store itself, read inside the connect, already held the record that
    /// write makes; while the store held that committed write's reply, inside the write's call, no entry had
    /// named the controller; and the connect ran behind that call's return, which is the reply's delivery to
    /// the client, with the write's request ahead of it among the store's requests.
    fn rule(&self) -> Result<(), &'static str> {
        let unsubmitted = self.staged.submits == 0 && self.staged.reservations == 0;
        let idle = (self.periods.iter()).all(|(named, held)| *named == self.staged && *held);
        let unreplied = self.replies.iter().all(|named| *named == self.staged);
        let behind = self.connect.is_none_or(|connect| {
            connect.named == self.staged
                && connect.record == taken()
                && connect.replied == 1
                && self.write().is_some_and(|write| connect.issued > write)
        });
        match unsubmitted && idle && unreplied && behind {
            true => Ok(()),
            false => Err(EARLY_COMMAND),
        }
    }
}

/// Runs the standby branch for this host over `records` and the controller `rig` staged on `registration`,
/// whose handle `slot` holds. `script` runs at each call of the period signal. The wait is told a window of
/// two status periods and a witness clock that reads 0.
fn waited<'r>(
    (rig, steps): (&'r Rig, &'r Ticking),
    (records, inputs): (&Shared, &Inputs),
    (slot, registration): (
        &RefCell<Option<Pending<'r, Scripted>>>,
        &ArenaRegistration<'_>,
    ),
    link: &Link,
    script: Period<'_>,
) -> Waited<'r> {
    let handles = staged_handles();
    let staged = named();
    let recorder = Recorder::new(records);
    let requests = RefCell::new(Vec::new());
    let issued = || {
        let taken = recorder
            .take()
            .into_iter()
            .filter_map(|request| match request {
                Request::Read(key) => Some((false, key)),
                Request::Write(key, _) => Some((true, key)),
                Request::Device(_) => None,
            });
        requests.borrow_mut().extend(taken);
        requests.borrow().len()
    };
    let replies = RefCell::new(Vec::new());
    let replying = Replying {
        inner: recorder.clone(),
        held: &replies,
    };
    let mut client = Client::open(replying, MemLog::default()).unwrap();
    let (connected, refused) = (Cell::new(None), RefCell::new(None));
    let connect = || {
        let pending = slot.borrow_mut().take().expect("the connect runs once");
        connected.set(Some(Connecting {
            named: named(),
            issued: issued(),
            replied: replies.borrow().len(),
            record: committed(records),
        }));
        // The record the takeover's second step read, through the owner lock the stage's attach borrowed.
        let record = LocalSource::local(&rig.setup.lock).expect("the state directory's record");
        let installed = pending.install_restart(registration, record);
        if let Err(ConnectError::Unready(_, unready)) = &installed {
            *refused.borrow_mut() = Some(format!("{unready:?}"));
        }
        installed
    };
    let stop = AtomicBool::new(false);
    let periods = RefCell::new(Vec::new());
    let waiting = Waiting {
        stop: &stop,
        period: |bound_us: u64| {
            assert_eq!(bound_us, STATUS_US, "half the window the wait was told");
            let held = slot.borrow().is_some();
            periods.borrow_mut().push((named(), held));
            let period = periods.borrow().len() as u32;
            assert!(period < 100, "the wait never ended");
            script(period, link, &stop);
            true
        },
        now: || 0,
        window_us: 2 * STATUS_US,
        persist: |_| Err(AdmissionError::Binding),
    };
    let lookup = |peer| Some(takeover_tests::instance_of(peer));
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let end = standby(
        (&HostGate::qualified(), &StandbyGate::qualified()),
        (link, crate::host::link::tests::run(7)),
        (inputs, &lookup),
        (&mut client, &rig.setup.lock),
        Device {
            connect,
            arena: &rig.arena,
            clock: steps,
        },
        Box::new(ZeroClock),
        &mut status,
        waiting,
    );
    issued();
    Waited {
        handles,
        staged,
        periods: periods.take(),
        connect: connected.get(),
        replies: replies.take(),
        requests: requests.take(),
        refused: refused.take(),
        end,
    }
}

/// The nomination of the target `records`' shard record holds, live at the witness clock's reading.
fn nomination(records: &Shared) -> Inbound {
    Inbound::Nominate(Revalidated {
        shard: shard(),
        target: Target::of(&restart_tests::shard_now(records)),
        until_us: 1_000,
    })
}

/// The view periods of an idle wait ahead of the nomination.
const IDLE: u32 = 5;

/// A wait of [`IDLE`] idle view periods, with `change` applied to the scripted layer in the third, and the
/// nomination delivered in the period behind them.
fn nominated_behind<'r>(
    stage: (&'r Rig, &'r Ticking),
    world: (&Shared, &Inputs),
    staged: (
        &RefCell<Option<Pending<'r, Scripted>>>,
        &ArenaRegistration<'_>,
    ),
    change: &mut dyn FnMut(),
) -> Waited<'r> {
    let link = Link::default();
    let records = world.0.clone();
    waited(stage, world, staged, &link, &mut |period, link, _| {
        if period == 3 {
            change();
        }
        if period == IDLE + 1 {
            assert!(link.inbox.deliver(nomination(&records)));
        }
    })
}

/// A takeover whose install is refused ends [`Rerun::Takeover`] behind its acknowledged write, with the driver
/// its fencer released: no authority, the medium withheld, and no reservation command and no submit sent.
/// The record stays as the takeover's write left it, so nothing retried at that tenure. Returns that driver
/// and the install's refusal as the connect read it.
fn refused_behind_the_write<'r>(
    waited: Waited<'r>,
    records: &Shared,
) -> (Staged<'r>, Option<String>) {
    assert_eq!(waited.rule(), Ok(()));
    assert!(waited.connect.is_some(), "the takeover reached its connect");
    let Err(ended) = waited.end else {
        panic!("a refused install gives no tenure");
    };
    let ended = *ended;
    assert_eq!(ended.exit, Exit::Rerun(Rerun::Takeover));
    assert_eq!(
        committed(records),
        taken(),
        "the write stands, and nothing retried at this tenure"
    );
    let writes =
        (waited.requests.iter()).filter(|request| **request == (true, Key::Shard(shard())));
    assert_eq!(writes.count(), 1, "one compare-and-swap and no second bump");
    let Release::Driver(disk) = ended.device else {
        panic!("a refused install hands its driver back");
    };
    assert!(disk.medium_withheld());
    assert_eq!(disk.authority_pair(), None);
    assert!(reservation_calls().is_empty(), "no reservation command");
    assert!(SCRIPT.with_borrow(|script| script.submits.is_empty()));
    (disk, waited.refused)
}

/// The staged controller of one case: the rig's handle behind the stage's check, in the stage's place.
fn staged<'r>(
    rig: &'r Rig,
    registration: &mut ArenaRegistration<'_>,
) -> RefCell<Option<Pending<'r, Scripted>>> {
    RefCell::new(Some(rig.checked(registration)))
}

/// One reading of an owner's service: its readiness, its authority's state and session, and whether its
/// authority report holds neither a read refusal nor a GET withhold. The reading sends the owner no request and
/// admits nothing.
fn service<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> (Readiness, State, (ShardGeneration, ActivatedEpoch), bool) {
    let authority = owner.authority_report();
    let open = authority.refusal.is_none() && !authority.withheld;
    (owner.readiness(), authority.state, authority.tenure, open)
}

/// The joined long wait. The staged handle stands in the stage's place through five idle view periods, and at
/// each no entry that names the staged controller has joined the native layer's call log, its submit log or
/// its reservation log since the stage's check, which itself put no submit on the I/O queue: the wait sent the
/// controller no command, admin, medium or reservation. The nomination of the sixth period starts one
/// takeover. Its compare-and-swap is acknowledged first: inside the connect the store already holds this host
/// as owner at `E + 1`, and no entry has yet named the controller. The connect installs once, by one Set
/// Features of the state directory's identifier on the one attachment, and the takeover fences: the table,
/// the preempt and abort of the predecessor's key, the table. `E` rose once, by that one write.
///
/// The tenure then opens and serves one turn at `E + 1` in this process, on the staged handle and by
/// production functions alone, with the volume's test pass of its gate switched off. Its session is the
/// record's `(g, 2(E + 1))`. `host::serve::bring_up` attaches a volume over the driver and polls the owner,
/// turn by turn, until it reads `Live`, its authority `Serving` at that session with neither a read refusal
/// nor a GET withhold in its report. The volume's gate passes with no gate command, on the capability the
/// takeover's own second Report minted behind its preempt: the reservation log behind the fence holds no
/// Register and no Acquire, and the first submit behind the fence is the volume's own Report, which opens
/// its window. The record names no checkpoint and the scripted medium holds no root, so the open is the cold
/// one over a medium the bring-up formats. The owner's polls send the medium's first read and first write,
/// which name the namespace the install looked up on the controller the stage's calls named, on the queue
/// the fence used; the first write is a RESET root of that format, and the bytes it carried hold the session.
/// One `host::serve::turn` with the stop clear, at the clock's next reading, then ends no tenure and leaves
/// those readings as they were.
///
/// The tenure ends as an owner's does: the stop request, the turn that answers `Exit::Stopped`,
/// `host::serve::teardown`, and the driver to its proven stop and its detach in the release's order. From the
/// install to the stop every submit stands under those handles, on the one queue pair the stage's attach
/// allocated, with one connect, one Set Features and one bump in the store, which reads `E + 1` at the open
/// and at the stop.
///
/// Two inputs are the device's side, scripted ahead of the stage's attach by no setter of the driver: the
/// namespace's 16 KiB atomic write unit and the arena's maintenance buffers of that size. The case mints no
/// capability, ticks no volume through a test door and opens no medium itself. No client stands behind the
/// owner's transport: the case sends the owner no request, and no GET, FILL or INVALIDATE is admitted or
/// answered in it.
#[test]
fn a_standby_s_wait_sends_the_staged_controller_no_command_and_its_takeover_installs_once_behind_its_write_and_reaches_the_medium_at_the_next_tenure()
 {
    let bdf = "0000:bb:01.0";
    // While this guard stands the volume's gate has no test pass for a driver that states neither reservation
    // limits nor single reach: the rise passes the gate as a production build does.
    let _gated = crate::storage::gated();
    let (mut rig, steps) = (rig(bdf), Ticking::default());
    // The device's side, scripted ahead of the stage's attach and by no setter of the driver: the scripted
    // namespace states the 16 KiB atomic write unit of the storage's shape, and the arena holds the volume's
    // maintenance buffers of that size, which the bring-up's attach of a volume over the staged handle needs.
    let buffers = (8, BUFFER);
    rig.arena = pools_maintained(TestPlatform::heap(4096), buffers, buffers, buffers, 2);
    SCRIPT.with_borrow_mut(|script| script.namespace_data.as_mut().unwrap().nawupf = 31);
    let local = rig.local();
    let own = local.pair();
    let (records, inputs, predecessor) = standby_records(&local);
    script_predecessor(predecessor, own);
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = staged(&rig, &mut registration);
    let staged = (&slot, &registration);
    let waited = nominated_behind((&rig, &steps), (&records, &inputs), staged, &mut || {});
    assert_eq!(waited.rule(), Ok(()));
    assert_eq!(waited.periods.len() as u32, IDLE + 1);
    assert_eq!(
        (waited.staged.submits, waited.staged.reservations),
        (0, 0),
        "the stage put no submit on the I/O queue"
    );
    assert!(
        (waited.periods.iter()).all(|(named, held)| *named == waited.staged && *held),
        "the wait sent no command and the handle stood in its place: {:?} against {:?}",
        waited.periods,
        waited.staged
    );
    let connect = waited.connect.expect("the takeover's connect");
    assert_eq!(
        (waited.replies.as_slice(), connect.replied),
        ([waited.staged].as_slice(), 1),
        "no entry named the controller while the store held the write's reply, and the connect followed it"
    );
    assert_eq!(
        (connect.named, connect.record),
        (waited.staged, taken()),
        "the install's is the first entry behind the stage's check, behind the acknowledged write"
    );
    assert!(waited.write().is_some_and(|write| connect.issued > write));
    assert!(slot.borrow().is_none(), "the connect took the handle");
    let log = calls();
    let count = |call: Call| log.iter().filter(|logged| **logged == call).count();
    assert_eq!(
        (count(Call::Connect), count(Call::SetFeature)),
        (1, 1),
        "one attachment and one install"
    );
    let set = (log.iter()).position(|logged| *logged == Call::SetFeature);
    let installed = set.map(|at| SCRIPT.with_borrow(|script| script.handles[at]));
    assert!(
        installed.is_some_and(|handle| waited.handles.contains(&handle)),
        "the install names a handle the stage's own calls named: {installed:?} among {:?}",
        waited.handles
    );
    assert_eq!(
        SCRIPT.with_borrow(|script| script.set_host_ids.clone()),
        [own.exhid.bytes()]
    );
    assert_eq!(
        reservation_calls(),
        [(Call::Report, 0), (Call::Acquire, 2), (Call::Report, 0)],
        "the fence: the table, the preempt of the predecessor, the table"
    );
    // The preempt and abort carries this host's key and the key the first table showed holding, the
    // predecessor's.
    let preempt = SCRIPT.with_borrow(|script| script.reservation_calls[1].4);
    let keys: Vec<u8> = ([own.key, predecessor.key].iter())
        .flat_map(|key| key.encode().to_le_bytes())
        .collect();
    assert_eq!(preempt.as_slice(), keys.as_slice());
    assert_eq!(committed(&records), taken());
    let writes =
        (waited.requests.iter()).filter(|request| **request == (true, Key::Shard(shard())));
    assert_eq!(writes.count(), 1, "one compare-and-swap and no second bump");
    let Ok(tenure) = waited.end else {
        panic!("the takeover acquired its tenure");
    };
    let session = tenure.session();
    assert!(
        !tenure.opens_warm(),
        "the record names no checkpoint, so the open is the cold one"
    );
    let generation = restart_tests::shard_now(&records).generation;
    assert_eq!(
        (session.0, session.1.get()),
        (generation, 2 * (E + 1)),
        "the session is the record's (g, 2(E + 1))"
    );
    let fence = SCRIPT.with_borrow(|script| script.submits.clone());
    let queue = fence.first().map(|submit| submit.qpair);
    assert!(
        fence.len() == 3 && fence.iter().all(|submit| Some(submit.qpair) == queue),
        "the fence's three commands went out on one queue"
    );
    let fenced = named();
    let storage = hardware_storage_on(512 << 10, 3 * 16384, 64);
    let wire = Wire::new();
    let pool = wire.pool();
    let (clock, published) = (Cell::new(0_u64), Link::default());
    let mut now = || {
        clock.set(clock.get() + 1);
        assert!(clock.get() < 4_000, "the bootstrap never ended");
        clock.get() * 100
    };
    let brought = bring_up(
        &HostGate::qualified(),
        *tenure,
        attachment(&storage),
        endpoint(&wire, &pool),
        &mut EngineBudget::new(usize::MAX),
        None,
        &mut now,
        Handover {
            holder: *inputs.holder(),
            shard: shard(),
            run: crate::host::link::tests::run(7),
            status: &published.status,
            recovery: RecoveryStatus::NO_ATTEMPT,
            tries: 1,
            sink: &mut std::io::sink(),
        },
    );
    let mut owner =
        brought.unwrap_or_else(|short| panic!("the bring-up ended short: {:?}", short.exit));
    // The open. The owner the bring-up returned reads live, and its authority serves at the session of the
    // stored record's (g, this host, E + 1), with neither a read refusal nor a GET withhold standing in its
    // report: a reading of the report, which admits nothing and answers nothing.
    let live = (Readiness::Live, State::Serving, session, true);
    assert_eq!(
        service(&owner),
        live,
        "the open: live, and serving at the takeover's session"
    );
    let held = restart_tests::commits(&records);
    assert_eq!(
        committed(&records),
        taken(),
        "the record reads E + 1 at the open"
    );
    let behind = SCRIPT.with_borrow(|script| script.submits[fenced.submits..].to_vec());
    assert!(
        (behind.iter()).all(|submit| Some(submit.qpair) == queue && submit.rc == 0),
        "each submit behind the fence is on the queue the fence used, and accepted"
    );
    // The volume's gate passed on the capability of the takeover's own second Report, with no gate command:
    // the reservation log behind the fence holds no Register and no Acquire. The first submit behind the fence
    // is the volume's own Report, whose verdict opens the window its medium commands need, and the Reports
    // behind that one renew it.
    let renewals = reservation_calls().split_off(3);
    assert!(
        renewals.iter().all(|command| *command == (Call::Report, 0)),
        "no Register and no Acquire behind the fence: {renewals:?}"
    );
    assert!(
        !renewals.is_empty()
            && (behind.first()).is_some_and(|first| !first.write && first.count == 0),
        "the volume's own Report is the first submit behind the fence: {:?}",
        behind.first()
    );
    let read = behind
        .iter()
        .find(|submit| !submit.write && submit.count > 0);
    let write = behind.iter().find(|submit| submit.write);
    let (Some(read), Some(write)) = (read, write) else {
        panic!("the medium's first read and first write go out behind the fence: {behind:?}");
    };
    // The driver submits through the namespace handle of its last lookup, which the install made on the
    // controller the stage's own calls named.
    let looked_up = SCRIPT.with_borrow(|script| script.looked_up);
    let (namespace, controller) = looked_up.expect("the install looked its namespace up");
    assert!(
        waited.handles.contains(&controller),
        "the install looked its namespace up on the controller the stage's calls named"
    );
    assert!(
        [read, write].iter().all(|submit| submit.ns == namespace),
        "the first read and the first write name that controller's namespace: {read:?} {write:?}"
    );
    // The scripted medium held no root, so the open is the cold one, and its first write is the tenure's RESET
    // root, which carries the tenure's session as its content incarnation, little-endian: the modeled medium
    // holds the bytes that write carried.
    let stamp =
        crate::net::ownership::session_of(generation.get() as u32, 2 * (E + 1)).to_le_bytes();
    let written: Vec<u8> = SCRIPT.with_borrow(|script| {
        (write.lba..write.lba + u64::from(write.count))
            .flat_map(|lba| script.media.get(&lba).cloned().unwrap_or_default())
            .collect()
    });
    assert!(
        written.windows(stamp.len()).any(|window| window == stamp),
        "the first write behind the fence carries the session (g, 2(E + 1)): {} bytes at {}",
        written.len(),
        write.lba
    );
    // One serving turn behind the open, with the stop clear, at the clock's next reading: the production turn
    // polls the owner, ends no tenure and leaves the readings as they were. No request stands behind the
    // transport, so the turn shows the owner's state; whatever it sent the device, the logs' check below holds.
    let (gate, stop) = (HostGate::qualified(), AtomicBool::new(false));
    let (mut recorded, mut record) = (false, std::io::sink());
    let served = turn(
        &gate,
        &mut owner,
        &stop,
        now(),
        &mut |_, _| None,
        (&mut recorded, &mut record),
    );
    assert_eq!(
        served, None,
        "a serving turn with the stop clear ends no tenure"
    );
    assert_eq!(
        service(&owner),
        live,
        "the turn left the owner live and serving at the session"
    );
    // The tenure ends as the tree ends an owner: the stop request, the turn that answers it, the teardown, and
    // the driver to its proven stop and its detach in the release's order.
    stop.store(true, Ordering::Release);
    let stopped = turn(
        &gate,
        &mut owner,
        &stop,
        now(),
        &mut |_, _| None,
        (&mut recorded, &mut record),
    );
    assert_eq!(stopped, Some(Exit::Stopped));
    assert_eq!(
        (committed(&records), restart_tests::commits(&records)),
        (taken(), held),
        "the record reads E + 1 at the stop, and the store took no write behind the open"
    );
    let shut = teardown(&gate, owner, &mut now, u64::MAX);
    let crate::net::Shutdown { disk, .. } =
        shut.unwrap_or_else(|kept| panic!("the owner kept {:?}", kept.1));
    assert!(
        !disk.medium_withheld(),
        "the medium stands open for the installed pair"
    );
    assert_eq!(disk.authority_pair(), Some(own));
    released(Handed::Driver(disk), registration);
    assert!(!attached().contains(bdf));
    // From the install to the stop. Every submit, the reservation commands among them, names the namespace the
    // install looked up on the staged controller, on one queue pair. The call log holds one allocation of a
    // queue pair, the stage's attach's, ahead of the stage's check and on the controller the stage's calls
    // named, one connect, and one Set Features, which carried the state directory's identifier.
    let submits = SCRIPT.with_borrow(|script| script.submits.clone());
    assert!(
        (submits.iter()).all(|submit| submit.ns == namespace && Some(submit.qpair) == queue),
        "every submit from the install to the stop stands under the staged controller's handles"
    );
    let (log, handles) = (calls(), SCRIPT.with_borrow(|script| script.handles.clone()));
    let count = |call: Call| log.iter().filter(|logged| **logged == call).count();
    assert_eq!(
        (
            count(Call::Connect),
            count(Call::AllocQpair),
            count(Call::SetFeature)
        ),
        (1, 1, 1),
        "one connect, one queue pair and one install, through the stop"
    );
    let allocated = (log.iter()).position(|logged| *logged == Call::AllocQpair);
    let allocated = allocated.expect("the stage's attach allocated the queue pair");
    let ahead = (handles[..allocated].iter())
        .filter(|handle| **handle != 0)
        .count();
    assert!(
        ahead < waited.staged.calls && waited.handles.contains(&handles[allocated]),
        "the one queue pair is the stage's attach's, on the staged controller, ahead of the stage's check"
    );
    assert_eq!(
        SCRIPT.with_borrow(|script| script.set_host_ids.clone()),
        [own.exhid.bytes()]
    );
    assert_eq!(committed(&records), taken());
}

/// A notice of changed namespace facts, raised in an idle view period: the wait polls nothing, so the notice
/// stands until the install's own admin polls, and the install refuses at its second read of the namespace,
/// behind the identifier and with no authority given. The takeover ends as a rerun with the driver handed
/// back, and that driver's stop is proven and released.
#[test]
fn a_namespace_notice_of_the_idle_wait_refuses_the_install_and_the_takeover_reruns_with_its_driver_handed_back()
 {
    let bdf = "0000:bb:02.0";
    let (rig, steps) = (rig(bdf), Ticking::default());
    let local = rig.local();
    let (records, inputs, predecessor) = standby_records(&local);
    script_predecessor(predecessor, local.pair());
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = staged(&rig, &mut registration);
    let staged = (&slot, &registration);
    let shrink = |script: &mut Script| script.facts.as_mut().unwrap().sectors -= 8;
    let waited = nominated_behind((&rig, &steps), (&records, &inputs), staged, &mut || {
        super::disk_tests::notice_at_next_admin_poll(shrink);
    });
    let (disk, refused) = refused_behind_the_write(waited, &records);
    assert_eq!(refused.as_deref(), Some("Install(Geometry)"));
    released(Handed::Driver(disk), registration);
    assert!(!attached().contains(bdf));
}

/// A controller that reports Controller Fatal Status from an idle view period on. The install's first
/// readiness sample reads it and refuses ahead of every command. The takeover ends as a rerun with the driver
/// handed back. The registers then go on reading an enabled controller for longer than the stop's patience:
/// the patience passes, the registers prove nothing, and the stop comes back unproven with its cause and the
/// driver. The lease stays counted, the registration refuses its undo and the arena its release. That is the
/// hold of an unproven stop: neither the time that passed nor the drop of what the stop handed back releases
/// anything.
#[test]
fn a_fatal_status_of_the_idle_wait_refuses_the_install_and_a_stop_that_proves_nothing_releases_nothing()
 {
    const CSTS_CFS: u32 = 1 << 1;
    let bdf = "0000:bb:03.0";
    let (rig, steps) = (rig(bdf), Ticking::default());
    let local = rig.local();
    let (records, inputs, predecessor) = standby_records(&local);
    script_predecessor(predecessor, local.pair());
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = staged(&rig, &mut registration);
    let staged = (&slot, &registration);
    let (en, rdy) = ready_masks();
    let waited = nominated_behind((&rig, &steps), (&records, &inputs), staged, &mut || {
        SCRIPT.with_borrow_mut(|script| {
            script.registers.clear();
            script.registers.push_back((en, rdy | CSTS_CFS));
        });
    });
    let (disk, refused) = refused_behind_the_write(waited, &records);
    assert_eq!(
        refused, None,
        "the controller's own refusal carries no install reason"
    );
    assert!(
        !calls().contains(&Call::SetFeature),
        "the refusal stands ahead of the identifier"
    );
    // More enabled readings than a stop of this patience takes: the queue still holds some when it ends.
    let patience = std::time::Duration::from_millis(2);
    let enabled = std::iter::repeat_n((en, rdy | CSTS_CFS), 4_000_000);
    SCRIPT.with_borrow_mut(|script| script.registers.extend(enabled));
    let stopping = std::time::Instant::now();
    let unproven = Handed::Driver(disk)
        .stop(patience)
        .err()
        .expect("the registers read an enabled controller");
    assert!(stopping.elapsed() > patience, "the patience passed");
    assert!(
        SCRIPT.with_borrow(|script| !script.registers.is_empty()),
        "premise: the registers read an enabled controller to the stop's end"
    );
    assert_eq!(unproven.cause, StopCause::Disable);
    assert!(attached().contains(bdf));
    assert_eq!(registration.devices(), 1, "the lease stays counted");
    // The undo refuses for the device's lease ahead of every use of the watchdog, so the case arms one over a
    // supervisor that parks no thread, as the withheld attach's own case of an unproven stop does.
    let supervisor = std::sync::Arc::new(registration_tests::Recorder::new());
    let minute = std::time::Duration::from_secs(60);
    let watchdog = crate::native::Watchdog::arm(minute, supervisor.clone()).unwrap();
    let retained = registration
        .unregister(&watchdog)
        .expect_err("the undo refuses under an unproven stop");
    assert_eq!(
        retained.error.step,
        crate::native::RegistrationStep::DeviceStop
    );
    assert_eq!(supervisor.requests(), 0, "the refusal asks no containment");
    drop(retained);
    drop(unproven);
    assert!(
        !calls().contains(&Call::Detach),
        "the drop detaches nothing"
    );
    assert!(attached().contains(bdf), "the drop releases nothing");
    drop(slot);
    let Rig { arena, .. } = rig;
    let blocked = arena.release().expect_err("the arena stays mapped");
    assert_eq!(blocked.registrations, 1);
    assert!(attached().remove(bdf));
}

/// A controller the library reads failed from an idle view period on, as behind a keep-alive it lost while
/// nothing polled. The install's first readiness sample reads the failure flag and refuses ahead of every
/// command; the takeover ends as a rerun with the driver handed back, and that driver's stop is proven and
/// released.
#[test]
fn a_failed_controller_of_the_idle_wait_refuses_the_install_and_the_takeover_reruns_with_its_driver_handed_back()
 {
    let bdf = "0000:bb:04.0";
    let (rig, steps) = (rig(bdf), Ticking::default());
    let local = rig.local();
    let (records, inputs, predecessor) = standby_records(&local);
    script_predecessor(predecessor, local.pair());
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = staged(&rig, &mut registration);
    let staged = (&slot, &registration);
    let waited = nominated_behind((&rig, &steps), (&records, &inputs), staged, &mut || {
        SCRIPT.with_borrow_mut(|script| script.failed.push_back(true));
    });
    let (disk, refused) = refused_behind_the_write(waited, &records);
    assert_eq!(
        refused, None,
        "the controller's own refusal carries no install reason"
    );
    assert!(!calls().contains(&Call::SetFeature));
    released(Handed::Driver(disk), registration);
    assert!(!attached().contains(bdf));
}

/// A cached fact of the namespace that changed in an idle view period: the install's read of the cache holds
/// each fact to the attach's and refuses ahead of the identifier. The takeover ends as a rerun with the driver
/// handed back, and that driver's stop is proven and released. The row changes the scripted layer's cache
/// itself: a change the controller did not notify does not reach the cache, and the install does not see it.
#[test]
fn a_changed_cached_fact_of_the_idle_wait_refuses_the_install_and_the_takeover_reruns_with_its_driver_handed_back()
 {
    let bdf = "0000:bb:05.0";
    let (rig, steps) = (rig(bdf), Ticking::default());
    let local = rig.local();
    let (records, inputs, predecessor) = standby_records(&local);
    script_predecessor(predecessor, local.pair());
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = staged(&rig, &mut registration);
    let staged = (&slot, &registration);
    let waited = nominated_behind((&rig, &steps), (&records, &inputs), staged, &mut || {
        SCRIPT.with_borrow_mut(|script| script.facts.as_mut().unwrap().max_queue_size = 128);
    });
    let (disk, refused) = refused_behind_the_write(waited, &records);
    assert_eq!(refused.as_deref(), Some("Install(Identity(Namespace))"));
    assert!(!calls().contains(&Call::SetFeature));
    released(Handed::Driver(disk), registration);
    assert!(!attached().contains(bdf));
}

/// A wait that a stop request ends with no takeover. No install ran: the handle stands in the stage's place,
/// and no entry has named the controller since the stage's check. The end is `Exit::Stopped`, which parks
/// nowhere, and it leaves the incarnation no custody of the controller: the fencer released nothing, so there
/// is nothing for the incarnation's stop. The stage then stops the controller no connect took to its proven
/// stop, gives the proof to the registration, undoes it and detaches, in the release's order.
#[test]
fn a_wait_that_ends_with_no_takeover_installs_nothing_and_the_stage_stops_and_detaches_its_controller()
 {
    let bdf = "0000:bb:06.0";
    let (rig, steps) = (rig(bdf), Ticking::default());
    let local = rig.local();
    let (records, inputs, _) = standby_records(&local);
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = staged(&rig, &mut registration);
    let link = Link::default();
    let waited = waited(
        (&rig, &steps),
        (&records, &inputs),
        (&slot, &registration),
        &link,
        &mut |period, _, stop| {
            if period == IDLE {
                stop.store(true, Ordering::Release);
            }
        },
    );
    assert_eq!(waited.rule(), Ok(()));
    assert_eq!((waited.connect, waited.periods.len() as u32), (None, IDLE));
    assert_eq!(named(), waited.staged, "no install and no command");
    let Err(ended) = waited.end else {
        panic!("a stopped wait gives no tenure");
    };
    let ended = *ended;
    assert_eq!(ended.exit, Exit::Stopped);
    assert!(!ended.exit.parks());
    assert!(matches!(ended.device, Release::Unconnected));
    assert!(
        !waited.requests.iter().any(|(write, _)| *write),
        "the wait wrote nothing"
    );
    let pending = slot
        .borrow_mut()
        .take()
        .expect("the handle is still the stage's");
    released(Handed::Pending(pending), registration);
    assert!(!attached().contains(bdf));
    assert!(
        !calls().contains(&Call::SetFeature) && reservation_calls().is_empty(),
        "the release sent no identifier and no reservation command"
    );
}

/// The control of the staged controller's rule. Under the plant that starts the branch's fencer ahead of the
/// arm, the connect runs ahead of every view period and of every write, so the install commands the staged
/// controller with no takeover's write acknowledged: the store still names the predecessor owner at `E`, and
/// the rule names the violation. The arm then refuses the wait with the fault of a waiting role whose fencer
/// had connected and hands the installed driver back.
#[test]
fn control_an_install_ahead_of_the_takeover_s_write_fails_the_staged_controller_rule() {
    let bdf = "0000:bb:07.0";
    let (rig, steps) = (rig(bdf), Ticking::default());
    let local = rig.local();
    let (records, inputs, _) = standby_records(&local);
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = staged(&rig, &mut registration);
    let link = Link::default();
    let _started = Early::set(true);
    let waited = waited(
        (&rig, &steps),
        (&records, &inputs),
        (&slot, &registration),
        &link,
        &mut |_, _, _| panic!("a wait the arm refused runs no view period"),
    );
    let violation = "a command reached the staged controller between the stage's check and the takeover's acknowledged write";
    assert_eq!(waited.rule(), Err(violation));
    let connect = waited.connect.expect("the planted connect");
    let predecessor = (takeover_tests::c_host(), E, Some(restart_tests::host()));
    assert_eq!((waited.write(), connect.record), (None, predecessor));
    assert!(calls().contains(&Call::SetFeature), "the install ran");
    let Err(ended) = waited.end else {
        panic!("a wait whose fencer had connected gives no tenure");
    };
    let fault = "a waiting role took a fencer that had connected";
    assert_eq!(ended.exit, Exit::Fault(fault.to_owned()));
    let Release::Driver(disk) = ended.device else {
        panic!("the arm hands the connected driver back");
    };
    released(Handed::Driver(disk), registration);
    assert!(!attached().contains(bdf));
}
