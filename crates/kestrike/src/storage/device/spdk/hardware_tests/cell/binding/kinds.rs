//! `KESTRIKE_CELL_KIND` selects `nvme` or `hdd`. When `KESTRIKE_CELL_KIND` is unset, the binder defaults to `nvme` if `KESTRIKE_CELL_SERIAL` is set and `hdd` otherwise. With a stated serial, `KESTRIKE_CELL_VOLUME` names the cache for either kind. Without a stated serial, the binder requires `hdd` and interprets `KESTRIKE_CELL_VOLUME` as an `st1` volume ID. The binder takes the PCI pair from the host identity row matching the selected kind and serial rule.
//!
//! A release that moves the function back to the kernel driver itself writes the saved override once the stated serial resolves to the recorded address, namespace and geometry. It reads that identity again at each poll for the time its caller has left, and a release whose time passes refuses with the record in place.

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;

mod prepare;

#[cfg(not(test))]
mod gated {
    pub(super) use super::prepare::{prepare_command, run};
}

#[cfg(test)]
mod gated;

#[cfg(test)]
mod gated_tests;

#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

use std::cell::Cell;
use std::fs::{self, File};
use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::time::{Duration, Instant};

use super::super::commands::{Owner, owner_of, start_of, stop_of};
use super::super::device::{no_iommu_allowed, pooled, started};
use super::super::exercise::{USAGE, identity_serial};
use super::super::inputs::Reader;
use super::super::measure::{
    Ahead, Left, NO_END, Reads, Steps, Unlocated, Untenured, command, located_by, marked, unlisted,
};
use super::super::owner::{Cpus, Refused};
use super::super::subcommands::Kinds;
use super::super::tools::{children_awaited, limits_as_errors};
use super::{
    Binder, Host, KERNEL_DRIVER, Manifest, OwnerLock, Recorded, Resolved, Unbound, Unshown,
    discard_vacant, discarded, handed, handoff_cleared, held_state, past, quiet, shown_by,
    state_held,
};
#[cfg(test)]
use super::{Handing, handing};
use crate::bind::{
    self, BindError, BindRequest, DeviceKind, DeviceRequest, IdentityError, Kernel, Mappings,
    MappingsError, NvmeBinding, SerialRule, Started, SysfsKernel, VfioPosture, format_pci,
    is_cache_volume, is_serial, serial_of,
};
use crate::native::Environment;
use crate::storage::device::{Assumed, assume_label};

pub(crate) const OWNER_CASE: &str =
    "storage::device::spdk::hardware_tests::cell::binding::kinds::owner";
pub(crate) const VOLUME: &str = "VOLUME";
pub(crate) const SERIAL: &str = "SERIAL";
pub(crate) const KIND: &str = "KIND";

type Var<'v> = &'v dyn Fn(&str) -> Option<std::ffi::OsString>;

/// When `KESTRIKE_CELL_SERIAL` is set, `KESTRIKE_CELL_VOLUME` names the cache and `serial` holds the stated serial. When `KESTRIKE_CELL_SERIAL` is unset, the binder requires `hdd`, interprets `KESTRIKE_CELL_VOLUME` as an `st1` volume ID and derives `serial` from it. The host identity row matching `kind` and `rule` supplies `pci`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stated {
    kind: DeviceKind,
    rule: SerialRule,
    given: String,
    volume: String,
    serial: String,
    pci: (u16, u16),
}

impl Stated {
    pub(crate) fn read(var: Var<'_>, host: &Host) -> Result<Self, String> {
        let reader = Reader(var);
        let holds = format!(
            "the cache's name beside {} or, under kind hdd, the volume ID of an st1 volume without it",
            Reader::name(SERIAL)
        );
        let given = (reader.text(VOLUME)).map_err(|refusal| format!("{refusal}: {holds}"))?;
        let named = |rule: &str| format!("{}: {rule}", Reader::name(VOLUME));
        let serial_rule = "1 to 20 printable ASCII characters with no space and no =";
        let stated = (reader.set(SERIAL)).map_err(|refusal| format!("{refusal}: {serial_rule}"))?;
        let word = Self::kind_word(&reader)?;
        let (rule, serial, vol) = match stated {
            Some(serial) if !is_serial(&serial) => {
                return Err(format!("{}: {serial_rule}", Reader::name(SERIAL)));
            }
            Some(serial) => {
                let rule = "the cache's name, vol- and 1 to 17 lowercase hexadecimal digits";
                let vol = serial_of(&given).filter(|_| is_cache_volume(&given));
                let vol = vol.ok_or_else(|| named(rule))?;
                (SerialRule::Stated, serial, vol)
            }
            None if word == Some(DeviceKind::Nvme) => {
                return Err(format!("kind nvme: {} is unset", Reader::name(SERIAL)));
            }
            None => {
                let vol = serial_of(&given);
                let vol = vol.ok_or_else(|| named("the volume ID of an st1 volume"))?;
                (SerialRule::VolumeId, vol.clone(), vol)
            }
        };
        let kind = word.unwrap_or(match rule {
            SerialRule::Stated => DeviceKind::Nvme,
            SerialRule::VolumeId => DeviceKind::Hdd,
        });
        let rows = host.0.identity_rows();
        let row = (rows.into_iter()).find(|row| row.kind == kind && row.serial == rule);
        let pci = row
            .map(|row| row.identity.pci)
            .ok_or("the kind's identity row")?;
        let volume = format!("vol-{}", &vol["vol".len()..]);
        Ok(Self {
            kind,
            rule,
            given,
            volume,
            serial,
            pci,
        })
    }

    fn kind_word(reader: &Reader<'_>) -> Result<Option<DeviceKind>, String> {
        let refused = |refusal: String| format!("{refusal}: nvme or hdd");
        match reader.set(KIND).map_err(refused)?.as_deref() {
            None => Ok(None),
            Some(word) => match DeviceKind::parse(word) {
                Some(kind @ (DeviceKind::Nvme | DeviceKind::Hdd)) => Ok(Some(kind)),
                _ => Err(refused(Reader::name(KIND))),
            },
        }
    }

    fn recorded(nvme: &NvmeBinding, host: &Host) -> Self {
        let rows = host.0.identity_rows();
        let row = (rows.iter()).find(|row| row.kind == nvme.kind && row.identity.pci == nvme.pci);
        let rule = match (row, nvme.kind) {
            (Some(row), _) => row.serial,
            (None, DeviceKind::Nvme) => SerialRule::Stated,
            (None, DeviceKind::Ebs | DeviceKind::Hdd) => SerialRule::VolumeId,
        };
        Self {
            kind: nvme.kind,
            rule,
            given: nvme.volume.clone(),
            volume: nvme.volume.clone(),
            serial: nvme.serial.clone(),
            pci: nvme.pci,
        }
    }

    pub(crate) fn named(&self, word: &str) -> Result<(), String> {
        let (serial, kind) = (Reader::name(SERIAL), Reader::name(KIND));
        match (DeviceKind::parse(word), self.rule) {
            (Some(named), _) if named == self.kind => Ok(()),
            (Some(DeviceKind::Nvme), SerialRule::VolumeId) => {
                Err(format!("kind nvme: {serial} is unset"))
            }
            (Some(DeviceKind::Nvme), SerialRule::Stated) => {
                Err(format!("kind nvme: {kind} states hdd"))
            }
            (Some(DeviceKind::Hdd), _) => Err(format!(
                "kind hdd: {serial} is stated for nvme unless {kind} states hdd"
            )),
            _ => Err(format!("kind {word}: these entries bind nvme or hdd alone")),
        }
    }

    pub(crate) fn request(&self) -> DeviceRequest<'_> {
        let serial = (self.rule == SerialRule::Stated).then_some(self.serial.as_str());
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
        let recorded = Recorded(nvme.clone(), mappings.clone());
        match check {
            Ok(()) => Ok((recorded, true)),
            Err(MappingsError::Boot) if super::boot_id(&mappings.boot) => Ok((recorded, false)),
            Err(MappingsError::Boot) => Err(format!("the mappings file: {}", super::UNFORMED_BOOT)),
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
    /// `recorded` performs an unlocked read of the state directory's record. A missing record yields `Ok(None)`; an instance ID mismatch yields `Err`. For a returned record, the boolean is `true` exactly when the stored boot ID matches the host's boot ID.
    fn recorded(&self) -> Result<Option<(Recorded, bool)>, String> {
        super::unlocked(self.state_dir(), |path| {
            match Mappings::read_regular(path) {
                Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                    Ok(None)
                }
                Err(error) => Err(format!("the mappings record: {error:?}")),
                Ok(mappings) if !super::boot_id(&mappings.boot) => {
                    Err(format!("the mappings record: {}", super::UNFORMED_BOOT))
                }
                Ok(mappings) => {
                    let shown = self.host().instance_and_boot();
                    let (instance, boot) = shown.ok_or("the host's identity")?;
                    if mappings.instance != instance {
                        return Err(format!(
                            "the mappings record: {:?}",
                            MappingsError::Instance
                        ));
                    }
                    let check = mappings.check_current(&instance, &boot);
                    self.stated.standing(&mappings, check).map(Some)
                }
            }
        })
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
        let wrote = bound.map_err(|error| unbound(&self.refused(&error), Some(&error)))?;
        match wrote.nvme.clone() {
            Some(nvme) if self.stated.other_part(&nvme).is_some() => {
                Err(self.misbound(Recorded(nvme, wrote)))
            }
            nvme => Ok(nvme.map(|nvme| Recorded(nvme, wrote))),
        }
    }

    /// On a parts mismatch, `misbound` attempts release using the identity recorded in `record`. The bind gives it no time of a caller, so the release reads the identity behind its own kernel-driver bind once.
    fn misbound(&self, record: Recorded) -> Unbound {
        let own = Self {
            binder: self.binder.clone(),
            stated: Stated::recorded(&record.0, self.binder.host()),
        };
        let released = OwnerLock::acquire(self.state_dir())
            .map_err(|error| format!("release: the owner lock: {:?}", error.kind()))
            .and_then(|lock| match lock.0.mappings() {
                Ok(standing) if standing == record.1 => {
                    own.release_under(lock, record.serial(), Some(&record), &|| Duration::ZERO)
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

    /// `sighted` resolves the stated serial and returns `Ok` when the controller is the stated one and sits at the address, namespace and geometry of `record`. An `Err` holds the read's answer and whether a later read can answer otherwise while the kernel driver lists the recorded function's controller. Such a listing gives these answers: no controller of the serial, a controller with no namespace, another namespace or geometry at the recorded address, and an answer that left an attribute unread (`unread`) while the listing holds an entry without it (`unlisted`). Every other answer states what the listing holds and stays as it is at a later read: a model or a PCI pair read as another kind's, more than one namespace, a second controller of the serial, another address, a listing that cannot be read whole, and an attribute that stays unread where every entry holds it. For that last answer, `sighted` resolves the serial again while the window is open, since an entry can gain the attribute between the first resolution and the listing check. If the second resolution leaves an attribute unread, `sighted` checks the listing for that attribute while the window is open. A window that ends before an attribute check leaves the listing pending.
    fn sighted(&self, record: &Recorded, ahead: Ahead<'_>) -> Result<(), (String, bool)> {
        let located = || {
            let read = self.located(record.serial());
            #[cfg(test)]
            tests::after_resolution();
            read
        };
        sighted_by(
            record,
            located,
            |name| self.unlisted(name, record.bdf(), ahead),
            ahead,
        )
    }

    /// Whether the listing holds an entry without what an answer left unread, by the name `unread` gives it: a controller without its `serial` while no controller holds a serial that cannot be read, the controller at `bdf` without its `model`, a namespace of that controller without its `nsid`, `size` or `queue/logical_block_size`, or the function at `bdf` without its `vendor` or `device`. The kernel driver adds an entry ahead of its attributes, so such an answer changes at a later read. An attribute that every such entry holds is unreadable or malformed where it stands, and so is a controller's function link or its own listing, which stand with its entry. An entry counts as one without the attribute only where its directory is on the mount of the host's sysfs root; an unreadable entry, function link, or attribute makes the whole scan incomplete.
    fn unlisted(&self, name: &str, bdf: &str, ahead: Ahead<'_>) -> bool {
        unlisted(self.host(), name, bdf, ahead)
    }

    fn stated_location(&self, serial: &str) -> Result<Resolved, StatedLocationError> {
        #[cfg(test)]
        if let Some(reason) = tests::stated_location_called() {
            return Err(StatedLocationError::Mismatch(reason));
        }
        if serial != self.stated.serial {
            let reason = LocationMismatch::Serial(serial.to_owned());
            return Err(StatedLocationError::Mismatch(reason));
        }
        let controller =
            (self.host().0.resolve(&self.stated.request())).map_err(|error| {
                match self.other_kinds(&error) {
                    Some(others) => {
                        StatedLocationError::Mismatch(LocationMismatch::Kind { error, others })
                    }
                    None => StatedLocationError::Identity(error),
                }
            })?;
        let stated = (
            self.stated.kind,
            self.stated.pci,
            self.stated.serial.as_str(),
        );
        match (controller.kind, controller.pci, controller.serial.as_str()) == stated {
            true => Ok(Resolved(controller)),
            false => Err(StatedLocationError::Mismatch(LocationMismatch::Controller)),
        }
    }

    fn other_kinds(&self, error: &IdentityError) -> Option<String> {
        let rows = self.host().0.identity_rows();
        let stated = self.stated.kind;
        let (read, holders): (String, Vec<DeviceKind>) = match error {
            IdentityError::KindModel {
                read: Some(model), ..
            } => {
                let holds = rows.iter().filter(|row| row.identity.model == model);
                (
                    format!("model {model:?}"),
                    holds.map(|row| row.kind).collect(),
                )
            }
            IdentityError::KindPci {
                read: Some(pci), ..
            } => {
                let holds = rows.iter().filter(|row| row.identity.pci == *pci);
                let pair = format!("PCI pair {}", format_pci(*pci));
                (pair, holds.map(|row| row.kind).collect())
            }
            _ => return None,
        };
        let mut others: Vec<String> = Vec::new();
        for kind in holders.into_iter().filter(|kind| *kind != stated) {
            let named = format!("kind {kind}");
            if !others.contains(&named) {
                others.push(named);
            }
        }
        (!others.is_empty()).then(|| {
            let others = others.join(" and ");
            format!(
                "the stated kind is {stated} and the identity table holds the {read} under {others}"
            )
        })
    }

    fn refused(&self, error: &BindError) -> String {
        let others = match error {
            BindError::Identity(identity) => self.other_kinds(identity),
            _ => None,
        };
        match others {
            Some(others) => format!("{error}: {others}"),
            None => error.to_string(),
        }
    }
}

enum StatedLocationError {
    Identity(IdentityError),
    Mismatch(LocationMismatch),
}

enum LocationMismatch {
    /// `Serial` carries the requested serial when it differs from the stated serial.
    Serial(String),
    /// `error` preserves the resolver's failure; `others` identifies the other kinds associated with that failure.
    Kind {
        error: IdentityError,
        others: String,
    },
    /// `Controller` indicates that resolution succeeded but the resolved controller failed the stated-controller check.
    Controller,
}

impl std::fmt::Display for LocationMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Serial(serial) => write!(f, "the serial {serial:?} is not the stated one"),
            Self::Kind { error, others } => write!(f, "{error:?}: {others}"),
            Self::Controller => {
                f.write_str("the controller's kind, PCI pair or serial is not the stated one")
            }
        }
    }
}

/// `sighted_by` is `Local::sighted` over its two reads: `located`, the resolver's read of the record's serial, and `unlisted`, whether the listing holds an entry without what an answer left unread.
fn sighted_by(
    record: &Recorded,
    located: impl Fn() -> Result<Resolved, Unlocated>,
    unlisted: impl Fn(&str) -> bool,
    ahead: Ahead<'_>,
) -> Result<(), (String, bool)> {
    if !ahead() {
        return Err((
            "the read's window ended ahead of resolution".to_owned(),
            false,
        ));
    }
    match located_by(located, unlisted, ahead)? {
        live if live.sits_at(record) => Ok(()),
        live if live.bdf() != record.bdf() => Err(("another address".to_owned(), false)),
        _ => Err(("another namespace or geometry".to_owned(), true)),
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
                let parked = |refused| format!("the mappings file: no file, and {refused}");
                return discard_vacant(lock).map(|()| None).map_err(parked);
            }
            Err(error) => return Err(format!("the mappings file: {error:?}")),
        };
        let check = mappings.check_current(instance, boot);
        self.stated.standing(&mappings, check).map(Some)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        (self.located(serial)).map_err(|unlocated| unlocated.answer)
    }

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        self.stated_location(serial).map_err(|error| match error {
            StatedLocationError::Identity(error) => super::unlocated(error),
            StatedLocationError::Mismatch(reason) => Unlocated {
                answer: reason.to_string(),
                absent: false,
                unread: None,
            },
        })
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
        state_held(Some(&lock), state).map_err(|_| refused(Refused::new("lock")))?;
        let pair = self.host().instance_and_boot();
        let (instance, now) = pair.ok_or_else(|| refused(Refused::new("host")))?;
        let serial = binding.serial();
        let nvme = self.admitted(&lock, (&instance, &now), serial, Some(binding));
        let nvme = nvme.map_err(refused)?;
        quiet(self.host(), &nvme, &held_state(&lock), boot).map_err(Untenured::marked)?;
        let start = pooled(self.host(), no_iommu_allowed(), started(cpus));
        let env = start(&nvme).map_err(refused)?;
        Ok((lock, env))
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        self.released(serial, whole, left)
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
        let mut passed = vec![
            (Reader::name(VOLUME), self.stated.given.clone()),
            (Reader::name(KIND), self.stated.kind.name().to_owned()),
        ];
        if let Some(serial) = self.stated.request().serial {
            passed.push((Reader::name(SERIAL), serial.to_owned()));
        }
        passed
    }

    fn read_names(&self) -> Vec<String> {
        vec![
            Reader::name(VOLUME),
            Reader::name(SERIAL),
            Reader::name(KIND),
        ]
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        let recorded = self.recorded()?;
        Ok(recorded.map(|(nvme, _)| nvme.serial().to_owned()))
    }

    #[cfg(test)]
    fn stated_volume(&self) -> Option<String> {
        Some(self.stated.volume.clone())
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
        ahead: Ahead<'_>,
    ) -> Result<Recorded, String> {
        self.released_within(lock, serial, whole, (SysfsKernel, left, ahead))
    }

    fn waits_behind_its_bind(&self) -> bool {
        true
    }
}

impl Local {
    /// `released` holds the owner lock from the stop-mark check through record admission, release on the handoff copy, conditional record removal, and handoff cleanup.
    fn released(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        let lock = OwnerLock::acquire(self.state_dir())
            .map_err(|error| format!("release: the owner lock: {:?}", error.kind()))?;
        self.release_under(lock, serial, whole, left)
    }

    /// `released_through` runs the release under `lock` with `kernel` as the seam that carries the product's writes and waits, and `left` as the time its caller has left for the wait behind the release's own bind.
    #[cfg(test)]
    fn released_through(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        (kernel, left): (impl Kernel, Left<'_>),
    ) -> Result<Recorded, String> {
        self.released_within(lock, serial, whole, (kernel, left, NO_END))
    }

    fn released_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        (kernel, left, ahead): (impl Kernel, Left<'_>, Ahead<'_>),
    ) -> Result<Recorded, String> {
        let state = held_state(&lock);
        if !fs::canonicalize(self.state_dir()).is_ok_and(|own| own == lock.0.state_dir()) {
            return Err("release: the owner lock is of another state directory".to_owned());
        }
        #[cfg(test)]
        handing(Handing::Checked);
        let (instance, boot) =
            (self.host().instance_and_boot()).ok_or("release: the host's identity")?;
        marked(&state, &boot).map_err(|blocked| format!("release: {blocked}"))?;
        let (record, admitted) =
            (self.admitted_record(&lock, (&instance, &boot), serial, whole))
                .map_err(|refused| format!("release: the mappings file: {}", refused.code))?;
        if left.absolute().is_some_and(|deadline| {
            !super::super::measure::inside((deadline.clock)(), deadline.end)
        }) {
            return Err(format!("release: {ENDED}"));
        }
        let live = match self.host().0.resolve(&self.stated.request()) {
            Err(IdentityError::NotFound) => None,
            found => Some(found.map_err(|error| format!("release: the stated serial: {error:?}"))?),
        };
        if live.is_some_and(|live| !Resolved(live).sits_at(&admitted)) {
            let why = "release: the stated serial resolves at another address or namespace";
            return Err(why.to_owned());
        }
        discard_vacant(&lock)
            .map_err(|refused| format!("release: the mappings file: {refused}"))?;
        let handoff = handed(&lock, &record)
            .map_err(|refused| format!("release: the handoff directory: {refused}"))?;
        let dir = handoff.anchored();
        let copy = bind::mappings_path(&dir);
        let restoring = Restoring::of(self, &admitted, kernel, left).ending(ahead);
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
        let cleared = handoff_cleared(&handoff).map_err(|error| {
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

/// `Restoring` carries the writes of the product's release on the handoff copy and limits them to the admitted record's address and to that record's `driver_override` values. It writes the saved override of a function on the kernel driver only once `shown` returns `Ok`.
///
/// The product's release unlinks the record behind a saved override that the guard passed. The bind's write says that the kernel driver took the function at the recorded address, and a function on `vfio-pci` lists no controller ahead of the move. So the read in `shown` is the release's one check that the function it moved holds the recorded device, at the time of that read.
struct Restoring<'r, K> {
    local: &'r Local,
    record: &'r Recorded,
    kernel: K,
    left: Left<'r>,
    ahead: Ahead<'r>,
    window: Cell<Option<RestoreWindow>>,
    bound: Cell<bool>,
    unbound: Cell<bool>,
}

#[derive(Clone, Copy)]
enum RestoreWindow {
    Caller {
        opened: u64,
        end: u64,
    },
    Kernel {
        opened: Instant,
        end: Option<Instant>,
    },
}

impl<'r, K: Kernel> Restoring<'r, K> {
    fn of(local: &'r Local, record: &'r Recorded, kernel: K, left: Left<'r>) -> Self {
        Self {
            local,
            record,
            kernel,
            left,
            ahead: NO_END,
            window: Cell::new(None),
            bound: Cell::new(false),
            unbound: Cell::new(false),
        }
    }

    fn ending(self, ahead: Ahead<'r>) -> Self {
        Self { ahead, ..self }
    }

    fn window(&self) -> RestoreWindow {
        let opened = || {
            let window = match self.left.absolute() {
                Some(deadline) => {
                    let end = deadline.reserved_end();
                    let opened = (deadline.clock)().unwrap_or(end);
                    RestoreWindow::Caller { opened, end }
                }
                None => {
                    let opened = self.kernel.now();
                    let end = opened.checked_add(self.left.remaining());
                    RestoreWindow::Kernel { opened, end }
                }
            };
            self.window.set(Some(window));
            window
        };
        self.window.get().unwrap_or_else(opened)
    }

    fn spent(&self) -> (Duration, Duration) {
        match self.window() {
            RestoreWindow::Caller { opened, end } => {
                let now = self.left.absolute().and_then(|deadline| (deadline.clock)());
                (
                    Duration::from_micros(end.saturating_sub(opened)),
                    Duration::from_micros(now.unwrap_or(end).saturating_sub(opened)),
                )
            }
            RestoreWindow::Kernel { opened, end } => (
                end.map_or(Duration::ZERO, |end| end.saturating_duration_since(opened)),
                self.kernel.now().saturating_duration_since(opened),
            ),
        }
    }

    fn ahead(&self) -> bool {
        match self.left.absolute() {
            Some(deadline) => super::super::measure::inside((deadline.clock)(), deadline.end),
            None => (self.ahead)(),
        }
    }
}

const UNFIT: &str = "the override does not fit the driver link of the recorded address";
const UNSHOWN: &str = "the recorded address does not show the recorded device";
const UNLINKED: &str =
    "the driver link of the recorded address shows no kernel driver behind the identity's read";
const UNTAKEN: &str =
    "the kernel driver's bind behind the guard's unbind does not show on the driver link";
const ENDED: &str = "the caller's end has passed or is unread ahead of the release's first write";
const ENDED_UNBOUND: &str =
    "the caller's end has passed or is unread behind the release's own unbind";
const ENDED_BOUND: &str = "the caller's end has passed or is unread behind the release's own bind";
const LATE_SHOWN: &str =
    "the read that showed the recorded device returned at or past the window's end";

impl<K: Kernel> Restoring<'_, K> {
    fn shown(&self) -> Result<(), String> {
        let (host, bdf) = (self.local.host(), self.record.bdf());
        let linked = || host.0.driver_link(bdf).flatten().as_deref() == Some(KERNEL_DRIVER);
        let read = shown_by(
            &self.kernel,
            self.bound.get(),
            &|| self.ahead(),
            || self.spent(),
            |ahead| self.local.sighted(self.record, ahead),
            linked,
        );
        read.map_err(|unshown| match unshown {
            Unshown::Ended => self.ended(),
            Unshown::Unlinked => UNLINKED.to_owned(),
            Unshown::Answered(answer) => format!("{UNSHOWN}: the read answered {answer}"),
            Unshown::Past(span, answer) => {
                past(UNSHOWN, span, &format!("the last read answered {answer}"))
            }
            Unshown::Late(span) => past(UNSHOWN, span, LATE_SHOWN),
        })
    }

    /// `restored` forwards one of the guard's own writes behind a refused override, and names the write where the kernel refuses it.
    fn restored(&self, what: &str, path: &Path, value: &str) -> Result<(), String> {
        let failed = |error: io::Error| format!("the guard's write of {what} failed: {error}");
        self.unended()?;
        self.kernel.write(path, value).map_err(failed)
    }

    fn unended(&self) -> Result<(), String> {
        match self.ahead() {
            true => Ok(()),
            false => Err(self.ended()),
        }
    }

    fn ended(&self) -> String {
        let ended = if self.bound.get() {
            ENDED_BOUND
        } else if self.unbound.get() {
            ENDED_UNBOUND
        } else {
            ENDED
        };
        ended.to_owned()
    }

    /// `unfit` runs the admitted record's restore behind a refused override and returns the refusal's words. When `self` bound the function and the link shows the kernel driver, it writes the saved override once `shown` returns `Ok`. When `self` forwarded the `vfio-pci` unbind, has yet to bind the function and the link shows an unbound function, it writes `KERNEL_DRIVER` as the override and the recorded address to `bind`, and the saved override once a fresh read of the link shows the kernel driver and `shown` returns `Ok`. In every other state it writes nothing. The words name the first step of the restore that did not hold, and that the saved override stays unwritten.
    fn unfit(
        &self,
        (path, saved): (&Path, &str),
        link: &Option<Option<String>>,
        bind: &Path,
    ) -> String {
        let (host, bdf) = (self.local.host(), self.record.bdf());
        let on_kernel = link.as_ref().map(Option::as_deref) == Some(Some(KERNEL_DRIVER));
        let restore = || {
            if on_kernel && self.bound.get() {
                self.shown()?;
                self.unended()?;
                self.restored("the saved override", path, saved)?;
            } else if *link == Some(None) && self.unbound.get() && !self.bound.get() {
                self.restored(
                    "the kernel driver's name as the override",
                    path,
                    KERNEL_DRIVER,
                )?;
                self.restored(
                    "the recorded address to the kernel driver's bind file",
                    bind,
                    bdf,
                )?;
                self.bound.set(true);
                if host.0.driver_link(bdf).flatten().as_deref() != Some(KERNEL_DRIVER) {
                    return Err(UNTAKEN.to_owned());
                }
                self.shown()?;
                self.unended()?;
                self.restored("the saved override", path, saved)?;
            }
            Ok(())
        };
        match restore() {
            Ok(()) => UNFIT.to_owned(),
            Err(why) => format!("{UNFIT}; {why}, and the saved override stays unwritten"),
        }
    }
}

impl<K: Kernel> Kernel for Restoring<'_, K> {
    /// `write` accepts the recorded address for the `vfio-pci` unbind file or the kernel driver's bind file. For the recorded function's `driver_override`, `write` accepts `KERNEL_DRIVER` when the driver link shows an unbound function and `self` has yet to bind it. When the link shows the kernel driver, `write` accepts the saved override (`"\n"` if absent) once `shown` returns `Ok`. Every other override request returns an error behind the restore of `unfit`.
    fn write(&self, path: &Path, value: &str) -> io::Result<()> {
        let (host, bdf) = (self.local.host(), self.record.bdf());
        let overrides = path == host.0.pci(bdf).join("driver_override");
        let controls = [
            host.0.unbind_file(bind::VFIO),
            host.0.bind_file(KERNEL_DRIVER),
        ];
        let control = controls.iter().any(|file| path == file);
        if !(overrides || control || path.ends_with("driver_override")) {
            let why = "the write names another control file than the release's two";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
        }
        if !(overrides || (control && value == bdf)) {
            let why = "the write names another address than the record's";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
        }
        let saved = self.record.0.original_override.as_deref().unwrap_or("\n");
        let link = host.0.driver_link(bdf);
        let (fits, on_kernel) = match link.as_ref().map(Option::as_deref) {
            Some(None) => (!self.bound.get() && value == KERNEL_DRIVER, false),
            Some(Some(KERNEL_DRIVER)) => (value == saved, true),
            _ => (false, false),
        };
        if overrides && !fits {
            let why = self.unfit((path, saved), &link, &controls[1]);
            return Err(io::Error::new(io::ErrorKind::InvalidData, why));
        }
        self.unended()
            .map_err(|why| io::Error::new(io::ErrorKind::TimedOut, why))?;
        if overrides && on_kernel {
            let unshown = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
            self.shown().map_err(unshown)?;
            self.unended()
                .map_err(|why| io::Error::new(io::ErrorKind::TimedOut, why))?;
        }
        #[cfg(test)]
        let scripted = tests::control_write(path, value);
        #[cfg(not(test))]
        let scripted = None::<io::Result<()>>;
        match scripted {
            Some(result) => result?,
            None => self.kernel.write(path, value)?,
        }
        if path == host.0.bind_file(KERNEL_DRIVER) && value == bdf {
            self.bound.set(true);
        }
        if path == controls[0].as_path() {
            self.unbound.set(true);
        }
        Ok(())
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        self.kernel.start(program, args)
    }

    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        self.kernel.start_listing(program, args, stdout)
    }

    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<crate::bind::Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        self.kernel.start_settled_listing(program, args, census)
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

fn measuring(var: Var<'_>, binder: Binder) -> Result<Box<dyn Steps>, String> {
    Local::of(var, binder).map(|local| Box::new(local) as Box<dyn Steps>)
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the composed measure, a module of the test build, alone calls it"
    )
)]
pub(crate) fn by_kind(var: Var<'_>, word: &str, binder: Binder) -> Result<Box<dyn Steps>, String> {
    match word == super::KIND {
        true => Ok(Box::new(binder)),
        false => measuring(var, binder),
    }
}

/// # Safety
///
/// If `var("KESTRIKE_CELL_STEP")` returns a value, the caller transfers sole ownership of both descriptors named by that value.
unsafe fn measure_command(var: Var<'_>) -> i32 {
    // SAFETY: the caller of `measure_command` transfers the ownership that `command` requires.
    unsafe { command(var, &|binder| measuring(var, binder)) }
}

fn owner_command(var: Var<'_>) -> i32 {
    owner_of(var, &|binder, word| owned(var, binder, word))
}

fn start_command(var: Var<'_>) -> i32 {
    let kind = |binder, word: Option<&str>| owned(var, binder, word);
    start_of(var, &super::super::holds::owning(var, &kind))
}

/// `stop_by` runs `stopping` before `stop_run` acquires the lifecycle lock. `stop_run` repeats the preflight under the lifecycle lock before listing units. Each preflight reads the mappings record. If `identity_serial` returns a serial for the command's base, which it does for an identity record that is present, well formed and of this run, cycle and size, `stopping` requires it to match `local.stated.serial`. Otherwise, `stopping` continues with the remaining checks. If the mappings record is missing or its boot ID differs from the host's, `stopping` passes `local.stated.serial` to `stated_location`, satisfying its serial check. `stopping` rejects the stop on `Mismatch` and permits it on an `Identity` error. `stop_run` chooses between ending the units alone and settling the device by its own reread of the identity record under the lifecycle lock.
fn stopping(var: Var<'_>, binder: Binder) -> Result<Box<dyn Owner>, String> {
    let local = Local::of(var, binder)?;
    let recorded = local.recorded()?;
    let base = Reader(var).stop_base()?;
    if identity_serial(local.state_dir(), &base).is_ok_and(|held| held != local.stated.serial) {
        return Err(
            "the state directory's device has another serial than the stated one".to_owned(),
        );
    }
    let current = recorded.is_some_and(|(_, current)| current);
    if !current {
        match local.stated_location(&local.stated.serial) {
            Err(StatedLocationError::Mismatch(
                reason @ (LocationMismatch::Serial(_)
                | LocationMismatch::Kind { .. }
                | LocationMismatch::Controller),
            )) => return Err(format!("the stated serial: {reason}")),
            Ok(_) | Err(StatedLocationError::Identity(_)) => {}
        }
    }
    Ok(Box::new(local))
}

fn stop_command(var: Var<'_>) -> i32 {
    stop_of(var, &|binder, _| stopping(var, binder))
}

const NOTE: &str = "\
The shared usage text names the cases of kind ebs. This entry binds a local NVMe disk (kind nvme), an st1
volume (kind hdd) or a directly attached rotating disk (kind hdd with a stated serial): run its own ignored
case, or the measure binary's subcommand kinds-<case>, in place of the case that text names:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::binding::kinds::<case> --nocapture
  <binary> kinds-<case>
with that text's variables and three of its own:
  KESTRIKE_CELL_VOLUME       the cache's name under nvme, the volume ID under hdd of an st1 volume; the
                             cache's name under hdd of a directly attached disk
  KESTRIKE_CELL_SERIAL       the disk's serial under nvme; unset under hdd of an st1 volume; the disk's
                             serial under hdd of a directly attached disk
  KESTRIKE_CELL_KIND         nvme or hdd, the kind this entry binds; hdd beside KESTRIKE_CELL_SERIAL names a
                             directly attached disk. Where unset, a stated serial selects nvme and an unset
                             serial hdd. The workload's kind must be the selected one, and start hands its
                             owner the selected kind
fill and check have one case for every kind, storage::device::spdk::hardware_tests::cell::commands::fill and
storage::device::spdk::hardware_tests::cell::commands::check, and read the variables of the usage text of owner,
start, fill, stop and check alone.
While the record of a directly attached disk stands, from start's bind to the release behind stop, the read of
the record by fill and check admits it where the disk's stated serial is the serial of its cache name, and fill
and check exit 2 with any other stated serial: that read holds a record of kind hdd to the serial of its volume
ID, and a cache name's serial is the name without its hyphen.
A disk whose Identify data reports a volatile write cache binds. The owner's and the measure's own hand-back of
it behind a driver that attached it follows that driver's proven stop; stop's release of it holds the mark of an
unproven driver stop in this boot as a refusal, beside its checks of the lock, the record and the device. Its
volume's open and the measure's zeroing refuse it at the persistence profile.";

const PARTING: &str = "\
Under these two kinds the owner's release behind its stop takes the end of the parting that the shared text
states: it waits for the device until 100 ms ahead of that end. The owner admits its release, and an answer of
the release, ahead of that end alone, and holds an answer at or behind that end as a refusal. A write of the
release in flight at that end can return after the end. The owner attempts to publish status 1 if the write
returns before the service manager ends it. Where that end has passed or is unread at the owner's check ahead
of its release, the owner leaves the device as it stands, keeps the record for this entry's stop case,
storage::device::spdk::hardware_tests::cell::binding::kinds::stop, attempts to publish status 1 and
exits 1. Where the end passes during a release that returns its record, the record is gone and the owner
attempts to publish status 1 and exits 1 with the block node unread.
An owner that fails ahead of its open hands the device back with seven sixteenths of the limit for its
release's wait, or with none where the unit's stop is already requested. The block node must answer a
whole read before a separate limit ends. Resolution runs on the caller; an in-flight resolution can
outlast that limit. The caller stops waiting for an in-flight node open or read at the limit.
An owner whose open is refused or whose announcement fails parts as an owner behind its stop does, under a
parting that ends seven sixteenths of the limit behind its start, and makes no device step where the unit's
stop is already requested.";

fn note(case: &str) -> String {
    let note = NOTE.replace("<case>", case);
    match case {
        "measure" => note,
        _ => format!("{note}\n{PARTING}"),
    }
}

fn noted(status: i32, case: &str) -> i32 {
    if status == 2 {
        super::super::said::written(&note(case));
    }
    status
}

pub(crate) fn labelled(var: Var<'_>) -> Option<Assumed> {
    let stated = Stated::read(var, &Host::system()).ok()?;
    assert!(
        !crate::storage::device::acceptance::serving_selected(stated.kind),
        "the serving gate accepts kind {} ahead of its selection",
        stated.kind
    );
    Some(assume_label(stated.kind))
}

fn run(case: &str, command: fn(Var<'_>) -> i32) -> ! {
    super::super::said::entered();
    let _labelled = labelled(&|name| std::env::var_os(name));
    let status = match limits_as_errors().and_then(|()| children_awaited()) {
        Ok(()) => command(&|name| std::env::var_os(name)),
        Err(reason) => {
            super::super::said::written(&format_args!("cell: {reason}\n{USAGE}"));
            2
        }
    };
    std::process::exit(noted(status, case))
}

#[cfg_attr(
    test,
    expect(dead_code, reason = "the cases run each command through its own case")
)]
pub(crate) fn kinds_subcommand(kinds: Kinds) -> ! {
    match kinds {
        Kinds::Measure => measured(),
        Kinds::Owner => run("owner", owner_command),
        Kinds::Start => run("start", start_command),
        Kinds::Stop => run("stop", stop_command),
        Kinds::Prepare => gated::run("prepare", gated::prepare_command),
    }
}

#[test]
#[ignore = "needs a cell: root, a disposable local NVMe disk, directly attached HDD or st1 volume that is bound or bindable, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme and for a directly attached HDD, which also states KESTRIKE_CELL_KIND=hdd"]
fn measure() {
    measured();
}

fn measured() -> ! {
    super::super::said::entered();
    let _labelled = labelled(&|name| std::env::var_os(name));
    let status = match super::super::counted::stand(&|name| std::env::var_os(name)) {
        // SAFETY: If `KESTRIKE_CELL_STEP` is set, this process must own both named descriptors exclusively. `measured` calls `measure_command` once and exits.
        Ok(()) => unsafe { measure_command(&|name| std::env::var_os(name)) },
        Err(why) => {
            super::super::said::written(&format_args!("cell: {why}"));
            2
        }
    };
    std::process::exit(noted(status, "measure"));
}

#[test]
#[ignore = "needs a cell: root, a bound local NVMe disk, directly attached HDD or st1 volume, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme and for a directly attached HDD, which also states KESTRIKE_CELL_KIND=hdd; start runs it as a unit"]
fn owner() {
    run("owner", owner_command);
}

#[test]
#[ignore = "needs a cell: root, a bound or bindable local NVMe disk, directly attached HDD or st1 volume, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme and for a directly attached HDD, which also states KESTRIKE_CELL_KIND=hdd"]
fn start() {
    run("start", start_command);
}

#[test]
#[ignore = "needs a cell: root, a bound or bindable local NVMe disk, directly attached HDD or st1 volume, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme and for a directly attached HDD, which also states KESTRIKE_CELL_KIND=hdd"]
fn stop() {
    run("stop", stop_command);
}

#[test]
#[ignore = "needs a cell: root, a state directory that holds no host-local record, and the variables KESTRIKE_CELL_KIND, KESTRIKE_CELL_STATE, KESTRIKE_CELL_INSTANCE, KESTRIKE_CELL_VOLUME and KESTRIKE_CELL_ATTACHMENT of the gated guide with KESTRIKE_CELL_SERIAL for nvme; the exercise's step prepare runs it once a cycle, ahead of the first start"]
fn gated_prepare() {
    gated::run("prepare", gated::prepare_command);
}

#[test]
#[ignore = "needs a cell: root, a bound or bindable local NVMe disk or st1 volume, a state directory whose host-local record holds the fixture pair, the KESTRIKE_CELL_* variables of the usage text, KESTRIKE_CELL_KIND and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme"]
fn gated_start() {
    gated::run("start", gated::start_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk or st1 volume that this entry's start bound, a state directory whose host-local record holds the fixture pair and the KESTRIKE_CELL_* variables of the usage text; this entry's start runs it as a unit"]
fn gated_owner() {
    gated::run("owner", gated::owner_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk or st1 volume that this entry's start bound, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text, KESTRIKE_CELL_KIND and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme, and the instant and stream variables the start was given"]
fn gated_fill() {
    gated::run("fill", gated::fill_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk or st1 volume whose owner this entry's start launched, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme"]
fn gated_kill() {
    gated::run("kill", gated::kill_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk or st1 volume that this entry's start bound behind a kill, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text, KESTRIKE_CELL_KIND and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme; a cycle runs it at most once behind one start"]
fn gated_reuse() {
    gated::run("reuse", gated::reuse_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk or st1 volume that this entry's start bound behind a kill, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text, KESTRIKE_CELL_KIND and KESTRIKE_CELL_VOLUME, with KESTRIKE_CELL_SERIAL for nvme"]
fn gated_check() {
    gated::run("check", gated::check_command);
}

#[test]
#[ignore = "needs a cell: root, a local NVMe disk or st1 volume whose last gated start has ended, a second blank disk of the same kind attached to this instance at KESTRIKE_CELL_DEVICE, the KESTRIKE_CELL_* variables of the usage text and the second disk's words of the gated guide; it surveys for six to seven minutes"]
fn gated_loop() {
    gated::run("loop", gated::loop_command);
}

#[test]
#[ignore = "needs a cell: root, an st1 volume whose gated owner stopped cleanly with its device handed back, at KESTRIKE_CELL_DEVICE, and the variables of gated_prepare for that volume; it keeps the volume's root area in the state directory and zeroes it on the volume"]
fn gated_blank() {
    gated::run("blank", gated::blank_command);
}

#[test]
#[ignore = "needs a cell: root, a cycle whose loop moved the shard and whose successor stopped cleanly, the former disk at KESTRIKE_CELL_DEVICE and the variables of gated_prepare for that disk; it writes the former disk's records again and, on an st1 volume, the kept root area"]
fn gated_return() {
    gated::run("return", gated::return_command);
}
