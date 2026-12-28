use super::sim::{Mode, SCRIPT, SimConfig, SimDisk, StatusForm, media, sim_attached, sim_over};
use super::{AttachShape, ShapeRefusal};
use crate::bind::DeviceKind;
use crate::storage::volume_fixture::{MEDIA, facts};

const CHUNK: u32 = 8192;

const EBS: AttachShape = AttachShape {
    read_ops: 8,
    read_commands: 8,
    read_ahead: 0,
    buffer_bytes: 262_144,
    table_depth: 16,
    metadata_commands: 1,
    write_join: 0,
};

const NVME: AttachShape = below(131_072);

const fn below(buffer_bytes: u32) -> AttachShape {
    AttachShape {
        read_ops: 8,
        read_commands: 16,
        read_ahead: 1,
        buffer_bytes,
        table_depth: 24,
        metadata_commands: 1,
        write_join: 0,
    }
}

fn device(kind: Option<DeviceKind>, max_transfer: u32) -> SimDisk {
    let config = SimConfig {
        seed: 7,
        capacity: MEDIA,
        queue_depth: 24,
        max_transfer,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    match kind {
        Some(kind) => {
            let mut stated = facts(max_transfer);
            stated.kind = kind;
            sim_attached(config, media(MEDIA), stated).0
        }
        None => sim_over(config, media(MEDIA)).0,
    }
}

#[test]
fn each_kind_is_granted_its_own_shape_where_the_transfer_holds_its_buffer_and_the_grants_below_it()
{
    let grants = [262_144, 258_048, 131_072, 126_976, 32_768, 16_384];
    let by_grant = [
        EBS,
        below(131_072),
        below(131_072),
        below(65_536),
        below(32_768),
        below(16_384),
    ];
    let mut hdd = by_grant;
    hdd[0] = AttachShape {
        write_join: 262_144,
        ..EBS
    };
    for (kind, shapes) in [
        (Some(DeviceKind::Ebs), by_grant),
        (Some(DeviceKind::Hdd), hdd),
        (
            Some(DeviceKind::Nvme),
            [
                NVME,
                NVME,
                NVME,
                below(65_536),
                below(32_768),
                below(16_384),
            ],
        ),
        (None, by_grant),
    ] {
        for (granted, shape) in grants.into_iter().zip(shapes) {
            assert_eq!(
                AttachShape::granted(&device(kind, granted), CHUNK),
                Ok(shape),
                "{kind:?} at {granted}"
            );
        }
    }
}

#[test]
fn a_record_chunk_longer_than_the_nvme_buffer_is_refused_or_takes_the_262_144_byte_shape_of_its_kind()
 {
    let chunk = 262_144;
    let refusal = ShapeRefusal::HeaderFit {
        granted: 131_072,
        chunk,
    };
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd, DeviceKind::Nvme] {
        let at = |granted| AttachShape::granted(&device(Some(kind), granted), chunk);
        assert_eq!(at(131_072), Err(refusal), "{kind:?}");
        let write_join = if kind == DeviceKind::Hdd { 262_144 } else { 0 };
        let shape = AttachShape { write_join, ..EBS };
        assert_eq!(at(262_144), Ok(shape), "{kind:?}");
    }
    let nvme = device(Some(DeviceKind::Nvme), 262_144);
    let at = |chunk| AttachShape::granted(&nvme, chunk).map(|shape| shape.buffer_bytes);
    assert_eq!((at(131_072), at(131_073)), (Ok(131_072), Ok(262_144)));
}

#[test]
fn a_grant_below_the_record_chunk_is_refused_on_every_kind() {
    let refusal = ShapeRefusal::HeaderFit {
        granted: 4096,
        chunk: CHUNK,
    };
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd, DeviceKind::Nvme] {
        let granted = AttachShape::granted(&device(Some(kind), 4096), CHUNK);
        assert_eq!(granted, Err(refusal), "{kind:?}");
    }
}
