//! The bind request carries the device kind the operator specifies.

use std::fmt;

/// What the operator states a device is: an EBS volume, an instance storage
/// NVMe device or a rotating disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Ebs,
    Nvme,
    Hdd,
}

impl DeviceKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ebs => "ebs",
            Self::Nvme => "nvme",
            Self::Hdd => "hdd",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Ebs, Self::Nvme, Self::Hdd]
            .into_iter()
            .find(|kind| kind.name() == text)
    }
}

impl fmt::Display for DeviceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The width of the NVMe Identify serial field, the longest serial an
/// operator may state.
const SERIAL_MAX: usize = 20;

/// `is_serial` rejects `=` because the mappings file uses it as the
/// key-value separator.
pub fn is_serial(text: &str) -> bool {
    (1..=SERIAL_MAX).contains(&text.len())
        && text
            .bytes()
            .all(|byte| (b'!'..=b'~').contains(&byte) && byte != b'=')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceRequest<'r> {
    pub kind: DeviceKind,
    pub volume: &'r str,
    pub serial: Option<&'r str>,
}

impl<'r> DeviceRequest<'r> {
    pub fn stated(kind: Option<DeviceKind>, volume: &'r str, serial: Option<&'r str>) -> Self {
        Self {
            kind: kind.unwrap_or(DeviceKind::Ebs),
            volume,
            serial,
        }
    }

    #[cfg(test)]
    pub(crate) const fn ebs(volume: &'r str) -> Self {
        Self {
            kind: DeviceKind::Ebs,
            volume,
            serial: None,
        }
    }
}
