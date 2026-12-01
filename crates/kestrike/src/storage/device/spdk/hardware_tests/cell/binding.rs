//! Cell commands check the recorded EBS volume against the admitted serial through the owner lock, and name an EBS volume in each resolution and bind request.

use super::owner::Refused;
use crate::bind::{
    BindError, BindRequest, Binder, Controller, DeviceKind, DeviceRequest, Host, Mappings,
    MappingsError, NvmeBinding, OwnerLock, SysfsKernel, VfioPosture, WcManifest,
};

/// The EBS volume a mappings file records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recorded(NvmeBinding);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved(Controller);

/// `standing` requires `mappings.eni` to be `None` and `mappings.nvme` to contain an EBS binding. It returns the binding with `true` for `Ok(())` and `false` for `Err(MappingsError::Boot)`; other `check` errors fail validation.
pub(crate) fn standing(
    mappings: &Mappings,
    check: Result<(), MappingsError>,
) -> Result<(Recorded, bool), String> {
    if mappings.eni.is_some() {
        return Err("the mappings file records an ENI".to_owned());
    }
    let nvme = (mappings.nvme.as_ref()).ok_or("the mappings file records no volume")?;
    if nvme.kind != DeviceKind::Ebs {
        return Err("the mappings file records a device of another kind".to_owned());
    }
    match check {
        Ok(()) => Ok((Recorded(nvme.clone()), true)),
        Err(MappingsError::Boot) => Ok((Recorded(nvme.clone()), false)),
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
    host.resolve(&DeviceRequest::ebs(serial))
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
        device: Some(DeviceRequest::ebs(serial)),
        eni: None,
        posture: VfioPosture { allow_no_iommu },
        wc: manifest,
        others: &[],
    };
    Ok(binder.bind(&request)?.nvme.map(Recorded))
}

impl Recorded {
    pub(crate) fn serial(&self) -> &str {
        &self.0.serial
    }

    pub(crate) fn bdf(&self) -> &str {
        &self.0.bdf
    }

    pub(crate) fn nsid(&self) -> u32 {
        self.0.nsid
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.0.capacity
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
        self.0.nsid == expected.0.nsid
            && self.0.sector_size == expected.0.sector_size
            && self.0.capacity == expected.0.capacity
    }
}

pub(crate) fn moved(recorded: &Recorded, bdf: &str) -> Recorded {
    let mut moved = recorded.clone();
    moved.0.bdf = bdf.to_owned();
    moved
}

pub(crate) fn controller_of(recorded: &Recorded, (nsid, capacity): (u32, u64)) -> Resolved {
    let held = &recorded.0;
    Resolved(Controller {
        bdf: held.bdf.clone(),
        namespace: "nvme1n1".to_owned(),
        nsid,
        sector_size: held.sector_size,
        capacity,
        kind: held.kind,
        serial: held.serial.clone(),
        pci: held.pci,
    })
}

pub(crate) fn swapped(mappings: &Mappings, serial: &str, bdf: &str) -> Mappings {
    let mut other = mappings.clone();
    if let Some(nvme) = other.nvme.as_mut() {
        nvme.volume = serial.replacen("vol", "vol-", 1);
        nvme.serial = serial.to_owned();
        nvme.bdf = bdf.to_owned();
    }
    other
}

pub(crate) fn of_another_kind(mappings: &Mappings) -> Option<Mappings> {
    let mut other = mappings.clone();
    other.nvme.as_mut()?.kind = DeviceKind::Nvme;
    Some(other)
}
