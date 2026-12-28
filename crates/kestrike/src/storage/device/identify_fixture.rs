//! Identify pages built by hand: each fixture writes the fields it names at
//! their NVMe and EBS byte offsets, plus a fixed firmware, version and the
//! size `facts_sized` takes, and zeroes every other byte.
//!
//! [`NVME_CD01`], [`HDD_CD02`] and [`HDD_8061`] use decoded Identify values
//! from their respective device captures. The instance storage fixtures use
//! synthetic serials.

use super::identify::{
    AttachFacts, AttachedIdentity, BlockWrite, IDENTIFY_LEN, IdentifyRaw, IdentifySnapshot,
    ReadShare, TransferLimits,
};

pub(crate) const SERIAL: &str = "vol0123456789abcdef0";
const EBS_MODEL: &str = "Amazon Elastic Block Store";
#[cfg(test)]
pub(crate) const INSTANCE_MODEL: &str = "Amazon EC2 NVMe Instance Storage";
/// 64 GiB of 512-byte blocks.
#[cfg(test)]
pub(crate) const SECTORS: u64 = 1 << 27;
/// SPDK's PCIe transport caps each command at 503 controller memory pages.
/// The fixtures use 4,096-byte pages. A namespace's largest transfer is the
/// smaller of this cap and the transfer MDTS admits.
#[cfg(test)]
pub(crate) const PCIE_MAX_TRANSFER: u32 = 503 * 4096;

/// The Identify fields a fixture sets beside its fixed firmware and version and its size.
#[derive(Clone, Copy)]
pub(crate) struct Fields {
    pub(crate) vid: u16,
    /// The controller serial at controller bytes 4 to 23, and the attached identity's serial.
    pub(crate) serial: &'static str,
    pub(crate) model: &'static str,
    /// MDTS, at controller byte 77.
    pub(crate) mdts: u8,
    /// CTRATT, at controller bytes 96 to 99.
    pub(crate) ctratt: u32,
    /// ONCS, at controller bytes 520 and 521.
    pub(crate) oncs: u16,
    pub(crate) vwc: u8,
    pub(crate) awun: u16,
    pub(crate) awupf: u16,
    pub(crate) nsfeat: u8,
    pub(crate) lbads: u8,
    pub(crate) nawun: u16,
    pub(crate) nawupf: u16,
    pub(crate) nabo: u16,
    pub(crate) nabspf: u16,
    /// NTWPU, NTWPG and NTWPB, written at namespace bytes 640 to 647.
    pub(crate) vendor: Option<(u16, u16, u32)>,
    pub(crate) limits: TransferLimits,
}

/// An EBS volume with VWC 0, NSFEAT 0x12 (bits 1 and 4),
/// NAWUPF 31, NABO 0, NABSPF 31, NTWPU 31, NTWPG 7, NTWPB 31, 512-byte
/// blocks, no stripe and 256 KiB commands.
pub(crate) const EBS: Fields = Fields {
    vid: 0x1d0f,
    serial: SERIAL,
    model: EBS_MODEL,
    mdts: 6,
    ctratt: 0,
    oncs: 0,
    vwc: 0,
    awun: 0,
    awupf: 0,
    nsfeat: 0x12,
    lbads: 9,
    nawun: 0,
    nawupf: 31,
    nabo: 0,
    nabspf: 31,
    vendor: Some((31, 7, 31)),
    limits: TransferLimits {
        namespace_max: 262_144,
        boundary: 0,
        command: 262_144,
    },
};

/// An [`EBS`] volume that reports extended host IDs (CTRATT bit 0) and
/// reservations (ONCS bit 5).
#[cfg(test)]
pub(crate) const RESERVING_EBS: Fields = Fields {
    ctratt: 1,
    oncs: 1 << 5,
    ..EBS
};

/// The `nvme` device at PCI ID `1d0f:cd01`.
#[cfg(test)]
pub(crate) const NVME_CD01: Fields = Fields {
    vid: 0x1d0f,
    serial: "AWS1F2E3D4C5B6A79801",
    model: INSTANCE_MODEL,
    mdts: 5,
    ctratt: 0,
    oncs: 0x4,
    vwc: 0,
    awun: 0,
    awupf: 0,
    nsfeat: 0,
    lbads: 9,
    nawun: 0,
    nawupf: 0,
    nabo: 0,
    nabspf: 0,
    vendor: None,
    limits: TransferLimits {
        namespace_max: 131_072,
        boundary: 0,
        command: 131_072,
    },
};

/// The `hdd` device at PCI ID `1d0f:cd02`. MDTS 9 admits 2,097,152 bytes;
/// the namespace maximum is [`PCIE_MAX_TRANSFER`], the smaller of the two.
#[cfg(test)]
pub(crate) const HDD_CD02: Fields = Fields {
    vid: 0x1d0f,
    serial: "AWS1F2E3D4C5B6A79802",
    model: INSTANCE_MODEL,
    mdts: 9,
    ctratt: 0,
    oncs: 0,
    vwc: 1,
    awun: 0,
    awupf: 0,
    nsfeat: 0,
    lbads: 9,
    nawun: 0,
    nawupf: 0,
    nabo: 0,
    nabspf: 0,
    vendor: None,
    limits: TransferLimits {
        namespace_max: PCIE_MAX_TRANSFER,
        boundary: 0,
        command: 262_144,
    },
};

/// The `hdd` device at PCI ID `1d0f:8061`, an EBS volume. The fixture
/// assumes [`EBS`]'s vendor unit triple, so NTWPU equals NAWUPF.
#[cfg(test)]
pub(crate) const HDD_8061: Fields = Fields {
    vid: 0x1d0f,
    serial: SERIAL,
    model: EBS_MODEL,
    mdts: 6,
    ctratt: 0,
    oncs: 0,
    vwc: 0,
    awun: 0,
    awupf: 0,
    nsfeat: 0x12,
    lbads: 9,
    nawun: 31,
    nawupf: 31,
    nabo: 0,
    nabspf: 31,
    vendor: Some((31, 7, 31)),
    limits: TransferLimits {
        namespace_max: 262_144,
        boundary: 0,
        command: 262_144,
    },
};

fn put(page: &mut [u8; IDENTIFY_LEN], at: usize, bytes: &[u8]) {
    page[at..at + bytes.len()].copy_from_slice(bytes);
}

/// These Identify fields describe namespace sharing and reservation
/// capabilities.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct Sharing {
    pub(crate) nmic: u8,
    pub(crate) rescap: u8,
    pub(crate) cmic: u8,
    pub(crate) ctratt: u32,
    pub(crate) oncs: u16,
}

#[cfg(test)]
pub(crate) const MULTI_ATTACH_IO2: Sharing = Sharing {
    nmic: 0x1,
    rescap: 0x7f,
    cmic: 0,
    ctratt: 0x1,
    oncs: 0x20,
};

#[cfg(test)]
pub(crate) fn shared(read: Sharing) -> AttachFacts {
    let fields = Fields {
        ctratt: read.ctratt,
        oncs: read.oncs,
        ..EBS
    };
    edited(facts(fields), |controller, namespace| {
        controller[76] = read.cmic;
        (namespace[30], namespace[31]) = (read.nmic, read.rescap);
    })
}

/// `edit` receives the Identify Controller page, then the Identify Namespace
/// page.
#[cfg(test)]
pub(crate) fn edited(
    mut facts: AttachFacts,
    edit: impl FnOnce(&mut [u8; IDENTIFY_LEN], &mut [u8; IDENTIFY_LEN]),
) -> AttachFacts {
    let raw = facts.identify.raw();
    let mut controller = Box::new(*raw.controller());
    let mut namespace = Box::new(*raw.namespace());
    edit(&mut controller, &mut namespace);
    let raw = IdentifyRaw::from_parts(raw.record().nsid, controller, namespace);
    facts.identify = IdentifySnapshot::new(raw, facts.identify.transfer());
    facts
}

fn padded(text: &str, width: usize) -> Vec<u8> {
    assert!(text.len() <= width, "{text:?} exceeds {width} bytes");
    let mut field = text.as_bytes().to_vec();
    field.resize(width, b' ');
    assert_eq!(
        super::identify::identify_text(&field).as_deref(),
        Ok(text),
        "{text:?} does not round-trip"
    );
    field
}

/// [`facts_sized`] over the 64 GiB [`SECTORS`].
#[cfg(test)]
pub(crate) fn facts(fields: Fields) -> AttachFacts {
    facts_sized(fields, SECTORS)
}

/// The facts of a device of `sectors` 512-byte blocks whose Identify pages
/// carry `fields`, with an identity that matches the pages.
pub(crate) fn facts_sized(fields: Fields, sectors: u64) -> AttachFacts {
    let mut c = Box::new([0u8; IDENTIFY_LEN]);
    put(&mut c, 0, &fields.vid.to_le_bytes());
    put(&mut c, 4, &padded(fields.serial, 20));
    let model = match STATED_HDD.get() {
        true => INSTANCE_MODEL,
        false => fields.model,
    };
    put(&mut c, 24, &padded(model, 40));
    put(&mut c, 64, &padded("2.0", 8));
    put(&mut c, 80, &0x0001_0400u32.to_le_bytes());
    c[77] = fields.mdts;
    put(&mut c, 96, &fields.ctratt.to_le_bytes());
    put(&mut c, 520, &fields.oncs.to_le_bytes());
    c[525] = fields.vwc;
    put(&mut c, 526, &fields.awun.to_le_bytes());
    put(&mut c, 528, &fields.awupf.to_le_bytes());
    let sector_size = 1u32 << fields.lbads;
    let sectors = sectors * 512 / u64::from(sector_size);
    let mut n = Box::new([0u8; IDENTIFY_LEN]);
    put(&mut n, 0, &sectors.to_le_bytes());
    put(&mut n, 8, &sectors.to_le_bytes());
    n[24] = fields.nsfeat;
    put(&mut n, 34, &fields.nawun.to_le_bytes());
    put(&mut n, 36, &fields.nawupf.to_le_bytes());
    put(&mut n, 42, &fields.nabo.to_le_bytes());
    put(&mut n, 44, &fields.nabspf.to_le_bytes());
    put(&mut n, 128, &(u32::from(fields.lbads) << 16).to_le_bytes());
    if let Some((unit, granularity, boundary)) = fields.vendor {
        put(&mut n, 640, &unit.to_le_bytes());
        put(&mut n, 642, &granularity.to_le_bytes());
        put(&mut n, 644, &boundary.to_le_bytes());
    }
    let (kind, read_share) = match STATED_HDD.get() {
        true => (crate::bind::DeviceKind::Hdd, ReadShare::Kept),
        false => (crate::bind::DeviceKind::Ebs, ReadShare::Lent),
    };
    AttachFacts {
        identity: AttachedIdentity {
            serial: fields.serial.to_owned(),
            nsid: 1,
            sector_size,
            capacity: sectors * u64::from(sector_size),
        },
        identify: IdentifySnapshot::new(IdentifyRaw::from_parts(1, c, n), fields.limits),
        kind,
        block_write: BlockWrite::Atomic,
        read_share,
    }
}

thread_local! {
    static STATED_HDD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While the calling thread holds `StatedHdd`, [`facts_sized`] returns `DeviceKind::Hdd` and `ReadShare::Kept`.
#[must_use = "the facts return to the kind ebs once the guard drops"]
#[cfg(test)]
pub(crate) struct StatedHdd(std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl StatedHdd {
    pub(crate) fn hold() -> Self {
        assert!(!STATED_HDD.get(), "the stated kind is held once");
        STATED_HDD.set(true);
        Self(std::marker::PhantomData)
    }
}

#[cfg(test)]
impl Drop for StatedHdd {
    fn drop(&mut self) {
        STATED_HDD.set(false);
    }
}
