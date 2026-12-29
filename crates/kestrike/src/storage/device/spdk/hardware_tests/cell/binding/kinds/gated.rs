use std::cell::RefCell;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::super::super::super::gated::authority::{based, prepare_single_command as lay};
use super::super::super::super::gated::commands::{
    Cased, Cast, crash_alone, once, owner_of, start_with, usage, worded,
};
use super::super::super::super::gated::crash::{self, Signals, StateDir, kill_by, released_into};
use super::super::super::super::gated::instants::{Given, INSTANT, line, recorded};
use super::super::super::super::gated::owner::RESTART_PLAYED;
use super::super::super::super::gated::root::{Node, Nodes, Step, stepped_by};
use super::super::super::super::gated::zone::{Disks, Seams, looped_by};
use super::super::super::commands::{self, Kind, Owner, Var, own_euid};
use super::super::super::device::no_iommu_allowed;
use super::super::super::exercise::{
    Exercise, end_status, held, identity_serial, last_start, opening, record_name,
};
use super::super::super::inputs::{Base, Reader};
use super::super::super::measure::{Reads, Steps, clock_us, tagged};
use super::super::super::owner::{FORM, Opened};
use super::super::super::state;
use super::super::super::tools::{Printed, children_awaited, limits_as_errors};
use super::super::super::units::{Live, Stopped, Systemd, Units, prefix, shown_words};
use super::super::{Binder, Host};
use super::{KIND, Local, SERIAL, Stated, VOLUME, labelled, owned, stopping};
use crate::bind::{DeviceKind, SerialRule, identity_reach};
use crate::failover::records::Reach;

pub(super) const OWNER_CASE: &str =
    "storage::device::spdk::hardware_tests::cell::binding::kinds::gated_owner";

const NOTE: &str = "\
The shared usage text names the gated cases of kind ebs. These entries run the gated owner and the crash
exercise's commands on a local NVMe disk (kind nvme) or an st1 volume (kind hdd, with no stated serial): run
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::binding::kinds::gated_<case> --nocapture
with that text's variables, the gated guide's and the three of the kind's own entries: KESTRIKE_CELL_VOLUME,
KESTRIKE_CELL_SERIAL and KESTRIKE_CELL_KIND. The gated guide states the cases under \"The cases on a disk
that one host reaches\".";

impl Cast for Local {
    const OWNER: &'static str = OWNER_CASE;
}

pub(super) const PROCESS: &str = "process";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Process {
    pub(super) form: u64,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) ordinal: u64,
    pub(super) boot: String,
    pub(super) pid: u32,
    pub(super) started: u64,
}

pub(super) struct Stat {
    pub(super) state: String,
    pub(super) started: u64,
    pub(super) status: Option<i32>,
}

pub(super) fn stat_of(proc: &Path, pid: u32) -> Option<Stat> {
    let stat = std::fs::read_to_string(proc.join(pid.to_string()).join("stat")).ok()?;
    let (_, behind_name) = stat.rsplit_once(") ")?;
    let fields: Vec<&str> = behind_name.split_whitespace().collect();
    Some(Stat {
        state: (*fields.first()?).to_owned(),
        started: fields.get(19)?.parse().ok()?,
        status: fields.get(49).and_then(|status| status.parse().ok()),
    })
}

pub(super) fn by_kill(status: i32) -> bool {
    status & 0x7f == libc::SIGKILL
}

pub(super) fn started_at(proc: &Path, pid: u32) -> Option<u64> {
    stat_of(proc, pid).map(|stat| stat.started)
}

impl Process {
    pub(super) fn own(base: &Base, ordinal: u64, boot: &str) -> Option<Self> {
        let pid = std::process::id();
        Some(Self {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            boot: boot.to_owned(),
            pid,
            started: started_at(Path::new("/proc"), pid)?,
        })
    }

    pub(super) fn lodged(&self, dir: &Path) -> Result<(), String> {
        let name = record_name(PROCESS, self.ordinal);
        state::lodged_first(dir, &name, line(self).as_bytes())
            .map_err(|error| format!("{name}: {:?}", error.kind()))
    }

    pub(super) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Self, String> {
        let name = record_name(PROCESS, ordinal);
        let read: Option<Self> = recorded(dir, PROCESS, ordinal, base)?;
        read.ok_or_else(|| {
            format!("{name} is missing: the owner of start {ordinal} recorded no process")
        })
    }
}

const WAIT: Duration = Duration::from_millis(100);

fn described(pid: u32) -> io::Result<OwnedFd> {
    let pid = libc::pid_t::try_from(pid).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: `pidfd_open` takes the process ID and the flags by value and returns a new descriptor, closed on
    // exec, or -1.
    let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if opened < 0 {
        return Err(io::Error::last_os_error());
    }
    let descriptor = i32::try_from(opened).map_err(|_| io::ErrorKind::InvalidData)?;
    // SAFETY: `pidfd_open` returned `descriptor` to this call, so this value is its one owner.
    Ok(unsafe { OwnedFd::from_raw_fd(descriptor) })
}

fn signalled(process: &OwnedFd) -> io::Result<()> {
    let info = std::ptr::null::<libc::siginfo_t>();
    // SAFETY: `pidfd_send_signal` takes the descriptor, the signal and the flags by value and reads a null
    // `info` pointer as absent. The borrow keeps `process` open across the call.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            process.as_raw_fd(),
            libc::SIGKILL,
            info,
            0,
        )
    };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn ended_within(process: &OwnedFd, wait: Duration) -> io::Result<bool> {
    let mut polled = libc::pollfd {
        fd: process.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let millis = i32::try_from(wait.as_millis()).unwrap_or(i32::MAX);
    // SAFETY: `poll` reads and writes the one `pollfd` that `polled` holds for the call, and the borrow keeps
    // `process` open across it.
    match unsafe { libc::poll(&mut polled, 1, millis) } {
        -1 => Err(io::Error::last_os_error()),
        0 => Ok(false),
        _ => Ok(polled.revents & libc::POLLIN != 0),
    }
}

pub(super) fn wait_status(proc: &Path, pid: u32, started: u64) -> Option<i32> {
    let stat = stat_of(proc, pid).filter(|stat| stat.state == "Z" && stat.started == started);
    stat.and_then(|stat| stat.status)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Unkilled {
    Unsignalled(String),
    Unended(String),
    Other(String, String),
    Collected(String, String),
}

impl Process {
    pub(super) fn killed(
        &self,
        proc: &Path,
        boot: &str,
        (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
    ) -> Result<Option<i32>, Unkilled> {
        let (name, pid) = (record_name(PROCESS, self.ordinal), self.pid);
        let unsignalled = |why: String| Unkilled::Unsignalled(format!("{name}: {why}"));
        if self.boot != boot {
            return Err(unsignalled("it is of another boot than this host's".into()));
        }
        let process = described(pid)
            .map_err(|error| unsignalled(format!("the process {pid}: {:?}", error.kind())))?;
        let stat = stat_of(proc, pid).filter(|stat| stat.started == self.started);
        let Some(stat) = stat else {
            let other = format!("the process {pid} started at another time than the record states");
            return Err(unsignalled(other));
        };
        if matches!(stat.state.as_str(), "Z" | "X") {
            let ended = format!("the process {pid} ended by itself ahead of the signal");
            return Err(unsignalled(ended));
        }
        signalled(&process)
            .map_err(|error| unsignalled(format!("SIGKILL to {pid}: {:?}", error.kind())))?;
        let unended = |why: String| Unkilled::Unended(format!("{name}: the process {pid}: {why}"));
        loop {
            let left = clock().and_then(|now| limit_us.checked_sub(now));
            let Some(left) = left.filter(|left| *left > 0) else {
                return Err(unended("it outlived the limit behind SIGKILL".into()));
            };
            match ended_within(&process, WAIT.min(Duration::from_micros(left))) {
                Ok(true) => return Ok(wait_status(proc, pid, self.started)),
                Ok(false) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(unended(format!("its end: {:?}", error.kind()))),
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Noted {
    pub(super) lines: Vec<u8>,
    pub(super) unsignalled: bool,
    pub(super) signalled: bool,
    pub(super) other: bool,
    pub(super) collected: bool,
}

pub(super) struct ByRecord<'n, U> {
    pub(super) units: U,
    pub(super) base: Base,
    pub(super) boot: Option<String>,
    pub(super) proc: &'n Path,
    pub(super) noted: &'n RefCell<Noted>,
}

impl<U: Units> Units for ByRecord<'_, U> {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        self.units.active(prefix, limit_us)
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        self.units.stop(unit, limit_us)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.units.launched_over(unit, state, limit_us)
    }
}

pub(super) trait Mained {
    fn main_pid(&mut self, unit: &str, limit_us: u64) -> Result<u32, String>;
}

pub(super) fn main_of(text: &str) -> Option<u32> {
    let digits = text.strip_suffix('\n')?;
    let pid: u32 = digits.parse().ok()?;
    (pid > 0 && pid.to_string() == digits).then_some(pid)
}

impl Mained for Systemd {
    fn main_pid(&mut self, unit: &str, limit_us: u64) -> Result<u32, String> {
        let words = shown_words(unit, "MainPID");
        match self.ran("systemctl", &words, (true, limit_us))? {
            (status, text) if status.success() => main_of(&text)
                .ok_or_else(|| format!("{unit} has no main process: MainPID reads {text:?}")),
            (status, _) => Err(format!("systemctl show {unit}: {status}")),
        }
    }
}

impl<U: Mained> ByRecord<'_, U> {
    fn killed(&mut self, unit: &str, limit_us: u64) -> Result<String, Unkilled> {
        let unsignalled = Unkilled::Unsignalled;
        let ordinal = unit.strip_prefix(&prefix(&self.base));
        let ordinal = ordinal.and_then(|text| {
            let ordinal = text.parse::<u64>().ok()?;
            (ordinal.to_string() == text).then_some(ordinal)
        });
        let ordinal =
            ordinal.ok_or_else(|| unsignalled(format!("{unit} is no unit of this cycle")))?;
        let boot = self.boot.as_deref();
        let boot = boot.ok_or_else(|| unsignalled("the host's boot id is unreadable".into()))?;
        let process = Process::read(&self.base.state, &self.base, ordinal).map_err(unsignalled)?;
        let main = self.units.main_pid(unit, limit_us).map_err(unsignalled)?;
        if main != process.pid {
            return Err(unsignalled(format!(
                "{}: it names the process {} and the unit's main process is {main}",
                record_name(PROCESS, ordinal),
                process.pid
            )));
        }
        let status = process.killed(self.proc, boot, (&mut clock_us, limit_us))?;
        let line = json!({
            "unit": unit,
            "pid": process.pid,
            "started": process.started,
            "signal": "SIGKILL",
            "wait_status": status,
        });
        counted(process.pid, status, line.to_string())
    }
}

pub(super) fn counted(pid: u32, status: Option<i32>, line: String) -> Result<String, Unkilled> {
    match status {
        Some(status) if by_kill(status) => Ok(line),
        Some(status) => Err(Unkilled::Other(
            line,
            format!(
                "the process {pid} ended with the wait status {status}, by another cause than this \
                 kill's signal"
            ),
        )),
        None => Err(Unkilled::Collected(
            line,
            format!(
                "the process {pid} ended and its wait status was collected ahead of the read: no \
                 status shows that this kill's signal ended it"
            ),
        )),
    }
}

impl Noted {
    pub(super) fn took(&mut self, killed: Result<String, Unkilled>) -> Result<(), String> {
        let mut lined = |line: &str| {
            tagged(&mut self.lines, "PROCESS", line)
                .map_err(|error| format!("the PROCESS line: {:?}", error.kind()))
        };
        self.signalled |= !matches!(killed, Err(Unkilled::Unsignalled(_)));
        match killed {
            Ok(line) => lined(&line),
            Err(Unkilled::Unsignalled(why)) => {
                self.unsignalled = true;
                Err(why)
            }
            Err(Unkilled::Unended(why)) => Err(why),
            Err(Unkilled::Other(line, why)) => {
                self.other = true;
                lined(&line)?;
                Err(why)
            }
            Err(Unkilled::Collected(line, why)) => {
                self.collected = true;
                lined(&line)?;
                Err(why)
            }
        }
    }
}

impl<U: Units + Mained> Signals for ByRecord<'_, U> {
    fn kill(&mut self, unit: &str, limit_us: u64) -> Result<(), String> {
        let killed = self.killed(unit, limit_us);
        self.noted.borrow_mut().took(killed)
    }
}

pub(super) struct Lined<'n, W>(pub(super) &'n RefCell<Noted>, pub(super) W);

impl<W: Write> Lined<'_, W> {
    fn noted(&mut self) -> io::Result<()> {
        let noted = std::mem::take(&mut self.0.borrow_mut().lines);
        self.1.write_all(&noted)
    }
}

impl<W: Write> Write for Lined<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.noted()?;
        self.1.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.noted()?;
        self.1.flush()
    }
}

pub(super) fn prepare_command(var: Var<'_>) -> i32 {
    prepare_by(var, &Host::system(), lay)
}

pub(super) fn kind_stated(var: Var<'_>) -> Result<(), String> {
    let unstated = |name: String| format!("{name}: nvme or hdd, stated at each step of the cycle");
    let kind = Reader(var).set(KIND).map_err(unstated)?;
    kind.map(drop).ok_or_else(|| unstated(Reader::name(KIND)))
}

pub(super) fn prepare_by(var: Var<'_>, host: &Host, lay: impl Fn(Var<'_>, Reach) -> i32) -> i32 {
    let var: Var<'_> = &once(var, Reader::name(KIND));
    let stated = match kind_stated(var).and_then(|()| Stated::read(var, host)) {
        Ok(stated) => stated,
        Err(why) => return usage(&why),
    };
    if (stated.kind, stated.rule) == (DeviceKind::Hdd, SerialRule::Stated) {
        let serial = Reader::name(SERIAL);
        return usage(&format!(
            "kind hdd with {serial}: these cases run on a local NVMe disk and on an st1 volume alone"
        ));
    }
    let volume = Reader::name(VOLUME);
    let stated_volume = |name: &str| match name == volume {
        true => Some(stated.volume.clone().into()),
        false => var(name),
    };
    lay(&stated_volume, identity_reach(stated.kind, stated.pci))
}

pub(super) fn recording(var: Var<'_>, owner: &dyn Owner, boot: Option<&str>) -> Result<(), String> {
    let reader = Reader(var);
    let base = Base {
        run: reader.text("RUN")?,
        cycle: reader.number("CYCLE")?,
        ..based(owner.state_dir().to_path_buf())
    };
    let ordinal = reader.number("ORDINAL")?;
    let boot = boot.ok_or("the host's boot id is unreadable")?;
    let process = Process::own(&base, ordinal, boot);
    let process = process.ok_or("the owner's start time did not read from /proc")?;
    process.lodged(&base.state)
}

pub(super) fn owner_command(var: Var<'_>) -> i32 {
    owner_with(var, owner_of)
}

pub(super) fn owner_with(var: Var<'_>, run: impl FnOnce(Var<'_>, Kind<'_>) -> i32) -> i32 {
    let var: Var<'_> = &once(var, Reader::name(INSTANT));
    let boot = Host::system().instance_and_boot().map(|(_, boot)| boot);
    run(var, &|binder, word| {
        crash_alone(var)?;
        let owner = owned(var, binder, word)?;
        recording(var, &*owner, boot.as_deref())?;
        Ok(owner)
    })
}

pub(super) fn start_command(var: Var<'_>) -> i32 {
    start_with(var, &started)
}

pub(super) fn started(
    var: Var<'_>,
    binder: Binder,
    word: Option<&str>,
    crash: Given,
) -> Result<Box<dyn Owner>, String> {
    let var: Var<'_> = &once(var, Reader::name(KIND));
    kind_stated(var)?;
    crash_alone(var)?;
    let word = word.ok_or("the workload's kind word")?;
    worded(var, Cased(Local::worded(var, binder, word)?, crash))
}

pub(super) fn kill_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let caller = (own_euid(), &host);
    let read = Reader(var).stop_base().and_then(|base| {
        commands::ruled(&base, 0, caller)?;
        let held = commands::state_opened(&base.state, 0)?;
        let state = commands::pinned(&held);
        let base = Base { state, ..base };
        stopping(var, Binder::new(Host::system(), base.state.clone()))?;
        Ok((base, held))
    });
    let (base, held) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let boot = host.instance_and_boot().map(|(_, boot)| boot);
    let custody = (boot.as_deref(), no_iommu_allowed());
    let compared = |_: &Path, identity: Option<&str>| {
        let stated = Stated::read(var, &Host::system())?;
        match identity {
            Some(held) if held != stated.serial => {
                Err("the state directory's device has another serial than the stated one".into())
            }
            _ => Ok(()),
        }
    };
    let own = || {
        let local = stopping(var, Binder::new(Host::system(), base.state.clone()))?;
        Ok(move |serial: &str, limit: u64, line: &mut Vec<u8>| {
            released_into(&*local, serial, limit, line)
        })
    };
    let noted = RefCell::new(Noted::default());
    let units = ByRecord {
        units: Systemd::new(base.limit_s),
        base: base.clone(),
        boot: boot.clone(),
        proc: Path::new("/proc"),
        noted: &noted,
    };
    let (held_by, mut out) = ((compared, own), Lined(&noted, Printed));
    let exit = kill_by(
        &base,
        &held,
        units,
        &mut clock_us,
        held_by,
        custody,
        &mut out,
    );
    let noted = noted.into_inner();
    exit_of(&noted, exit)
}

pub(super) fn exit_of(noted: &Noted, exit: i32) -> i32 {
    match (
        noted.unsignalled && !noted.signalled,
        noted.other,
        noted.collected,
    ) {
        (true, _, _) => 2,
        (false, true, _) => OTHER_CAUSE,
        (false, false, true) => UNREAD_STATUS,
        (false, false, false) => exit,
    }
}

pub(super) fn held_to_cycle(var: Var<'_>, base: &Base, binder: Binder) -> Result<(), String> {
    let var: Var<'_> = &once(var, Reader::name(KIND));
    kind_stated(var)?;
    let local = Local::of(var, binder)?;
    if identity_serial(local.state_dir(), base)? != local.stated.serial {
        return Err(
            "the state directory's device has another serial than the stated one".to_owned(),
        );
    }
    let recorded = local.recorded()?;
    match recorded {
        Some(_) => Ok(()),
        None => handed_back(local.state_dir(), base),
    }?;
    restart_by_cache(local.state_dir(), base)
}

fn handed_back(dir: &Path, base: &Base) -> Result<(), String> {
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    let refused =
        opening(dir, last, base)?.is_some_and(|(opening, _)| opening.open == Opened::Refused);
    if refused || end_status(dir, last, base)?.is_some() {
        return Ok(());
    }
    Err("the state directory holds no mappings record, which this cycle's start writes".to_owned())
}

fn held_first(var: Var<'_>, command: impl FnOnce(Exercise, StateDir) -> i32) -> i32 {
    let host = Host::system();
    held_by(var, (0, (own_euid(), &host)), Host::system(), command)
}

pub(super) fn held_by(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    host: Host,
    command: impl FnOnce(Exercise, StateDir) -> i32,
) -> i32 {
    let held = commands::stated_as(var, (owner, caller)).and_then(|exercise| {
        let held = commands::state_held(&exercise.base.state, owner)?;
        let state = commands::pinned(&held);
        let binder = Binder::new(host, state.clone());
        let base = Base {
            state,
            ..exercise.base.clone()
        };
        held_to_cycle(var, &base, binder)?;
        Ok((exercise, held))
    });
    match held {
        Ok((exercise, held)) => command(exercise, StateDir::Held(held)),
        Err(why) => usage(&why),
    }
}

pub(super) fn fill_command(var: Var<'_>) -> i32 {
    held_first(var, |exercise, state| crash::fill_in(var, exercise, state))
}

pub(super) fn reuse_command(var: Var<'_>) -> i32 {
    held_first(var, crash::reuse_in)
}

pub(super) fn check_command(var: Var<'_>) -> i32 {
    held_first(var, crash::check_in)
}

pub(super) fn on_disk(var: Var<'_>, act: impl FnOnce(Var<'_>, &Disks<'_>) -> i32) -> i32 {
    let var: Var<'_> = &once(var, Reader::name(KIND));
    let host = Host::system();
    let stated = match kind_stated(var).and_then(|()| Stated::read(var, &host)) {
        Ok(stated) => stated,
        Err(why) => return usage(&why),
    };
    let volume = Reader::name(VOLUME);
    let normal = |name: &str| match name == volume {
        true => Some(stated.volume.clone().into()),
        false => var(name),
    };
    let located = |volume: &str, serial: &str| {
        let words = [(VOLUME, volume), (SERIAL, serial)].map(|(n, word)| (Reader::name(n), word));
        let other = |name: &str| match words.iter().find(|(own, _)| own == name) {
            Some((_, word)) => var(name).map(|_| (*word).into()),
            None => var(name),
        };
        let binder = Binder::new(Host::system(), Path::new("/").to_path_buf());
        Local::of(&other, binder)?.resolved(serial)
    };
    let disks = Disks {
        reach: identity_reach(stated.kind, stated.pci),
        serial: stated.serial.clone(),
        located: &located,
    };
    act(&normal, &disks)
}

fn ticks_us(clock: libc::clockid_t) -> Option<u64> {
    crate::storage::os::clock_ticks(clock).map(|ticks| ticks / 1_000)
}

pub(super) fn loop_command(var: Var<'_>) -> i32 {
    on_disk(var, |var, disks| {
        let host = Host::system();
        let nodes = Nodes::system(&host);
        let seams = Seams {
            identity: host.instance_and_boot(),
            root: &|node, serial, limit| nodes.root(node, serial, limit),
            clock: &|| ticks_us(libc::CLOCK_BOOTTIME),
            wall: &|| ticks_us(libc::CLOCK_REALTIME),
            wait: &|us| std::thread::sleep(Duration::from_micros(us)),
        };
        let units = |base: &Base| Systemd::new(base.limit_s);
        let caller = (0, (own_euid(), &host));
        looped_by(var, caller, units, disks, &seams, &mut Printed)
    })
}

fn root_command(step: Step, var: Var<'_>) -> i32 {
    on_disk(var, |var, disks| {
        let host = Host::system();
        let nodes = Nodes::system(&host);
        let node = Node {
            identity: host.instance_and_boot(),
            nodes: &nodes,
        };
        let units = |base: &Base| Systemd::new(base.limit_s);
        let caller = (0, (own_euid(), &host));
        stepped_by(step, var, caller, units, (disks, &node), &mut Printed)
    })
}

pub(super) fn blank_command(var: Var<'_>) -> i32 {
    root_command(Step::Blank, var)
}

pub(super) fn return_command(var: Var<'_>) -> i32 {
    root_command(Step::Return, var)
}

pub(super) const OTHER_CAUSE: i32 = 3;

pub(super) const UNREAD_STATUS: i32 = 4;

pub(super) fn run(case: &str, command: fn(Var<'_>) -> i32) -> ! {
    super::super::super::said::entered();
    let _labelled = labelled(&|name| std::env::var_os(name));
    let status = match limits_as_errors().and_then(|()| children_awaited()) {
        Ok(()) => command(&|name| std::env::var_os(name)),
        Err(reason) => {
            let usage = super::super::super::exercise::USAGE;
            super::super::super::said::written(&format_args!("cell: {reason}\n{usage}"));
            2
        }
    };
    if status == 2 {
        super::super::super::said::written(&NOTE.replace("<case>", case));
    }
    std::process::exit(status)
}

pub(super) fn restart_by_cache(dir: &Path, base: &Base) -> Result<(), String> {
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    let Some(start) = held(dir, "gated", last, base)? else {
        return Ok(());
    };
    let name = record_name("gated", last);
    let played = start["played"].as_array();
    let played = played.ok_or_else(|| format!("{name} states no list of its plays"))?;
    match played.iter().any(|play| play == RESTART_PLAYED) {
        true => Err(format!(
            "{name} states {RESTART_PLAYED} among its plays: the rig's own bind gave the restart its driver, \
             and a restart of these cases attaches through the cache"
        )),
        false => Ok(()),
    }
}
