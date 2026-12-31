//! The identity of a mappings record: the devices that it holds, by the record's own keys.

use std::fmt;

use super::eni::is_eni_id;
use super::host::volume_id_of;
use super::mappings::{Mappings, canonical_bdf};

/// `RecordIdentity` holds what a mappings record names of each device: the volume and the PCI address of its
/// controller, and the ID of its ENI. Its text is `nvme.volume=<id>,nvme.bdf=<address>,eni.id=<id>`, each value
/// as the record's line of that key prints it, with the first two left out for a record of an ENI alone and the
/// last for a record of a controller alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordIdentity {
    controller: Option<(String, String)>,
    eni: Option<String>,
}

impl RecordIdentity {
    /// `parse` reads the text of an identity, its parts in any order. It returns `None` for a key outside the
    /// three or given twice, a value outside its key's grammar, a volume with no address and an address with no
    /// volume. A volume's ID reads in either form, and the identity holds its `vol-` form, the one that a bind
    /// records. A record that holds the other form is one of another identity under either spelling.
    pub fn parse(text: &str) -> Option<Self> {
        let (mut volume, mut bdf, mut eni) = (None, None, None);
        for part in text.split(',') {
            let (key, value) = part.split_once('=')?;
            let checked = |form: fn(&str) -> bool| form(value).then(|| value.to_owned());
            let (held, value) = match key {
                "nvme.volume" => (&mut volume, volume_id_of(value)?),
                "nvme.bdf" => (&mut bdf, checked(canonical_bdf)?),
                "eni.id" => (&mut eni, checked(is_eni_id)?),
                _ => return None,
            };
            if held.replace(value).is_some() {
                return None;
            }
        }
        (volume.is_some() == bdf.is_some()).then(|| Self {
            controller: volume.zip(bdf),
            eni,
        })
    }

    /// Whether the identity is one of a record that holds an ENI.
    pub fn names_eni(&self) -> bool {
        self.eni.is_some()
    }

    pub(super) fn of(record: &Mappings) -> Self {
        let controller = record.nvme.as_ref();
        Self {
            controller: controller.map(|nvme| (nvme.volume.clone(), nvme.bdf.clone())),
            eni: record.eni.as_ref().map(|binding| binding.eni.id.clone()),
        }
    }
}

impl fmt::Display for RecordIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some((volume, bdf)) = &self.controller {
            write!(f, "nvme.volume={volume},nvme.bdf={bdf}")?;
        }
        match (&self.controller, &self.eni) {
            (Some(_), Some(eni)) => write!(f, ",eni.id={eni}"),
            (None, Some(eni)) => write!(f, "eni.id={eni}"),
            (_, None) => Ok(()),
        }
    }
}
