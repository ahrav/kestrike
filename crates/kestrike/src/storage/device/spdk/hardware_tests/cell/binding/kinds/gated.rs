use std::cell::RefCell;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::super::super::super::gated::authority::{based, prepare_command as lay};
use super::super::super::super::gated::commands::{crash_alone, owner_of, start_with, usage};
use super::super::super::super::gated::crash::{
    Signals, check_command, fill_command, kill_by, released_into, reuse_command,
};
use super::super::super::super::gated::instants::{Given, line, recorded};
use super::super::super::commands::{self, Owner, Var, own_euid};
use super::super::super::device::no_iommu_allowed;
use super::super::super::exercise::record_name;
use super::super::super::inputs::{Base, Reader};
use super::super::super::measure::{
    Ahead, Left, Reads, Steps, Unlocated, Untenured, clock_us, tagged,
};
use super::super::super::owner::{Cpus, FORM, Refused};
use super::super::super::state;
use super::super::super::tools::{Printed, children_awaited, limits_as_errors};
use super::super::super::units::{Live, Stopped, Systemd, Units, prefix};
use super::super::{Binder, Host, Manifest, OwnerLock, Recorded, Resolved, Unbound};
use super::{Stated, VOLUME, labelled, owned, stopping};
use crate::native::Environment;

pub(super) const OWNER_CASE: &str =
    "storage::device::spdk::hardware_tests::cell::binding::kinds::gated::owner";

const NOTE: &str = "\
The shared usage text names the gated cases of kind ebs. These entries run the gated owner and the crash
exercise's commands on a local NVMe disk (kind nvme), an st1 volume (kind hdd) or a directly attached rotating
disk (kind hdd with a stated serial): run
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::binding::kinds::gated::<case> --nocapture
with that text's variables, the gated guide's and the three of the kind's own entries: KESTRIKE_CELL_VOLUME,
KESTRIKE_CELL_SERIAL and KESTRIKE_CELL_KIND. The gated guide states the cases under \"The cases on a disk
that one host reaches\".";

pub(super) struct Crashing(pub(super) Box<dyn Owner>, pub(super) Given);

impl Reads for Crashing {
    fn host(&self) -> &Host {
        self.0.host()
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        self.0.held(lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        self.0.resolved(serial)
    }

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        self.0.located(serial)
    }
}

impl Steps for Crashing {
    fn attached(&self, kind: &str) -> Result<(), String> {
        self.0.attached(kind)
    }

    fn state_dir(&self) -> &Path {
        self.0.state_dir()
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        self.0.bind(serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        self.0.bound(state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        self.0.release(serial, whole, left)
    }
}

impl Owner for Crashing {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused> {
        self.0.admitted(lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        OWNER_CASE
    }

    fn passed(&self) -> Vec<(String, String)> {
        let mut passed = self.0.passed();
        passed.extend(self.1.passed());
        passed
    }

    fn read_names(&self) -> Vec<String> {
        let mut names = self.0.read_names();
        names.extend(Given::names());
        names
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        self.0.recorded_serial()
    }

    fn stated_volume(&self) -> Option<String> {
        self.0.stated_volume()
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
        ahead: Ahead<'_>,
    ) -> Result<Recorded, String> {
        self.0.release_within(lock, serial, whole, left, ahead)
    }

    fn waits_behind_its_bind(&self) -> bool {
        self.0.waits_behind_its_bind()
    }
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

pub(super) fn started_at(proc: &Path, pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(proc.join(pid.to_string()).join("stat")).ok()?;
    let (_, behind_name) = stat.rsplit_once(") ")?;
    behind_name.split(' ').nth(19)?.parse().ok()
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
    let stat = std::fs::read_to_string(proc.join(pid.to_string()).join("stat")).ok()?;
    let (_, behind_name) = stat.rsplit_once(") ")?;
    let fields: Vec<&str> = behind_name.split_whitespace().collect();
    let own = fields.first() == Some(&"Z") && fields.get(19)?.parse() == Ok(started);
    own.then(|| fields.get(49)?.parse().ok()).flatten()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Unkilled {
    Unsignalled(String),
    Unended(String),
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
        let process = kept_threads::descriptor::of_process(pid)
            .map_err(|error| unsignalled(format!("the process {pid}: {:?}", error.kind())))?;
        if started_at(proc, pid) != Some(self.started) {
            let other = format!("the process {pid} started at another time than the record states");
            return Err(unsignalled(other));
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

impl<U> ByRecord<'_, U> {
    fn killed(&self, unit: &str, limit_us: u64) -> Result<String, Unkilled> {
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
        let status = process.killed(self.proc, boot, (&mut clock_us, limit_us))?;
        let line = json!({
            "unit": unit,
            "pid": process.pid,
            "started": process.started,
            "signal": "SIGKILL",
            "wait_status": status,
        });
        Ok(line.to_string())
    }
}

impl<U: Units> Signals for ByRecord<'_, U> {
    fn kill(&mut self, unit: &str, limit_us: u64) -> Result<(), String> {
        let killed = self.killed(unit, limit_us);
        let mut noted = self.noted.borrow_mut();
        match killed {
            Ok(line) => tagged(&mut noted.lines, "PROCESS", &line)
                .map_err(|error| format!("the PROCESS line: {:?}", error.kind())),
            Err(Unkilled::Unsignalled(why)) => {
                noted.unsignalled = true;
                Err(why)
            }
            Err(Unkilled::Unended(why)) => Err(why),
        }
    }
}

pub(super) struct Lined<'n, W>(pub(super) &'n RefCell<Noted>, pub(super) W);

impl<W: Write> Write for Lined<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let noted = std::mem::take(&mut self.0.borrow_mut().lines);
        self.1.write_all(&noted)?;
        self.1.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.1.flush()
    }
}

fn prepare_command(var: Var<'_>) -> i32 {
    let stated = match Stated::read(var, &Host::system()) {
        Ok(stated) => stated,
        Err(why) => return usage(&why),
    };
    let volume = Reader::name(VOLUME);
    lay(&|name| match name == volume {
        true => Some(stated.volume.clone().into()),
        false => var(name),
    })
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

fn owner_command(var: Var<'_>) -> i32 {
    let boot = Host::system().instance_and_boot().map(|(_, boot)| boot);
    owner_of(var, &|binder, word| {
        crash_alone(var)?;
        let owner = owned(var, binder, word)?;
        recording(var, &*owner, boot.as_deref())?;
        Ok(owner)
    })
}

fn start_command(var: Var<'_>) -> i32 {
    start_with(var, &|var, binder, word, crash| {
        crash_alone(var)?;
        Ok(Box::new(Crashing(owned(var, binder, word)?, crash)))
    })
}

fn kill_command(var: Var<'_>) -> i32 {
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
    match noted.into_inner().unsignalled {
        true => 2,
        false => exit,
    }
}

fn run(case: &str, command: fn(Var<'_>) -> i32) -> ! {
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

#[test]
#[ignore = "needs a cell: root, a state directory that holds no host-local record, and the variables KESTRIKE_CELL_STATE, KESTRIKE_CELL_INSTANCE, KESTRIKE_CELL_VOLUME and KESTRIKE_CELL_ATTACHMENT of the gated guide with KESTRIKE_CELL_SERIAL for nvme and for a directly attached HDD, which also states KESTRIKE_CELL_KIND=hdd; the exercise's step prepare runs it once a cycle, ahead of the first start"]
fn prepare() {
    run("prepare", prepare_command);
}

#[test]
#[ignore = "needs a cell: root, a bound or bindable local NVMe disk, directly attached HDD or st1 volume, a state directory whose host-local record holds the fixture pair, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme and for a directly attached HDD, which also states KESTRIKE_CELL_KIND=hdd"]
fn start() {
    run("start", start_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk, directly attached HDD or st1 volume that this entry's start bound, a state directory whose host-local record holds the fixture pair and the KESTRIKE_CELL_* variables of the usage text; this entry's start runs it as a unit"]
fn owner() {
    run("owner", owner_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk, directly attached HDD or st1 volume that this entry's start bound, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text and the instant and stream variables the start was given"]
fn fill() {
    run("fill", fill_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk, directly attached HDD or st1 volume whose owner this entry's start launched, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme and for a directly attached HDD, which also states KESTRIKE_CELL_KIND=hdd"]
fn kill() {
    run("kill", kill_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk, directly attached HDD or st1 volume that this entry's start bound behind a kill, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text; a cycle runs it at most once behind one start"]
fn reuse() {
    run("reuse", reuse_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk, directly attached HDD or st1 volume that this entry's start bound behind a kill, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn check() {
    run("check", check_command);
}
