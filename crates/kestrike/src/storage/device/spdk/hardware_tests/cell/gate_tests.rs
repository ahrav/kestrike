//! The gate at the end of a process of the rig: a process that may still have a live controller does not end
//! by itself. Each case runs one history in a child of its own, over the shipped drive and a scripted driver,
//! or over the cell's own rig, and the supervising case reads the child from outside: its report lines, its
//! mappings and its owner lock while it stands, the stop mark and the record `cell-parked` in its state
//! directory, and its standard error once the case has ended it.

super::binding::head_form! {
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::binding::OwnerLock;
use super::cap::Capped;
use super::commands::{tenure_stopped_by, yielded};
use super::device::finish_by;
use super::gate;
use super::measure::{Stopped, UNSTOPPED, custody_begun, marked};
use super::owner_tests::Scratch;
use super::phases_tests::plan;
use super::shipped::{Device, Drive};
use crate::exact_child::{self, ExactChild, Outcome};
use crate::storage::device::spdk::disk::SpdkDisk;
use crate::storage::device::spdk::disk_tests::{SCRIPT, Scripted, limits};
use crate::storage::device::spdk::hardware_tests::{AbortOnUnwind, CONFIG, PATIENCE, masks};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{Disk, IO_UNIT, LinuxPlatform, QuiesceStatus, ReservationLimits};

const TESTS: &str = "storage::device::spdk::hardware_tests::cell::gate_tests";
/// The time a case gives its child to stand or to end.
const DEADLINE: Duration = Duration::from_secs(120);
/// The words that end the line of a stand.
const HELD: &str = "; custody stays held until the host is contained";
/// The boot that each child's custody names.
const BOOT: &str = "0f0e0d0c-0b0a-4908-8706-050403020100";
/// The name of the socket that stands in for the unit's manager, in the supervising case's scratch.
const MANAGER: &str = "notify";
/// The line of the exit function's stand.
const AT_ITS_END: &str = "the process stands at its end: a controller of it is not shown stopped";
/// The line of the handler's stand.
const AT_ITS_ABORT: &str = "the process stands at its abort: a controller of it is not shown stopped";
/// The line of the handler's stand at a signal whose default action ends the process.
const AT_A_SIGNAL: &str = "the process stands at a signal to end it: a controller of it is not shown stopped";

/// The instance metadata of a drive whose stop asks none.
struct Unasked;

impl crate::bind::Metadata for Unasked {
    fn get(&self, _: &str) -> std::io::Result<String> {
        Err(std::io::ErrorKind::NotFound.into())
    }
}

/// What a child does with its drive and its driver ahead of its tenure's end.
type History = fn(&mut Drive<'_, '_, '_, Scripted>, Capped<SpdkDisk<'static, Scripted>>);

/// The body of a case's child. It arms the gate, takes the owner lock of a state directory in the supervising
/// case's scratch, begins a tenure's custody there with no early mark, and builds the shipped drive over one
/// scripted driver that leases its device from the drive's registration, with the process's count raised as
/// the drive's own connect raises it ahead of its attach. It tells the supervising case its state directory and
/// where its arena is mapped, runs `history`, and ends the tenure as the cell's owner does: a drive that is
/// marked forgets its environment and its arena, writes the stop mark and keeps its lock. The child's process
/// then goes to its own end. With `undone` unset the registration refuses its undo.
fn tenured(prepare: fn(&mut SpdkDisk<'static, Scripted>), history: History, undone: bool) {
    let scratch = Scratch::new();
    let state = scratch.path().to_owned();
    // The directory stands in the supervising case's scratch, which removes it.
    std::mem::forget(scratch);
    gate::armed().unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    custody_begun(&state, BOOT, false).unwrap();
    gate::named(1);
    let platform = TestPlatform::heap(4096);
    let log = platform.log();
    let arena = plan().shape.arena(platform);
    let env = crate::native::Environment::detached();
    let mut registration = match undone {
        true => crate::native::registration_tests::registered(&env, &arena),
        false => crate::native::registration_tests::unregister_refused(&env, &arena),
    };
    SCRIPT.take();
    gate::attaching();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased("scripted:gate", limits(4), &mut registration);
    prepare(&mut disk);
    let capacity = disk.geometry().capacity;
    let bytes = capacity - capacity % IO_UNIT as u64;
    let Ok(capped) = Capped::new(disk, bytes) else {
        panic!("the scripted driver takes a cap of {bytes} bytes");
    };
    let host = crate::bind::Host::system();
    let mut drive = Drive {
        host: &host,
        lock: &lock.0,
        metadata: &Unasked,
        registration: Some(registration),
        config: CONFIG,
        limits: ReservationLimits::new(2, 2, 10, 10).unwrap(),
        bytes,
        started: Vec::new(),
        refused: None,
        unstopped: false,
        withheld: None,
    };
    exact_child::report(&format!("state {}", state.display()));
    for (base, len) in log.mapped() {
        exact_child::report(&format!("arena {base:x} {len:x}"));
    }
    history(&mut drive, capped);
    let idle = !drive.unstopped;
    drop(drive);
    let stopped = tenure_stopped_by(idle, (env, arena), |pair| {
        finish_by(pair, |env| {
            drop(env);
            Ok(())
        })
    });
    let stopped = gate::cut(stopped);
    exact_child::report(&format!("ended {stopped:?}"));
    if matches!(stopped, Stopped::Unproven(_)) {
        let custody = (1, Some(BOOT.to_owned()), false);
        let _ = yielded(&state, custody, stopped, lock, |_| Ok(()), |_| ());
    }
}

/// A driver that runs, as the attach left it.
fn running(_: &mut SpdkDisk<'static, Scripted>) {}

/// A controller that still reads enabled and ready once the stop's patience has passed: the stop's second look
/// stands still for longer than the patience, and the register read behind it shows no disable.
fn unstopped(disk: &mut SpdkDisk<'static, Scripted>) {
    SCRIPT.with_borrow_mut(|script| script.registers.extend([masks(); 8]));
    disk.stall_before_proof(|| std::thread::sleep(PATIENCE + Duration::from_millis(200)));
}

/// A driver that is stopped and whose stop proof an earlier stop took.
fn proofless(disk: &mut SpdkDisk<'static, Scripted>) {
    while disk.quiesce() != QuiesceStatus::Stopped {}
    let _ = disk.stop_proof().expect("the first stop takes the proof");
}

/// A controller whose first ask, the call that starts its disable, does not come back.
fn unanswering(_: &mut SpdkDisk<'static, Scripted>) {
    Scripted::on_disconnect(Box::new(|| {
        loop {
            std::thread::park();
        }
    }));
}

/// A controller whose stop is shown, and whose detach behind the proof and the undo is refused.
fn undetached(_: &mut SpdkDisk<'static, Scripted>) {
    SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
}

/// A controller whose stop is shown only behind half of the unit's stop bound: the stop's second look stands
/// still for the whole bound.
fn slow(disk: &mut SpdkDisk<'static, Scripted>) {
    disk.stall_before_proof(|| std::thread::sleep(UNIT_BOUND));
}

/// A call for memory of this thread that is turned down behind the first ask.
fn starved(_: &mut SpdkDisk<'static, Scripted>) {
    Scripted::on_disconnect(Box::new(crate::instrument::refuse_next));
}

/// The stop bound of the unit that a child of the late ask's cases runs in.
const UNIT_BOUND: Duration = Duration::from_millis(1_500);

fn stop_asked() -> bool {
    true
}

/// Hands the driver to the drive's stop and tells its answer.
fn stopped(drive: &mut Drive<'_, '_, '_, Scripted>, disk: Capped<SpdkDisk<'static, Scripted>>) {
    let stopped = Device::<LinuxPlatform>::stop(drive, disk);
    exact_child::report(&format!("stopped {stopped:?}"));
}

/// As [`stopped`], in a unit whose owner took its stop ahead of the ask.
fn stopped_in_a_unit(drive: &mut Drive<'_, '_, '_, Scripted>, disk: Capped<SpdkDisk<'static, Scripted>>) {
    gate::unit(stop_asked, UNIT_BOUND);
    stopped(drive, disk);
}

/// Hands the running driver to the drive's `contain`, as an owner does with a driver that no stop can take.
fn kept(drive: &mut Drive<'_, '_, '_, Scripted>, disk: Capped<SpdkDisk<'static, Scripted>>) {
    Device::<LinuxPlatform>::contain(drive, disk);
    exact_child::report(&format!("kept, the drive marked: {}", drive.unstopped));
}

/// An unwind over the running driver that the frame above it catches, as the product's incarnation catches
/// one: the driver drops with the unwind, the answer goes up as a value, and nothing marks the drive.
fn caught(drive: &mut Drive<'_, '_, '_, Scripted>, disk: Capped<SpdkDisk<'static, Scripted>>) {
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _disk = disk;
        panic!("the span over a running driver unwinds");
    }));
    let caught = unwound.is_err();
    exact_child::report(&format!("caught an unwind: {caught}, the drive marked: {}", drive.unstopped));
}

/// A panic over the running driver under the guard that aborts on an unwind, as the gated reading's inner
/// frame holds one.
fn guarded(_: &mut Drive<'_, '_, '_, Scripted>, disk: Capped<SpdkDisk<'static, Scripted>>) {
    let _disk = disk;
    let _guard = AbortOnUnwind;
    panic!("the guarded span over a running driver panics");
}

/// The owner's stop request as its unit's manager sends it: `SIGTERM`, to the process.
fn terminated() {
    // SAFETY: `getpid` and `kill` take no pointer, and the signal goes to this process alone.
    let sent = unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
    assert_eq!(sent, 0, "the child's own SIGTERM");
}

/// What an owner does around its serving: the gate's handler takes the signals whose default action stands,
/// the owner's own handler of the stop request takes its place over it, a stop request reaches that handler,
/// and its drop puts the gate's back.
fn served() {
    exact_child::default_action(libc::SIGTERM);
    gate::signalled().unwrap();
    let (serving, _) = super::binding::serving();
    terminated();
    let until = Instant::now() + Duration::from_secs(10);
    while !crate::net::serving::Serving::requested() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let requested = crate::net::serving::Serving::requested();
    exact_child::report(&format!("the serving took a stop request: {requested}"));
    drop(serving);
}

/// A `SIGTERM` behind the serving, over the running driver that an owner kept.
fn terminated_over_a_kept_driver(
    drive: &mut Drive<'_, '_, '_, Scripted>,
    disk: Capped<SpdkDisk<'static, Scripted>>,
) {
    served();
    kept(drive, disk);
    terminated();
    std::thread::sleep(DEADLINE);
}

/// A `SIGTERM` behind the serving and behind a stop that is shown.
fn terminated_behind_a_shown_stop(
    drive: &mut Drive<'_, '_, '_, Scripted>,
    disk: Capped<SpdkDisk<'static, Scripted>>,
) {
    served();
    stopped(drive, disk);
    terminated();
    std::thread::sleep(DEADLINE);
}

/// A directory at the stop mark's name, which no lay replaces, and the running driver kept as [`kept`] keeps
/// it.
fn kept_with_the_mark_s_name_taken(
    drive: &mut Drive<'_, '_, '_, Scripted>,
    disk: Capped<SpdkDisk<'static, Scripted>>,
) {
    std::fs::create_dir(drive.lock.state_dir().join(UNSTOPPED)).unwrap();
    kept(drive, disk);
}

/// The body of the child whose attach is turned down behind its lease, over the cell's own rig: the bind step
/// leaves its device counted in the registration and answers an error, as a configure does that is refused
/// and whose rollback keeps the controller. The connect module then parks the thread, which tells `parked`
/// from that module's hook.
fn refused_with_its_lease_kept() {
    let scratch = Scratch::new();
    let state = scratch.path().to_owned();
    std::mem::forget(scratch);
    gate::armed().unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    custody_begun(&state, BOOT, false).unwrap();
    let platform = TestPlatform::heap(4096);
    let log = platform.log();
    let plan = plan();
    let arena = plan.shape.arena(platform);
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let none = std::collections::VecDeque::new();
    let mut rig = super::device_tests::rig_under(&lock, &env, &arena, &plan, own, none);
    exact_child::report(&format!("state {}", state.display()));
    for (base, len) in log.mapped() {
        exact_child::report(&format!("arena {base:x} {len:x}"));
    }
    crate::storage::device::spdk::connect::HELD
        .set(Some(Box::new(|_: &str| exact_child::report("parked"))));
    let started = rig.start_gated_by(
        |env, arena, _| Ok(crate::native::registration_tests::registered(env, arena)),
        |_, _, registration, _, _, _| {
            std::mem::forget(registration.device_attached());
            Err(crate::storage::SpdkAttachError::Connect)
        },
    );
    exact_child::report(&format!("returned {}", started.is_err()));
}

/// The body of the child that holds a drive for two ranges. The count rises once, for the controller, ahead
/// of the holder's attach, as the drive's split raises it. Each range then shows its proof: a lease of a range
/// on a registration of its owner's, drained, which that registration takes, and which the rig's line at a
/// range's proof answers. The holder's own stop is not shown, and the holder keeps its drive and its
/// registration as it does behind a close that kept them. The tenure then ends with no rig marked.
fn held_for_two_ranges() {
    use crate::native::RangeTenure;
    use crate::native::registration_tests::registered;
    let scratch = Scratch::new();
    let state = scratch.path().to_owned();
    std::mem::forget(scratch);
    gate::armed().unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    custody_begun(&state, BOOT, false).unwrap();
    gate::named(1);
    let platform = TestPlatform::heap(4096);
    let log = platform.log();
    let arena = plan().shape.arena(platform);
    let env = crate::native::Environment::detached();
    let mut registration = registered(&env, &arena);
    SCRIPT.take();
    gate::attaching();
    let disk = SpdkDisk::<Scripted>::scripted_leased("scripted:gate", limits(4), &mut registration);
    exact_child::report(&format!("state {}", state.display()));
    for (base, len) in log.mapped() {
        exact_child::report(&format!("arena {base:x} {len:x}"));
    }
    let owners: Vec<_> = (0..2).map(|_| plan().shape.arena(TestPlatform::heap(4096))).collect();
    for (range, owner) in owners.iter().enumerate() {
        let mut registration = registered(&env, owner);
        let tenure = RangeTenure { range, tenure: 1 };
        let proof = registration.range_attached(tenure).drained(tenure);
        let shown = super::lent::proven(Some(&proof));
        let taken = registration.device_stopped(proof).is_ok();
        let left = registration.devices();
        exact_child::report(&format!("range {range}: shown {shown:?}, taken {taken}, left {left}"));
        std::mem::forget(registration);
    }
    let counted = registration.devices();
    exact_child::report(&format!("the holder's registration counts {counted}"));
    std::mem::forget((disk, registration, owners));
    let stopped = tenure_stopped_by(true, (env, arena), |pair| {
        finish_by(pair, |env| {
            drop(env);
            Ok(())
        })
    });
    exact_child::report(&format!("ended {stopped:?}"));
    if matches!(stopped, Stopped::Unproven(_)) {
        let custody = (1, Some(BOOT.to_owned()), false);
        let _ = yielded(&state, custody, stopped, lock, |_| Ok(()), |_| ());
    }
}

/// The processors that a line `Cpus_allowed_list` of a thread's status names.
fn listed(list: &str) -> Vec<u32> {
    let span = |part: &str| {
        let (from, to) = part.split_once('-').unwrap_or((part, part));
        let number = |text: &str| text.trim().parse::<u32>().expect("a processor's number");
        number(from)..=number(to)
    };
    list.trim().split(',').flat_map(span).collect()
}

/// The processors of the thread of this process whose name is `name`, as the kernel states them.
fn processors_of(name: &str) -> Option<Vec<u32>> {
    let tasks = std::fs::read_dir("/proc/self/task").ok()?;
    let task = (tasks.flatten()).find(|task| {
        let comm = std::fs::read_to_string(task.path().join("comm"));
        comm.is_ok_and(|comm| comm.trim_end() == name)
    })?;
    let status = std::fs::read_to_string(task.path().join("status")).ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix("Cpus_allowed_list:"))?;
    Some(listed(line))
}

/// The body of the child that attaches with no gate: it raises the count as an attach line does, and tells
/// what the process then holds of a gate.
fn attached_with_no_gate() {
    gate::attaching();
    let (live, thread) = (gate::live(), processors_of("cell-gate").is_some());
    let handled = gate::holds(libc::SIGTERM);
    exact_child::report(&format!("live {live}, the gate's thread {thread}, the gate's handler {handled}"));
}

/// The body of the child that makes the gate's thread as a start does: ahead of the seat that the library's
/// start gives its caller. The child names the processor it runs on as the owner's, makes the thread, seats
/// itself on that processor alone, arms the gate, and tells the processors it had and those of the thread.
fn threaded_ahead_of_the_owner_s_seat() {
    let size = size_of::<libc::cpu_set_t>();
    // SAFETY: all-zero bytes are a valid `cpu_set_t` of `size` bytes, which the read fills for this thread and
    // the write gives it, with the one processor the thread runs on; `sched_getcpu` takes no argument.
    let (owner, had) = unsafe {
        let mut had: libc::cpu_set_t = std::mem::zeroed();
        assert_eq!(libc::sched_getaffinity(0, size, &raw mut had), 0);
        let owner = u32::try_from(libc::sched_getcpu()).expect("the processor of this thread");
        (owner, libc::CPU_COUNT(&had))
    };
    gate::threaded(Some(owner)).unwrap();
    // SAFETY: as above; the set holds `owner`, a processor of this thread.
    unsafe {
        let mut seat: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(owner as usize, &mut seat);
        assert_eq!(libc::sched_setaffinity(0, size, &raw const seat), 0);
    }
    gate::armed().unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let settled = |own: &Option<Vec<u32>>| own.as_ref().is_some_and(|own| !own.contains(&owner) || had == 1);
    let mut own = processors_of("cell-gate");
    while !settled(&own) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
        own = processors_of("cell-gate");
    }
    let own = own.expect("the gate's thread");
    let on = own.contains(&owner);
    exact_child::report(&format!("had {had}: the thread has {}, the owner's among them: {on}", own.len()));
}

fn id(name: &str) -> String {
    format!("{TESTS}::{name}")
}

/// Runs `body` where this process is the child of the case `name`, and tells the caller so.
fn is_child(name: &str, body: fn()) -> bool {
    let id = id(name);
    let child = exact_child::is_child(&id);
    if child {
        crate::exact_child::run(&id, DEADLINE, body);
    }
    child
}

/// A child under its case's supervision, with the socket that stands in for the unit's manager.
struct Supervised {
    scratch: Scratch,
    child: ExactChild,
    manager: std::os::unix::net::UnixDatagram,
    reports: Vec<String>,
}

/// What a case read of its child: its report lines, the asks that reached the manager's socket, its state
/// directory, and its standard error where the case ended it.
struct Read {
    reports: Vec<String>,
    heard: Vec<String>,
    state: PathBuf,
    stderr: Vec<String>,
}

/// Starts the child of the case `name` with a scratch directory of its own as its home and its temporary
/// directory, and with the manager's socket named to it.
fn supervised(name: &str) -> Supervised {
    let id = id(name);
    let scratch = Scratch::new();
    let root = scratch.path().as_os_str().to_owned();
    let notify = scratch.path().join(MANAGER);
    let manager = std::os::unix::net::UnixDatagram::bind(&notify).unwrap();
    manager.set_nonblocking(true).unwrap();
    let env = [
        ("HOME", root.as_os_str()),
        ("TMPDIR", root.as_os_str()),
        (super::extend::NOTIFY_SOCKET, notify.as_os_str()),
    ];
    let child = crate::exact_child::ExactChild::spawn(&id, &env)
        .unwrap_or_else(|error| panic!("spawn {id}: {error}"));
    Supervised {
        scratch,
        child,
        manager,
        reports: Vec::new(),
    }
}

impl Supervised {
    /// Takes the child's report lines for a twentieth of a second.
    fn listen(&mut self) {
        let until = Instant::now() + Duration::from_millis(50);
        while let Some(line) = self.child.next_report(until) {
            self.reports.push(line);
        }
    }

    fn state(&self) -> Option<PathBuf> {
        let told = self.reports.iter().find_map(|line| line.strip_prefix("state "));
        told.map(PathBuf::from)
    }

    fn heard(&self) -> Vec<String> {
        let (mut heard, mut bytes) = (Vec::new(), [0u8; 64]);
        while let Ok(read) = self.manager.recv(&mut bytes) {
            heard.push(String::from_utf8_lossy(&bytes[..read]).into_owned());
        }
        heard
    }
}

/// What tells a case that its child stands: the record `cell-parked` in the child's state directory, which the
/// gate's thread writes behind a stand and behind a stop that runs long, or a report line of the child.
#[derive(Clone, Copy)]
enum Sign {
    Parked,
    Told(&'static str),
}

/// Supervises the child of the case `name` until `sign`, then reads that the child stands with every mapping
/// of its arena and with its owner lock, ends it, and reads its standard error: the child was ended by the
/// case's kill alone, and the lines of a stand on its standard error are `lines`. `ahead` runs once the child
/// has told its tenure's end, ahead of the wait for `sign`. The scratch is returned with what was read, since
/// the child's state directory stands there.
fn stands(name: &str, sign: Sign, lines: &[&str], ahead: impl FnOnce(&Path)) -> (Read, Scratch) {
    let mut supervised = supervised(name);
    let until = Instant::now() + DEADLINE;
    let mut ahead = Some(ahead);
    let stood = loop {
        supervised.listen();
        let state = supervised.state();
        let ended = (supervised.reports.iter()).any(|line| line.starts_with("ended "));
        if ended
            && let Some(state) = &state
            && let Some(ahead) = ahead.take()
        {
            ahead(state);
        }
        let stood = match sign {
            Sign::Parked => state.is_some_and(|state| state.join(gate::PARKED).exists()),
            Sign::Told(line) => supervised.reports.iter().any(|told| told == line),
        };
        if stood || Instant::now() >= until {
            break stood;
        }
    };
    let state = supervised.state();
    let maps = std::fs::read_to_string(format!("/proc/{}/maps", supervised.child.id()));
    let locked = state.as_ref().map(|state| OwnerLock::acquire(state).map(drop));
    let heard = supervised.heard();
    let Supervised {
        scratch,
        child,
        reports,
        ..
    } = supervised;
    let outcome = child.kill();
    assert!(stood, "the child gave no sign of a stand: {reports:#?}\n{outcome:?}");
    let Outcome::Crashed { signal, stderr, .. } = &outcome else {
        panic!("the child ended ahead of the case's kill: {outcome:?}");
    };
    assert_eq!(*signal, libc::SIGKILL, "{outcome:?}");
    let state = state.expect("the child told its state directory");
    let locked = locked.expect("a state directory").map_err(|error| error.kind());
    assert_eq!(
        locked,
        Err(std::io::ErrorKind::WouldBlock),
        "the child that stands holds its owner lock"
    );
    let maps = maps.expect("the mappings of a child that stands");
    let spans: Vec<(usize, usize)> = (maps.lines())
        .filter_map(|line| line.split(' ').next()?.split_once('-'))
        .map(|(from, to)| {
            let address = |text| usize::from_str_radix(text, 16).expect("an address");
            (address(from), address(to))
        })
        .collect();
    let arena: Vec<(usize, usize)> = (reports.iter())
        .filter_map(|line| line.strip_prefix("arena ")?.split_once(' '))
        .map(|(base, len)| {
            let hex = |text| usize::from_str_radix(text, 16).expect("a hexadecimal number");
            (hex(base), hex(len))
        })
        .collect();
    assert!(!arena.is_empty(), "the child told no mapping of its arena");
    for (base, len) in arena {
        let within = |&(from, to): &(usize, usize)| from <= base && base + len <= to;
        assert!(
            spans.iter().any(within),
            "the child that stands holds no mapping over {base:x}, {len:x} bytes long:\n{maps}"
        );
    }
    let stood: Vec<&str> = (stderr.iter())
        .filter_map(|line| line.strip_suffix(HELD)?.strip_prefix("kestrike: "))
        .collect();
    assert_eq!(stood, lines, "{outcome:?}");
    let read = Read {
        reports,
        heard,
        state,
        stderr: stderr.clone(),
    };
    (read, scratch)
}

/// Supervises the child of the case `name` to its own end, which a passing one-case run is, and returns what
/// the child told and what reached the manager's socket. The scratch is returned with it, since the child's
/// state directory stands there.
fn ends(name: &str) -> (Read, Scratch) {
    let mut supervised = supervised(name);
    let until = Instant::now() + DEADLINE;
    while supervised.reports.iter().all(|line| !line.starts_with("ended ")) && Instant::now() < until {
        supervised.listen();
    }
    let Supervised {
        scratch,
        child,
        manager,
        mut reports,
    } = supervised;
    let (outcome, stderr) = child.finish_observed(Instant::now() + DEADLINE);
    let Outcome::Completed { reports: told } = &outcome else {
        panic!("the child did not end by itself: {outcome:?}");
    };
    reports.clone_from(told);
    let (mut heard, mut bytes) = (Vec::new(), [0u8; 64]);
    while let Ok(read) = manager.recv(&mut bytes) {
        heard.push(String::from_utf8_lossy(&bytes[..read]).into_owned());
    }
    let told = reports.iter().find_map(|line| line.strip_prefix("state "));
    let state = PathBuf::from(told.expect("the child told its state directory"));
    let read = Read {
        reports,
        heard,
        state,
        stderr,
    };
    (read, scratch)
}

/// What the stop mark and the record `cell-parked` of `state` hold behind a stand: the mark holds the child's
/// boot, so that the next start's read of it turns the directory down, and the record names that boot, the
/// start and `why`, so that a command's cut over the directory says who stands there.
fn laid(state: &Path, why: &str) {
    let mark = std::fs::read(state.join(UNSTOPPED)).expect("the stop mark");
    assert_eq!(mark, BOOT.as_bytes(), "the stop mark holds the boot");
    let refused = marked(state, BOOT).expect_err("the next start's read of the mark");
    assert!(refused.contains("unproven in this boot"), "{refused}");
    let record = std::fs::read_to_string(state.join(gate::PARKED)).expect("the record");
    let written = format!("{{\"boot_id\":\"{BOOT}\",\"ordinal\":1,\"park\":\"{why}\"}}\n");
    assert_eq!(record, written);
    let sentence = gate::parked(state, || Some(BOOT.to_owned())).expect("the record names the boot");
    let opens = "the owner of start 1 stands over a stop that is not shown";
    assert!(sentence.starts_with(opens), "{sentence}");
    let other = "0f0e0d0c-0b0a-4908-8706-0504030201ff";
    assert_eq!(gate::parked(state, || Some(other.to_owned())), None, "another boot");
    assert_eq!(gate::parked(state, || None), None, "a boot that is not read");
}

/// The record's word where the process stands, and where a stop that the owner took runs long.
const STANDS: &str = "the process stands at its end: a controller of it is not shown stopped";
const RUNS_LONG: &str =
    "a stop ran past half of the unit's stop bound with a controller not shown stopped";
/// The ask that the child's unit bound gives.
const ASK: &str = "EXTEND_TIMEOUT_USEC=1500000";

fn told(read: &Read, line: &str) {
    assert!(
        read.reports.iter().any(|told| told == line),
        "{line}: {:#?}",
        read.reports
    );
}

/// A controller still short of stopped at the end of the patience: the drive's stop answers its cut
/// `driver-stop`, the tenure ends as an unproven one, and the process stands at its end with its arena and its
/// lock, behind one line. The case turns down a process that goes on to its end there, where its pages return to the
/// kernel while the controller may still write them.
#[test]
fn a_patience_that_ends_leaves_the_process_standing_at_its_end() {
    const NAME: &str = "a_patience_that_ends_leaves_the_process_standing_at_its_end";
    if is_child(NAME, || tenured(unstopped, stopped, true)) {
        return;
    }
    let (read, _scratch) = stands(NAME, Sign::Parked, &[AT_ITS_END], |_| ());
    told(&read, "stopped Err(Cut { what: \"driver-stop\", unproven: false })");
    told(&read, "ended Unproven(\"a driver's stop is unproven\")");
    laid(&read.state, STANDS);
    assert_eq!(read.heard, Vec::<String>::new(), "no unit, so no ask");
}

/// A stopped driver that gives no stop proof: the stop answers its cut `stop-proof`, and the process stands
/// at its end. The case turns down a count that is taken back where the loop ends and not at the proof.
#[test]
fn a_stop_with_no_proof_leaves_the_process_standing_at_its_end() {
    const NAME: &str = "a_stop_with_no_proof_leaves_the_process_standing_at_its_end";
    if is_child(NAME, || tenured(proofless, stopped, true)) {
        return;
    }
    let (read, _scratch) = stands(NAME, Sign::Parked, &[AT_ITS_END], |_| ());
    told(&read, "stopped Err(Cut { what: \"stop-proof\", unproven: false })");
    laid(&read.state, STANDS);
}

/// A running driver that no stop took, kept as an owner keeps one: `contain` marks the drive and returns, and
/// the process stands at its end. The case turns down a gate that asks the drive's bit, which a keeper that sets
/// none would pass, and a process that ends over a controller that nobody asked to stop.
#[test]
fn a_driver_that_no_stop_took_leaves_the_process_standing_at_its_end() {
    const NAME: &str = "a_driver_that_no_stop_took_leaves_the_process_standing_at_its_end";
    if is_child(NAME, || tenured(running, kept, true)) {
        return;
    }
    let (read, _scratch) = stands(NAME, Sign::Parked, &[AT_ITS_END], |_| ());
    told(&read, "kept, the drive marked: true");
    laid(&read.state, STANDS);
}

/// A first ask that does not come back: the process stands in that call, and once the owner's stop is half
/// the unit's bound old the gate's thread asks the manager for more time, lays the stop mark and writes the
/// record. The case turns down a thread that waits for a stand that a call which never returns cannot reach.
#[test]
fn a_first_ask_that_does_not_come_back_gets_the_mark_the_record_and_the_time() {
    const NAME: &str = "a_first_ask_that_does_not_come_back_gets_the_mark_the_record_and_the_time";
    if is_child(NAME, || tenured(unanswering, stopped_in_a_unit, true)) {
        return;
    }
    let (read, _scratch) = stands(NAME, Sign::Parked, &[], |_| ());
    laid(&read.state, RUNS_LONG);
    assert!(!read.heard.is_empty(), "the manager heard no ask");
    assert!(read.heard.iter().all(|ask| ask == ASK), "{:?}", read.heard);
    assert!(read.reports.iter().all(|line| !line.starts_with("stopped ")));
}

/// An attach that is turned down behind its lease, over the cell's own rig: the connect module parks the
/// thread in place, with the process's count raised ahead of the attach. The case turns down a
/// start that answers the refusal while a controller stays attached.
#[test]
fn an_attach_turned_down_with_its_lease_kept_stands_in_the_connect_module_s_park() {
    const NAME: &str =
        "an_attach_turned_down_with_its_lease_kept_stands_in_the_connect_module_s_park";
    if is_child(NAME, refused_with_its_lease_kept) {
        return;
    }
    let kept = "the refused attach kept the controller attached";
    let (read, _scratch) = stands(NAME, Sign::Told("parked"), &[kept], |_| ());
    assert!(read.reports.iter().all(|line| !line.starts_with("returned ")));
}

/// An unwind over a running driver that a frame above it catches: the answer goes up as a value and marks no
/// drive, the tenure's end asks the gate and keeps its environment and its arena, and the process stands at its
/// end. The case turns down a guard that reads whether its own frame unwinds, which a caught unwind never
/// shows it, and a teardown that asks the drive's own bit alone, under which the arena goes while the driver
/// runs.
#[test]
fn an_unwind_that_is_caught_over_a_running_driver_leaves_the_process_standing_at_its_end() {
    const NAME: &str =
        "an_unwind_that_is_caught_over_a_running_driver_leaves_the_process_standing_at_its_end";
    if is_child(NAME, || tenured(running, caught, true)) {
        return;
    }
    let (read, _scratch) = stands(NAME, Sign::Parked, &[AT_ITS_END], |_| ());
    told(&read, "caught an unwind: true, the drive marked: false");
    laid(&read.state, STANDS);
}

/// A panic over a running driver under the guard that aborts on an unwind, as the gated reading's inner frame
/// holds one: the handler of the abort stands, behind its one line, and the gate's thread lays the mark and
/// writes the record. The case turns down a gate with no handler of the abort, under which the process ends at
/// once and its pages return.
#[test]
fn an_abort_under_the_inner_guard_leaves_the_process_standing_at_its_abort() {
    const NAME: &str = "an_abort_under_the_inner_guard_leaves_the_process_standing_at_its_abort";
    if is_child(NAME, || tenured(running, guarded, true)) {
        return;
    }
    let (read, _scratch) = stands(NAME, Sign::Parked, &[AT_ITS_ABORT], |_| ());
    laid(&read.state, STANDS);
    assert!(read.reports.iter().all(|line| !line.starts_with("ended ")));
}

/// A call for memory that is turned down behind the first ask: the allocation's failure aborts, and the
/// handler of the abort stands. The case turns down a road on which such a failure ends the process.
#[test]
fn a_call_for_memory_turned_down_behind_the_ask_leaves_the_process_standing_at_its_abort() {
    const NAME: &str =
        "a_call_for_memory_turned_down_behind_the_ask_leaves_the_process_standing_at_its_abort";
    if is_child(NAME, || tenured(starved, stopped, true)) {
        return;
    }
    let (read, _scratch) = stands(NAME, Sign::Parked, &[AT_ITS_ABORT], |_| ());
    laid(&read.state, STANDS);
    assert!(read.reports.iter().all(|line| !line.starts_with("stopped ")));
}

/// A stop that is shown and whose undo then fails: the drive is marked and the tenure ends as an unproven one,
/// with the mark written, and the process ends by itself, since its controller is shown stopped.
/// The case turns down a gate that asks the drive's bit, under which this process would stand.
#[test]
fn a_proven_stop_whose_undo_fails_lets_the_process_end() {
    const NAME: &str = "a_proven_stop_whose_undo_fails_lets_the_process_end";
    if is_child(NAME, || tenured(running, stopped, false)) {
        return;
    }
    let (read, _scratch) = ends(NAME);
    told(&read, "stopped Err(Cut { what: \"unregister\", unproven: false })");
    told(&read, "ended Unproven(\"a driver's stop is unproven\")");
    let mark = std::fs::read(read.state.join(UNSTOPPED)).expect("the stop mark");
    assert_eq!(mark, BOOT.as_bytes(), "the unproven end wrote the mark");
    assert!(!read.state.join(gate::PARKED).exists(), "no stand, so no record");
    let stood = read.stderr.iter().filter(|line| line.ends_with(HELD)).count();
    assert_eq!(stood, 0, "{:#?}", read.stderr);
}

/// A `SIGTERM` that reaches the process behind its serving, over a controller that is not shown stopped: the
/// owner's own handler took the stop request of the serving, its drop put the gate's handler back, and that
/// handler stands, behind its one line, with the arena and the owner lock. The gate's thread lays the mark and
/// writes the record. The case turns down a gate that leaves the signal its default action behind the serving,
/// under which the process ends there and its pages return.
#[test]
fn a_sigterm_behind_the_serving_over_a_live_controller_leaves_the_process_standing() {
    const NAME: &str = "a_sigterm_behind_the_serving_over_a_live_controller_leaves_the_process_standing";
    if is_child(NAME, || tenured(running, terminated_over_a_kept_driver, true)) {
        return;
    }
    let (read, _scratch) = stands(NAME, Sign::Parked, &[AT_A_SIGNAL], |_| ());
    told(&read, "the serving took a stop request: true");
    told(&read, "kept, the drive marked: true");
    laid(&read.state, STANDS);
    assert!(read.reports.iter().all(|line| !line.starts_with("ended ")));
}

/// The same `SIGTERM` with no controller that may be live: the handler sets the default action again and
/// raises the signal, so the process ends by `SIGTERM`, as it does with no gate. The case turns down a handler
/// that stands, returns or exits there, each of which gives the process another end than the signal's.
#[test]
fn a_sigterm_behind_the_serving_with_nothing_live_ends_the_process_by_that_signal() {
    const NAME: &str = "a_sigterm_behind_the_serving_with_nothing_live_ends_the_process_by_that_signal";
    if is_child(NAME, || tenured(running, terminated_behind_a_shown_stop, true)) {
        return;
    }
    let Supervised { child, .. } = supervised(NAME);
    let (outcome, _) = child.finish_observed(Instant::now() + DEADLINE);
    let Outcome::Crashed { signal, stdout, stderr } = &outcome else {
        panic!("the child did not end by a signal: {outcome:?}");
    };
    assert_eq!(*signal, libc::SIGTERM, "{outcome:?}");
    let told = |line: &str| stdout.iter().any(|told| told.ends_with(line));
    assert!(told("the serving took a stop request: true"), "{outcome:?}");
    assert!(told("stopped Ok(())"), "{outcome:?}");
    let stood = stderr.iter().filter(|line| line.ends_with(HELD)).count();
    assert_eq!(stood, 0, "{outcome:?}");
}

/// A drive whose every range has shown its proof and whose holder's stop has not: a range's proof says that
/// the range's own commands are drained, and the controller is the holder's. The count rose once, for the
/// controller, and no range's proof takes it back, so the tenure's end keeps the environment and the arena and
/// the process stands at its end. The case turns down a count that falls at a range's proof, under which the
/// arena goes and the process ends while the controller runs.
#[test]
fn a_drive_whose_ranges_all_showed_their_proofs_stands_until_the_holder_s_own_stop_is_shown() {
    const NAME: &str =
        "a_drive_whose_ranges_all_showed_their_proofs_stands_until_the_holder_s_own_stop_is_shown";
    if is_child(NAME, held_for_two_ranges) {
        return;
    }
    let (read, _scratch) = stands(NAME, Sign::Parked, &[AT_ITS_END], |_| ());
    told(&read, "range 0: shown Ok(()), taken true, left 0");
    told(&read, "range 1: shown Ok(()), taken true, left 0");
    told(&read, "the holder's registration counts 1");
    told(&read, "ended Unproven(\"a driver's stop is unproven\")");
    laid(&read.state, STANDS);
}

/// The gate's thread is made ahead of the seat that the library's start gives its caller, and leaves the
/// owner's processor out of its own: it has each other processor that the process had, so it does not wake on
/// the owner's. The case turns down a thread that is made behind that seat, which has the owner's processor
/// alone and wakes there.
#[test]
fn the_gate_s_thread_keeps_off_the_owner_s_processor() {
    const NAME: &str = "the_gate_s_thread_keeps_off_the_owner_s_processor";
    if is_child(NAME, threaded_ahead_of_the_owner_s_seat) {
        return;
    }
    let Supervised { child, .. } = supervised(NAME);
    let (outcome, _) = child.finish_observed(Instant::now() + DEADLINE);
    let Outcome::Completed { reports } = &outcome else {
        panic!("the child did not end by itself: {outcome:?}");
    };
    let told = reports.iter().find_map(|line| line.strip_prefix("had ")).expect("the child's line");
    let had: usize = told.split(':').next().and_then(|had| had.parse().ok()).expect("a count");
    if had == 1 {
        eprintln!("skipped: the process has one processor, which is the owner's");
        return;
    }
    let kept = format!("{had}: the thread has {}, the owner's among them: false", had - 1);
    assert_eq!(told, kept);
}

/// In a process whose gate is not armed an attach counts nothing and goes on: the count stays at zero, no
/// thread of the gate is made, no signal has the gate's handler, and the process ends by itself. A process that
/// builds the cell's rig over an environment of another start is such a one. The case turns down a gate that
/// arms itself at the first attach, which would make its thread behind the library's start and so on the
/// owner's processor.
#[test]
fn an_attach_in_a_process_with_no_armed_gate_counts_nothing_and_goes_on() {
    const NAME: &str = "an_attach_in_a_process_with_no_armed_gate_counts_nothing_and_goes_on";
    if is_child(NAME, attached_with_no_gate) {
        return;
    }
    let Supervised { child, .. } = supervised(NAME);
    let (outcome, _) = child.finish_observed(Instant::now() + DEADLINE);
    let Outcome::Completed { reports } = &outcome else {
        panic!("the child did not end by itself: {outcome:?}");
    };
    let told = "live false, the gate's thread false, the gate's handler false";
    assert!(reports.iter().any(|line| line == told), "{reports:#?}");
}

/// A stop mark whose first lay fails, since a directory stands at its name: the gate's thread says so once and
/// lays the mark again until it stands, and writes the record only behind it. The case turns down a lay that
/// is tried once, behind which a later end of the process would leave a directory that the next start takes.
#[test]
fn a_stop_mark_whose_first_lay_fails_is_laid_again_until_it_stands() {
    const NAME: &str = "a_stop_mark_whose_first_lay_fails_is_laid_again_until_it_stands";
    if is_child(NAME, || tenured(running, kept_with_the_mark_s_name_taken, true)) {
        return;
    }
    let freed = |state: &Path| {
        std::thread::sleep(Duration::from_millis(2_500));
        assert!(!state.join(gate::PARKED).exists(), "the record stands ahead of the mark");
        std::fs::remove_dir(state.join(UNSTOPPED)).unwrap();
    };
    let (read, _scratch) = stands(NAME, Sign::Parked, &[AT_ITS_END], freed);
    laid(&read.state, STANDS);
    let again = "writes the mark again";
    let said = read.stderr.iter().filter(|line| line.contains(again)).count();
    assert_eq!(said, 1, "{:#?}", read.stderr);
}

/// A stop that is shown only once the gate's thread has asked the manager for more time: the cycle ends as a
/// cut, since the manager would have ended that owner at its bound, and the process ends by itself. The case
/// turns down a late stop that counts as a clean one.
#[test]
fn a_stop_shown_behind_the_first_ask_to_the_manager_ends_the_cycle_as_a_cut() {
    const NAME: &str = "a_stop_shown_behind_the_first_ask_to_the_manager_ends_the_cycle_as_a_cut";
    if is_child(NAME, || tenured(slow, stopped_in_a_unit, true)) {
        return;
    }
    let (read, _scratch) = ends(NAME);
    told(&read, "stopped Ok(())");
    let cut = "the unit's manager was asked for more time ahead of the shown stop";
    told(&read, &format!("ended Unfinished({cut:?})"));
    assert!(!read.heard.is_empty(), "the manager heard no ask");
    assert!(read.heard.iter().all(|ask| ask == ASK), "{:?}", read.heard);
}

/// A stop that is shown ahead of half the unit's stop bound: the cycle ends clean, and the manager hears
/// nothing. The case turns down a thread that asks at the owner's stop, or at the first ask of a controller.
#[test]
fn a_stop_shown_ahead_of_half_the_unit_s_bound_sends_the_manager_nothing() {
    const NAME: &str = "a_stop_shown_ahead_of_half_the_unit_s_bound_sends_the_manager_nothing";
    if is_child(NAME, || tenured(running, stopped_in_a_unit, true)) {
        return;
    }
    let (read, _scratch) = ends(NAME);
    told(&read, "stopped Ok(())");
    told(&read, "ended Clean");
    assert_eq!(read.heard, Vec::<String>::new());
    assert!(!read.state.join(gate::PARKED).exists());
    assert!(!read.state.join(UNSTOPPED).exists());
}

/// The text of `source` with no white space and no comment.
fn tokens(source: &str) -> String {
    crate::oracle::guard_tests::tokens(source).concat()
}

/// The process's count is raised ahead of five lines of the cell that attach a controller, and taken back
/// at the proof of a stop and where an attach that answered an error left no device counted: at these lines
/// and at no other. A range's proof takes nothing back. Five lines that let go of the environment or the arena
/// ask the count first. The rig's own marks stand at the places this case names, and decide nothing at the
/// gate. The case turns down a later line that attaches with the count not raised, one that takes the count
/// back on another answer than a proof of the controller's own stop, a teardown that asks a rig's bit alone,
/// and a stop of the rig that parks or answers no cut of its three.
#[test]
fn the_count_is_raised_ahead_of_each_attach_and_taken_back_at_a_proof_alone() {
    let device = tokens(include_str!("device.rs"));
    let attach = "letleased=registration.devices();super::gate::attaching();\
                  letattached=attach_or_hold(&mutregistration,|registration|{";
    let left = "Err(error)=>{ifregistration.devices()==leased{super::gate::unattached();}";
    let proof = "letstopped=disk.stop_proof().ok_or_else(||Cut::new(\"\"))?;super::gate::shown();";
    for line in [attach, left, proof] {
        assert_eq!(device.matches(line).count(), 1, "{line}");
    }
    let owner = tokens(include_str!("../gated/owner.rs"));
    let attach = "letleased=registration.devices();gate::attaching();\
                  letended=matchconnect(&rig.host.0,lock,&mutregistration){";
    let left = "Err(ConnectError::Attach(error))=>{ifregistration.devices()==leased{gate::unattached();}";
    for line in [attach, left] {
        assert_eq!(owner.matches(line).count(), 1, "{line}");
    }
    let shipped = tokens(include_str!("shipped.rs"));
    let lines = [
        "letleased=registration.devices();super::gate::attaching();\
         letattached=withheld::Pending::attach(host,lock,registration,config,mappings,claimed);\
         ifattached.is_err()&&registration.devices()==leased{super::gate::unattached();}",
        "letleased=registration.devices();super::gate::attaching();\
         letconnected:SingleConnected<SpdkDisk<'l,N>>=matchkept{",
        "letOk(record)=LocalSource::local(lock)else{super::gate::unattached();",
        "if(self.registration.as_ref()).is_some_and(|held|held.devices()==leased){super::gate::unattached();}",
        "letstopped=disk.stop_proof().ok_or_else(||Cut::new(\"\"))?;super::gate::shown();",
        "(stopped.proof().ok_or_else(||Cut::new(\"\"))).inspect(|_|super::gate::shown())",
    ];
    for line in lines {
        assert_eq!(shipped.matches(line).count(), 1, "{line}");
    }
    let lent = tokens(include_str!("lent.rs"));
    let lines = [
        "letleased=registration.devices();super::gate::attaching();\
         letattached=DriveStage::<TestPlatform,_>::attach(stage,registration);\
         ifattached.is_err()&&registration.devices()==leased{super::gate::unattached();}",
        "letproof=proof.map_err(|why|said(\"\",&why))?;super::gate::shown();",
        "Closed::Released{..}=>{super::gate::shown();(Ok(served),End::Whole)}",
    ];
    for line in lines {
        assert_eq!(lent.matches(line).count(), 1, "{line}");
    }
    let range = "pub(super)fnproven(proof:Option<&DeviceStopped>)->Result<(),Cut>{\
                 matchproof{Some(_)=>Ok(()),None=>Err(Cut::unproven(\"\")),}}";
    assert_eq!(lent.matches(range).count(), 1, "a range's proof takes nothing back");
    let commands = tokens(include_str!("commands.rs"));
    let measure = tokens(include_str!("measure.rs"));
    let asks = [
        (&commands, "if!idle||super::gate::live(){std::mem::forget(pair);"),
        (&measure, "if!idle||super::gate::live(){std::mem::forget((env,arena));"),
        (&shipped, "ifdrive.unstopped||super::gate::live(){*unstopped=true;std::mem::forget((arena,storage));"),
        (&device, "ifsuper::gate::live(){std::mem::forget(env);"),
        (&device, "ifsuper::gate::live(){std::mem::forget((env,arena));"),
    ];
    for (source, ask) in asks {
        assert_eq!(source.matches(ask).count(), 1, "{ask}");
    }
    let counts = [
        ("device.rs", &device, [1, 1, 1]),
        ("gated/owner.rs", &owner, [1, 1, 0]),
        ("shipped.rs", &shipped, [2, 3, 2]),
        ("lent.rs", &lent, [1, 1, 2]),
    ];
    for (file, source, count) in counts {
        let found = ["gate::attaching()", "gate::unattached()", "gate::shown()"]
            .map(|call| source.matches(call).count());
        assert_eq!(found, count, "{file}: the raises, the takings back of an attach, the proofs");
    }
    let marks = [
        "self.unstopped|=halted.is_err();",
        ".inspect_err(|error|self.unstopped|=error.retained)",
        "self.unstopped|=undone.is_none();",
        "self.unstopped=!rig.idle();",
    ];
    for mark in marks {
        assert_eq!(device.matches(mark).count(), 1, "{mark}");
    }
    assert_eq!(device.matches("unstopped|=").count(), 3, "the rig's marks");
    assert_eq!(device.matches("unstopped=").count(), 1, "the bench's mark");
    for mark in ["rig.unstopped|=error.retained;", "rig.unstopped|=undone.is_none();"] {
        assert_eq!(owner.matches(mark).count(), 1, "{mark}");
    }
    assert_eq!(owner.matches("unstopped|=").count(), 2, "the gated owner's marks");
    assert_eq!(owner.matches("unstopped=").count(), 1, "the gated owner's uncapped driver");
    let source = include_str!("device.rs");
    for cut in ["Cut::new(\"driver-stop\")", "Cut::new(\"stop-proof\")", "Cut::new(\"registration\")"] {
        assert_eq!(source.matches(cut).count(), 1, "{cut}");
    }
    let holds = device.matches("attach_or_hold(").count();
    assert_eq!(device.matches("hold(").count(), holds, "the rig parks nowhere itself");
}
}
