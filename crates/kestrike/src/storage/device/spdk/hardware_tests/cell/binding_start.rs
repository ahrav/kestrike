//! Cell commands check the recorded EBS volume against the admitted serial through the owner lock, and name the volume by its serial in each resolution and bind request.

use super::owner::Refused;
use crate::bind::{
    BindError, BindRequest, Binder, Controller, Host, Mappings, MappingsError, NvmeBinding,
    OwnerLock, SysfsKernel, VfioPosture, WcManifest, serial_of,
};

/// `Recorded.serial` identifies the same EBS volume as `Recorded.nvme.volume`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recorded {
    nvme: NvmeBinding,
    serial: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved(Controller);

/// `standing` accepts a boot mismatch so callers can identify a volume recorded on a previous boot. The flag indicates whether the recorded boot matches.
pub(crate) fn standing(
    mappings: &Mappings,
    check: Result<(), MappingsError>,
) -> Result<(Recorded, bool), String> {
    if mappings.eni.is_some() {
        return Err("the mappings file records an ENI".to_owned());
    }
    let nvme = (mappings.nvme.as_ref()).ok_or("the mappings file records no volume")?;
    let serial = serial_of(&nvme.volume).ok_or("the mappings file records no volume ID")?;
    let recorded = Recorded {
        nvme: nvme.clone(),
        serial,
    };
    match check {
        Ok(()) => Ok((recorded, true)),
        Err(MappingsError::Boot) => Ok((recorded, false)),
        Err(error) => Err(format!("the mappings file: {error:?}")),
    }
}

/// `held` returns `Ok(None)` for a missing mappings file. For an accepted record, it returns the volume and a flag indicating whether the recorded boot matches `boot`.
pub(crate) fn held(
    lock: &OwnerLock,
    (instance, boot): (&str, &str),
) -> Result<Option<(Recorded, bool)>, String> {
    let mappings = match lock.mappings() {
        Ok(mappings) => mappings,
        Err(MappingsError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(format!("the mappings file: {error:?}")),
    };
    let check = mappings.check_current(instance, boot);
    standing(&mappings, check).map(Some)
}

/// `admitted_volume` reads the mappings file through `lock` and returns its volume when the file's instance and boot match, the recorded serial equals `serial`, and the record equals `whole` when `whole` is `Some`.
pub(crate) fn admitted_volume(
    lock: &OwnerLock,
    (instance, boot): (&str, &str),
    serial: &str,
    whole: Option<&Recorded>,
) -> Result<Recorded, Refused> {
    let mappings = lock.mappings().map_err(|_| Refused::new("mappings"))?;
    let check = mappings.check_current(instance, boot);
    match standing(&mappings, check) {
        Ok((nvme, true))
            if nvme.serial() == serial && whole.is_none_or(|expected| *expected == nvme) =>
        {
            Ok(nvme)
        }
        Ok((_, true)) => Err(Refused::new("mappings-volume")),
        _ => Err(Refused::new("mappings")),
    }
}

pub(crate) fn resolved(host: &Host, serial: &str) -> Result<Resolved, String> {
    host.resolve(serial)
        .map(Resolved)
        .map_err(|error| format!("{error:?}"))
}

pub(crate) fn bind(
    binder: &Binder<SysfsKernel>,
    serial: &str,
    manifest: &WcManifest,
    allow_no_iommu: bool,
) -> Result<Option<Recorded>, BindError> {
    let request = BindRequest {
        volume: Some(serial),
        eni: None,
        posture: VfioPosture { allow_no_iommu },
        wc: manifest,
        others: &[],
    };
    let Some(nvme) = binder.bind(&request)?.nvme else {
        return Ok(None);
    };
    Ok(serial_of(&nvme.volume).map(|serial| Recorded { nvme, serial }))
}

impl Recorded {
    pub(crate) fn serial(&self) -> &str {
        &self.serial
    }

    pub(crate) fn bdf(&self) -> &str {
        &self.nvme.bdf
    }

    pub(crate) fn nsid(&self) -> u32 {
        self.nvme.nsid
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.nvme.capacity
    }
}

impl Resolved {
    pub(crate) fn namespace(&self) -> &str {
        &self.0.namespace
    }

    pub(crate) fn bdf(&self) -> &str {
        &self.0.bdf
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.0.capacity
    }

    pub(crate) fn same_namespace(&self, expected: &Recorded) -> bool {
        self.0.nsid == expected.nvme.nsid
            && self.0.sector_size == expected.nvme.sector_size
            && self.0.capacity == expected.nvme.capacity
    }
}

pub(crate) fn moved(recorded: &Recorded, bdf: &str) -> Recorded {
    let mut moved = recorded.clone();
    moved.nvme.bdf = bdf.to_owned();
    moved
}

pub(crate) fn controller_of(recorded: &Recorded, (nsid, capacity): (u32, u64)) -> Resolved {
    let held = &recorded.nvme;
    Resolved(Controller {
        bdf: held.bdf.clone(),
        namespace: "nvme1n1".to_owned(),
        nsid,
        sector_size: held.sector_size,
        capacity,
    })
}

pub(crate) fn swapped(mappings: &Mappings, serial: &str, bdf: &str) -> Mappings {
    let mut other = mappings.clone();
    if let Some(nvme) = other.nvme.as_mut() {
        nvme.volume = serial.replacen("vol", "vol-", 1);
        nvme.bdf = bdf.to_owned();
    }
    other
}

/// `Mappings` treats each NVMe binding as an EBS volume binding.
pub(crate) fn of_another_kind(_: &Mappings) -> Option<Mappings> {
    None
}
