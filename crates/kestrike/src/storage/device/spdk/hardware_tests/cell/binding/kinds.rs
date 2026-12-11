//! With `KESTRIKE_CELL_SERIAL` set, the binder selects `nvme`, uses the stated serial, and reads `KESTRIKE_CELL_VOLUME` as the cache's name. With `KESTRIKE_CELL_SERIAL` unset, the binder selects `hdd` and reads `KESTRIKE_CELL_VOLUME` as an `st1` volume ID. The binder's host supplies the PCI pair from its identity row of the selected kind.

use std::cell::Cell;
use std::fs::{self, File};
use std::io::{self, Write};
use std::net::Ipv4Addr;
use std::path::Path;
use std::time::{Duration, Instant};

use super::super::commands::{Owner, owner_of, start_of, stop_of};
use super::super::device::started;
use super::super::exercise::{USAGE, identity_serial};
use super::super::inputs::Reader;
use super::super::measure::{Reads, Steps, Untenured, command, marked};
use super::super::owner::{Cpus, Refused};
use super::super::tools::{children_awaited, limits_as_errors};
use super::{
    Binder, Host, KERNEL_DRIVER, Manifest, OwnerLock, Recorded, Resolved, Unbound, discarded,
    handed, handoff_cleared,
};
use crate::bind::{
    self, BindError, BindRequest, DeviceKind, DeviceRequest, IdentityError, Kernel, Mappings,
    MappingsError, NvmeBinding, SerialRule, Started, SysfsKernel, VfioPosture, is_cache_volume,
    is_serial, serial_of,
};
use crate::native::Environment;

pub(crate) const OWNER_CASE: &str =
    "storage::device::spdk::hardware_tests::cell::binding::kinds::owner";
pub(crate) const VOLUME: &str = "VOLUME";
pub(crate) const SERIAL: &str = "SERIAL";

type Var<'v> = &'v dyn Fn(&str) -> Option<std::ffi::OsString>;

/// `given` stores `KESTRIKE_CELL_VOLUME` as read and `volume` stores its `vol-` form. `serial` stores `KESTRIKE_CELL_SERIAL` for `nvme` or the volume ID's `vol` form for `hdd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stated {
    kind: DeviceKind,
    given: String,
    volume: String,
    serial: String,
    pci: (u16, u16),
}

impl Stated {
    pub(crate) fn read(var: Var<'_>, host: &Host) -> Result<Self, String> {
        let reader = Reader(var);
        let holds = "the cache's name under nvme or the volume ID under hdd";
        let given = (reader.text(VOLUME)).map_err(|name| format!("{name}: {holds}"))?;
        let named = |rule: &str| format!("{}: {rule}", Reader::name(VOLUME));
        let serial_rule = "1 to 20 printable ASCII characters with no space and no =";
        let stated = (reader.set(SERIAL)).map_err(|name| format!("{name}: {serial_rule}"))?;
        let (kind, rule, serial, vol) = match stated {
            Some(serial) if !is_serial(&serial) => {
                return Err(format!("{}: {serial_rule}", Reader::name(SERIAL)));
            }
            Some(serial) => {
                let rule = "the cache's name, vol- and 1 to 17 lowercase hexadecimal digits";
                let vol = serial_of(&given).filter(|_| is_cache_volume(&given));
                let vol = vol.ok_or_else(|| named(rule))?;
                (DeviceKind::Nvme, SerialRule::Stated, serial, vol)
            }
            None => {
                let vol = serial_of(&given);
                let vol = vol.ok_or_else(|| named("the volume ID of an st1 volume"))?;
                (DeviceKind::Hdd, SerialRule::VolumeId, vol.clone(), vol)
            }
        };
        let rows = host.0.identity_rows();
        let row = (rows.into_iter()).find(|row| row.kind == kind && row.serial == rule);
        let pci = row
            .map(|row| row.identity.pci)
            .ok_or("the kind's identity row")?;
        let volume = format!("vol-{}", &vol["vol".len()..]);
        Ok(Self {
            kind,
            given,
            volume,
            serial,
            pci,
        })
    }

    fn recorded(nvme: &NvmeBinding) -> Self {
        Self {
            kind: nvme.kind,
            given: nvme.volume.clone(),
            volume: nvme.volume.clone(),
            serial: nvme.serial.clone(),
            pci: nvme.pci,
        }
    }

    pub(crate) fn named(&self, word: &str) -> Result<(), String> {
        match DeviceKind::parse(word) {
            Some(kind) if kind == self.kind => Ok(()),
            Some(DeviceKind::Nvme) => Err(format!("kind nvme: {} is unset", Reader::name(SERIAL))),
            Some(DeviceKind::Hdd) => Err(format!(
                "kind hdd: {} is stated for nvme alone",
                Reader::name(SERIAL)
            )),
            _ => Err(format!("kind {word}: these entries bind nvme or hdd alone")),
        }
    }

    pub(crate) fn request(&self) -> DeviceRequest<'_> {
        let serial = (self.kind == DeviceKind::Nvme).then_some(self.serial.as_str());
        DeviceRequest::stated(Some(self.kind), &self.given, serial)
    }

    fn other_part(&self, nvme: &NvmeBinding) -> Option<&'static str> {
        let parts = [
            (nvme.kind == self.kind, "kind"),
            (nvme.volume == self.volume, "cache name or volume ID"),
            (nvme.serial == self.serial, "serial"),
            (nvme.pci == self.pci, "PCI pair"),
            (nvme.original_driver == KERNEL_DRIVER, "original driver"),
        ];
        (parts.iter()).find_map(|(same, part)| (!same).then_some(*part))
    }

    fn standing(
        &self,
        mappings: &Mappings,
        check: Result<(), MappingsError>,
    ) -> Result<(Recorded, bool), String> {
        if mappings.eni.is_some() {
            return Err("the mappings file records an ENI".to_owned());
        }
        let nvme = (mappings.nvme.as_ref()).ok_or("the mappings file records no volume")?;
        if let Some(part) = self.other_part(nvme) {
            return Err(format!("the mappings file records another {part}"));
        }
        match check {
            Ok(()) => Ok((Recorded(nvme.clone()), true)),
            Err(MappingsError::Boot) if super::boot_id(&mappings.boot) => {
                Ok((Recorded(nvme.clone()), false))
            }
            Err(error) => Err(format!("the mappings file: {error:?}")),
        }
    }
}

/// `Local` binds `nvme` and `hdd` commands.
pub(crate) struct Local {
    binder: Binder,
    stated: Stated,
}

impl Local {
    fn recorded(&self) -> Result<Option<Recorded>, String> {
        match Mappings::read_regular(&bind::mappings_path(self.state_dir())) {
            Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("the mappings record: {error:?}")),
            Ok(mappings) if !super::boot_id(&mappings.boot) => {
                Err(format!("the mappings record: {:?}", MappingsError::Boot))
            }
            Ok(mappings) => {
                let shown = self.host().instance_and_boot();
                let (instance, _) = shown.ok_or("the host's identity")?;
                if mappings.instance != instance {
                    return Err(format!(
                        "the mappings record: {:?}",
                        MappingsError::Instance
                    ));
                }
                (self.stated.standing(&mappings, Ok(()))).map(|(nvme, _)| Some(nvme))
            }
        }
    }

    pub(crate) fn of(var: Var<'_>, binder: Binder) -> Result<Self, String> {
        Stated::read(var, binder.host()).map(|stated| Self { binder, stated })
    }

    /// `worded` reads the binding variables only after validating the workload kind as `nvme` or `hdd`, then requires the stated kind to match the workload kind.
    pub(crate) fn worded(var: Var<'_>, binder: Binder, word: &str) -> Result<Self, String> {
        if !matches!(
            DeviceKind::parse(word),
            Some(DeviceKind::Nvme | DeviceKind::Hdd)
        ) {
            return Err(format!("kind {word}: these entries bind nvme or hdd alone"));
        }
        let local = Self::of(var, binder)?;
        local.stated.named(word).map(|()| local)
    }

    fn admitted_record(
        &self,
        lock: &OwnerLock,
        (instance, boot): (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<(Mappings, Recorded), Refused> {
        let mappings = lock.0.mappings().map_err(|_| Refused::new("mappings"))?;
        let check = mappings.check_current(instance, boot);
        match self.stated.standing(&mappings, check) {
            Ok((nvme, true))
                if nvme.serial() == serial && whole.is_none_or(|expected| *expected == nvme) =>
            {
                Ok((mappings, nvme))
            }
            Ok((_, true)) => Err(Refused::new("mappings-volume")),
            _ => Err(Refused::new("mappings")),
        }
    }

    fn bind_request<'r>(&'r self, manifest: &'r Manifest, allow_no_iommu: bool) -> BindRequest<'r> {
        BindRequest {
            device: Some(self.stated.request()),
            eni: None,
            posture: VfioPosture { allow_no_iommu },
            wc: &manifest.wc,
            others: &[],
        }
    }

    fn bound_as(&self, bound: Result<Mappings, BindError>) -> Result<Option<Recorded>, Unbound> {
        let wrote = bound.map_err(|error| unbound(&error.to_string(), Some(&error)))?;
        let other = |nvme: &&NvmeBinding| self.stated.other_part(nvme).is_some();
        match wrote.nvme.as_ref().filter(other) {
            Some(nvme) => Err(self.misbound(&wrote, nvme.clone())),
            None => Ok(wrote.nvme.map(Recorded)),
        }
    }

    /// On a parts mismatch, `misbound` attempts release using the identity recorded in `nvme`.
    fn misbound(&self, wrote: &Mappings, nvme: NvmeBinding) -> Unbound {
        let own = Self {
            binder: self.binder.clone(),
            stated: Stated::recorded(&nvme),
        };
        let record = Recorded(nvme);
        let released = OwnerLock::acquire(self.state_dir())
            .map_err(|error| format!("release: the owner lock: {:?}", error.kind()))
            .and_then(|lock| match lock.0.mappings() {
                Ok(standing) if standing == *wrote => {
                    own.released_under(lock, record.serial(), Some(&record))
                }
                Ok(_) => Err("release: the mappings file: mappings-replaced".to_owned()),
                Err(_) => Err("release: the mappings file: mappings".to_owned()),
            });
        let why = "the bound record is not of the stated parts";
        match released {
            Ok(_) => unbound(&format!("{why}: its release handed the device back"), None),
            Err(kept) => unbound(&format!("{why}; {kept}"), None),
        }
    }

    fn holds(&self, record: &Recorded) -> bool {
        (self.resolved(record.serial())).is_ok_and(|live| live.sits_at(record))
    }
}

fn unbound(why: &str, error: Option<&BindError>) -> Unbound {
    Unbound {
        why: why.to_owned(),
        unrestored: matches!(error, Some(BindError::Unrestored(_))),
        manifest: matches!(error, Some(BindError::Wc(_))),
    }
}

impl Reads for Local {
    fn host(&self) -> &Host {
        self.binder.host()
    }

    fn held(
        &self,
        lock: &OwnerLock,
        (instance, boot): (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        let mappings = match lock.0.mappings() {
            Ok(mappings) => mappings,
            Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(error) => return Err(format!("the mappings file: {error:?}")),
        };
        let check = mappings.check_current(instance, boot);
        self.stated.standing(&mappings, check).map(Some)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        if serial != self.stated.serial {
            return Err(format!("the serial {serial:?} is not the stated one"));
        }
        let controller = (self.host().0.resolve(&self.stated.request()))
            .map_err(|error| format!("{error:?}"))?;
        let stated = (
            self.stated.kind,
            self.stated.pci,
            self.stated.serial.as_str(),
        );
        match (controller.kind, controller.pci, controller.serial.as_str()) == stated {
            true => Ok(Resolved(controller)),
            false => {
                Err("the controller's kind, PCI pair or serial is not the stated one".to_owned())
            }
        }
    }
}

impl Steps for Local {
    fn attached(&self, kind: &str) -> Result<(), String> {
        self.stated.named(kind)
    }

    fn state_dir(&self) -> &Path {
        self.binder.state_dir()
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        if serial != self.stated.serial {
            return Err(unbound("the serial is not the stated one", None));
        }
        let request = self.bind_request(manifest, allow_no_iommu);
        let product = (self.binder).product_at(self.state_dir().to_owned(), SysfsKernel);
        self.bound_as(product.bind(&request))
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        let refused = |refused: Refused| Untenured::refused(refused.code);
        let lock = OwnerLock::acquire(state).map_err(|_| refused(Refused::new("lock")))?;
        let pair = self.host().instance_and_boot();
        let (instance, now) = pair.ok_or_else(|| refused(Refused::new("host")))?;
        let serial = binding.serial();
        let nvme = self.admitted(&lock, (&instance, &now), serial, Some(binding));
        let nvme = nvme.map_err(refused)?;
        marked(state, boot).map_err(Untenured::marked)?;
        let env = started(cpus)(&nvme).map_err(refused)?;
        Ok((lock, env))
    }

    fn release(&self, serial: &str, whole: Option<&Recorded>) -> Result<Recorded, String> {
        self.released(serial, whole)
    }
}

impl Owner for Local {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused> {
        self.admitted_record(lock, pair, serial, whole)
            .map(|(_, nvme)| nvme)
    }

    fn case(&self) -> &'static str {
        OWNER_CASE
    }

    fn passed(&self) -> Vec<(String, String)> {
        let volume = (Reader::name(VOLUME), self.stated.given.clone());
        let serial = self.stated.request().serial;
        let serial = serial.map(|serial| (Reader::name(SERIAL), serial.to_owned()));
        [Some(volume), serial].into_iter().flatten().collect()
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        let recorded = self.recorded()?;
        Ok(recorded.map(|nvme| nvme.serial().to_owned()))
    }

    fn release_under(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, String> {
        self.released_under(lock, serial, whole)
    }
}

impl Local {
    /// `released` holds the owner lock from the stop-mark check through record admission, release on the handoff copy, conditional record removal, and handoff cleanup.
    fn released(&self, serial: &str, whole: Option<&Recorded>) -> Result<Recorded, String> {
        let lock = OwnerLock::acquire(self.state_dir())
            .map_err(|error| format!("release: the owner lock: {:?}", error.kind()))?;
        self.released_under(lock, serial, whole)
    }

    fn released_under(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, String> {
        let state = lock.0.state_dir();
        if !fs::canonicalize(self.state_dir()).is_ok_and(|own| own == state) {
            return Err("release: the owner lock is of another state directory".to_owned());
        }
        let (instance, boot) =
            (self.host().instance_and_boot()).ok_or("release: the host's identity")?;
        marked(state, &boot).map_err(|blocked| format!("release: {blocked}"))?;
        let (record, admitted) =
            (self.admitted_record(&lock, (&instance, &boot), serial, whole))
                .map_err(|refused| format!("release: the mappings file: {}", refused.code))?;
        let live = match self.host().0.resolve(&self.stated.request()) {
            Err(IdentityError::NotFound) => None,
            found => Some(found.map_err(|error| format!("release: the stated serial: {error:?}"))?),
        };
        if live.is_some_and(|live| !Resolved(live).sits_at(&admitted)) {
            let why = "release: the stated serial resolves at another address or namespace";
            return Err(why.to_owned());
        }
        let dir = handed(&lock, &record)
            .map_err(|refused| format!("release: the handoff directory: {refused}"))?;
        let copy = bind::mappings_path(&dir);
        let restoring = Restoring::of(self, &admitted);
        let released = self.binder.product_at(dir.clone(), restoring).release(&[]);
        let gone = matches!(fs::symlink_metadata(&copy), Err(error) if error.kind() == io::ErrorKind::NotFound);
        let unlinked = matches!(
            &released,
            Err(BindError::Step {
                step: "mappings",
                ..
            })
        );
        let removed = match released.is_ok() || (unlinked && gone) {
            true => discarded(&lock, &record),
            false => Ok(()),
        };
        let cleared = handoff_cleared(&dir).map_err(|error| {
            let kind = error.kind();
            format!("the handoff directory behind the product's release: {kind:?}")
        });
        let failed: Vec<String> = [
            released.map_err(|error| error.to_string()),
            removed,
            cleared,
        ]
        .into_iter()
        .filter_map(Result::err)
        .collect();
        match failed.is_empty() {
            true => Ok(admitted),
            false => Err(format!("release: {}", failed.join("; "))),
        }
    }
}

/// `Restoring` passes a `driver_override` write of the recorded address in two states of that address's driver link. With no driver and ahead of its own kernel-driver bind, it passes the kernel driver's name. On the kernel driver, it passes the admitted record's saved override while `local.holds(record)` is true.
struct Restoring<'r> {
    local: &'r Local,
    record: &'r Recorded,
    kernel: SysfsKernel,
    bound: Cell<bool>,
}

impl<'r> Restoring<'r> {
    fn of(local: &'r Local, record: &'r Recorded) -> Self {
        Self {
            local,
            record,
            kernel: SysfsKernel,
            bound: Cell::new(false),
        }
    }
}

impl Kernel for Restoring<'_> {
    fn write(&self, path: &Path, value: &str) -> io::Result<()> {
        let (host, bdf) = (self.local.host(), self.record.bdf());
        let overrides = path == host.0.pci(bdf).join("driver_override");
        let controls = [
            host.0.unbind_file(bind::VFIO),
            host.0.bind_file(KERNEL_DRIVER),
        ];
        if !(overrides || (value == bdf && controls.iter().any(|file| path == file))) {
            let why = "the write names another address than the record's";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
        }
        let saved = self.record.0.original_override.as_deref().unwrap_or("\n");
        let shown = || match host.0.driver_link(bdf) {
            Some(None) => !self.bound.get() && value == KERNEL_DRIVER,
            Some(Some(driver)) if driver == KERNEL_DRIVER => {
                value == saved && self.local.holds(self.record)
            }
            _ => false,
        };
        if overrides && !shown() {
            let why = "the recorded address does not show the recorded device";
            return Err(io::Error::new(io::ErrorKind::InvalidData, why));
        }
        self.kernel.write(path, value)?;
        if path == host.0.bind_file(KERNEL_DRIVER) && value == bdf {
            self.bound.set(true);
        }
        Ok(())
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        self.kernel.start(program, args)
    }

    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> io::Result<()> {
        self.kernel.solicit(netdev, hop)
    }

    fn settle(&self, interval: Duration) {
        self.kernel.settle(interval);
    }

    fn now(&self) -> Instant {
        self.kernel.now()
    }

    fn open_group(&self, path: &Path) -> io::Result<File> {
        self.kernel.open_group(path)
    }

    fn group_status(&self, group: &File) -> io::Result<u32> {
        self.kernel.group_status(group)
    }

    fn open_device(&self, node: &Path, claim: bool) -> io::Result<File> {
        self.kernel.open_device(node, claim)
    }

    fn device_geometry(&self, device: &File) -> io::Result<(u32, u64)> {
        self.kernel.device_geometry(device)
    }

    fn block_size(&self, device: &File) -> io::Result<u32> {
        self.kernel.block_size(device)
    }

    fn set_block_size(&self, device: &File, size: u32) -> io::Result<()> {
        self.kernel.set_block_size(device, size)
    }

    fn sync_device(&self, device: &File) -> io::Result<()> {
        self.kernel.sync_device(device)
    }
}

fn owned(var: Var<'_>, binder: Binder, word: Option<&str>) -> Result<Box<dyn Owner>, String> {
    let word = word.ok_or("the workload's kind word")?;
    Local::worded(var, binder, word).map(|local| Box::new(local) as Box<dyn Owner>)
}

fn measure_command(var: Var<'_>) -> i32 {
    command(var, &|binder| {
        Local::of(var, binder).map(|local| Box::new(local) as Box<dyn Steps>)
    })
}

fn owner_command(var: Var<'_>) -> i32 {
    owner_of(var, &|binder, word| owned(var, binder, word))
}

fn start_command(var: Var<'_>) -> i32 {
    start_of(var, &|binder, word| owned(var, binder, word))
}

fn stopping(var: Var<'_>, binder: Binder) -> Result<Box<dyn Owner>, String> {
    let local = Local::of(var, binder)?;
    local.recorded()?;
    let base = Reader(var).stop_base()?;
    if identity_serial(&base.state, &base).is_ok_and(|held| held != local.stated.serial) {
        return Err(
            "the state directory's device has another serial than the stated one".to_owned(),
        );
    }
    Ok(Box::new(local))
}

fn stop_command(var: Var<'_>) -> i32 {
    stop_of(var, &|binder, _| stopping(var, binder))
}

const NOTE: &str = "\
The shared usage text names the cases of kind ebs. This entry binds a local NVMe disk (kind nvme) or an st1
volume (kind hdd): run its own ignored case in place of the case that text names:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::binding::kinds::<case> --nocapture
with that text's variables and two of its own:
  KESTRIKE_CELL_VOLUME       the cache's name under nvme, the volume ID under hdd
  KESTRIKE_CELL_SERIAL       the disk's serial under nvme; unset under hdd
fill and check have one case for every kind, the case that text names, and read neither of these two
variables.";

fn told(line: std::fmt::Arguments<'_>) {
    let mut err = io::stderr().lock();
    let _ = err.write_fmt(line).and_then(|()| err.flush());
}

fn noted(status: i32, case: &str) -> i32 {
    if status == 2 {
        told(format_args!("{}\n", NOTE.replace("<case>", case)));
    }
    status
}

fn run(case: &str, command: fn(Var<'_>) -> i32) -> ! {
    let status = match limits_as_errors().and_then(|()| children_awaited()) {
        Ok(()) => command(&|name| std::env::var_os(name)),
        Err(reason) => {
            told(format_args!("cell: {reason}\n{USAGE}\n"));
            2
        }
    };
    std::process::exit(noted(status, case))
}

#[test]
#[ignore = "needs a cell: root, a disposable local NVMe disk or st1 volume that is bound or bindable, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme"]
fn measure() {
    let status = measure_command(&|name| std::env::var_os(name));
    std::process::exit(noted(status, "measure"));
}

#[test]
#[ignore = "needs a cell: root, a bound local NVMe disk or st1 volume, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme; start runs it as a unit"]
fn owner() {
    run("owner", owner_command);
}

#[test]
#[ignore = "needs a cell: root, a bound or bindable local NVMe disk or st1 volume, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme"]
fn start() {
    run("start", start_command);
}

#[test]
#[ignore = "needs a cell: root, a bound or bindable local NVMe disk or st1 volume, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme"]
fn stop() {
    run("stop", stop_command);
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;
