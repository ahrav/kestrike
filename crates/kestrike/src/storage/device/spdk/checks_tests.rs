//! The driver's rules over native results.

use super::super::acceptance::AcceptedIdentity;
use super::super::disk::{QuiesceStatus, RefusalReason};
use super::certify::disable_proven;
use super::checks::{
    IdentityPart, disconnect_outcome, identity_matches, namespace_listed, refusal_for,
};
use super::disk::SpdkConfig;

fn field<const N: usize>(text: &str, pad: u8) -> [i8; N] {
    let mut out = [pad as i8; N];
    for (slot, byte) in out.iter_mut().zip(text.bytes()) {
        *slot = byte as i8;
    }
    out
}

const PCI: Option<(u16, u16)> = Some((0x1d0f, 0x8061));

fn recorded(serial: &str) -> AcceptedIdentity {
    AcceptedIdentity {
        address: "0000:00:1f.0".to_owned(),
        serial: serial.to_owned(),
        model: "Amazon Elastic Block Store".to_owned(),
        pci: (0x1d0f, 0x8061),
        nsid: 1,
        sector_size: 512,
        capacity: 1 << 30,
    }
}

#[test]
fn identity_needs_the_serial_model_and_pci_identity_of_the_recorded_volume() {
    let expected = recorded("vol0abc");
    let model = field::<40>("Amazon Elastic Block Store", b' ');
    let other_model = field::<40>("Amazon EC2 NVMe Instance Storage", b' ');
    for serial in [field::<20>("vol0abc", b' '), field::<20>("vol0abc", 0)] {
        assert_eq!(
            identity_matches(&serial, &model, PCI, &expected),
            Ok(()),
            "space or NUL padding"
        );
    }
    let serial = field::<20>("vol0abc", b' ');
    let mut undecodable = field::<20>("vol0abc", b' ');
    undecodable[3] = 0x7f;
    let serial_read = |read: &str| {
        Err(IdentityPart::Serial {
            read: Some(read.to_owned()),
        })
    };
    let cases = [
        (
            "a reused BDF with another volume",
            identity_matches(&field::<20>("vol0abd", b' '), &model, PCI, &expected),
            serial_read("vol0abd"),
        ),
        (
            "another model",
            identity_matches(&serial, &other_model, PCI, &expected),
            Err(IdentityPart::Model {
                read: Some("Amazon EC2 NVMe Instance Storage".to_owned()),
            }),
        ),
        (
            "another PCI pair",
            identity_matches(&serial, &model, Some((0x1d0f, 0xcd00)), &expected),
            Err(IdentityPart::Pci {
                read: Some((0x1d0f, 0xcd00)),
            }),
        ),
        (
            "another PCI vendor with the recorded device ID",
            identity_matches(&serial, &model, Some((0x144d, 0x8061)), &expected),
            Err(IdentityPart::Pci {
                read: Some((0x144d, 0x8061)),
            }),
        ),
        (
            "an unreadable PCI pair",
            identity_matches(&serial, &model, None, &expected),
            Err(IdentityPart::Pci { read: None }),
        ),
        (
            "a serial that differs from the recorded serial in letter case alone",
            identity_matches(&field::<20>("VOL0ABC", b' '), &model, PCI, &expected),
            serial_read("VOL0ABC"),
        ),
        (
            "a serial that the recorded serial starts",
            identity_matches(&field::<20>("vol0abcd", b' '), &model, PCI, &expected),
            serial_read("vol0abcd"),
        ),
        (
            "a serial that starts the recorded serial",
            identity_matches(&field::<20>("vol0ab", b' '), &model, PCI, &expected),
            serial_read("vol0ab"),
        ),
        (
            "a model that the recorded model starts",
            identity_matches(
                &serial,
                &field::<40>("Amazon Elastic Block Store 2", b' '),
                PCI,
                &expected,
            ),
            Err(IdentityPart::Model {
                read: Some("Amazon Elastic Block Store 2".to_owned()),
            }),
        ),
        (
            "a model that starts the recorded model",
            identity_matches(
                &serial,
                &field::<40>("Amazon Elastic Block", b' '),
                PCI,
                &expected,
            ),
            Err(IdentityPart::Model {
                read: Some("Amazon Elastic Block".to_owned()),
            }),
        ),
        (
            "a model that differs from the recorded model in letter case alone",
            identity_matches(
                &serial,
                &field::<40>("amazon elastic block store", b' '),
                PCI,
                &expected,
            ),
            Err(IdentityPart::Model {
                read: Some("amazon elastic block store".to_owned()),
            }),
        ),
        (
            "the PCI pair with its vendor and device swapped",
            identity_matches(&serial, &model, Some((0x8061, 0x1d0f)), &expected),
            Err(IdentityPart::Pci {
                read: Some((0x8061, 0x1d0f)),
            }),
        ),
        (
            "a leading space is part of the reported serial",
            identity_matches(&field::<20>(" vol0abc", b' '), &model, PCI, &expected),
            serial_read(" vol0abc"),
        ),
        (
            "a byte after an interior NUL is part of the reported serial",
            identity_matches(&field::<20>("vol0abc\0x", 0), &model, PCI, &expected),
            Err(IdentityPart::Serial { read: None }),
        ),
        (
            "a serial outside printable ASCII reads as unreadable",
            identity_matches(&undecodable, &model, PCI, &expected),
            Err(IdentityPart::Serial { read: None }),
        ),
        (
            "a model outside printable ASCII reads as unreadable",
            identity_matches(&serial, &field::<40>("Amazon\u{7f}", b' '), PCI, &expected),
            Err(IdentityPart::Model { read: None }),
        ),
        (
            "the serial is checked before the model and the PCI pair",
            identity_matches(
                &field::<20>("vol0abd", b' '),
                &other_model,
                Some((0x1d0f, 0xcd00)),
                &expected,
            ),
            serial_read("vol0abd"),
        ),
        (
            "the model is checked before the PCI pair",
            identity_matches(&serial, &other_model, None, &expected),
            Err(IdentityPart::Model {
                read: Some("Amazon EC2 NVMe Instance Storage".to_owned()),
            }),
        ),
    ];
    for (name, outcome, want) in cases {
        assert_eq!(outcome, want, "{name}");
    }
}

#[test]
fn only_an_id_of_the_active_namespace_list_is_listed() {
    let list = |ids: &'static [u32]| {
        move |id: u32| {
            let at = ids.iter().position(|&listed| listed == id).unwrap();
            ids.get(at + 1).copied().unwrap_or(0)
        }
    };
    let active: &'static [u32] = &[1, 3, 4];
    let cases = [
        ("the first active ID", 1, true),
        ("an active ID after the first", 3, true),
        ("the last active ID", 4, true),
        ("an inactive ID between active ones", 2, false),
        ("an ID past the last active one", 5, false),
        ("ID 0", 0, false),
    ];
    for (name, nsid, want) in cases {
        assert_eq!(
            namespace_listed(nsid, active[0], list(active)),
            want,
            "{name}"
        );
    }
    assert!(!namespace_listed(1, 0, list(active)), "an empty list");
    assert!(
        !namespace_listed(0, 0, list(active)),
        "ID 0 over an empty list"
    );
    let reserved: &'static [u32] = &[1, 3, u32::MAX];
    for nsid in [0, u32::MAX] {
        let mut walked = 0;
        let listed = namespace_listed(nsid, reserved[0], |id| {
            walked += 1;
            list(reserved)(id)
        });
        assert_eq!(
            (listed, walked),
            (false, 0),
            "ID {nsid:#x} names no single namespace, though the list holds it, and takes no step of the walk"
        );
    }
    assert!(
        namespace_listed(u32::MAX - 1, 1, list(&[1, u32::MAX - 1])),
        "control: the highest individual ID is listed"
    );
    let mut steps = 0;
    let stuck = namespace_listed(9, 2, |id| {
        steps += 1;
        id
    });
    assert_eq!((stuck, steps), (false, 1), "a step that fails to ascend");
}

/// The verdict of the driver's read of the Changed Namespace List for its namespace: spared only where no entry
/// names it and none names every namespace. An empty list and a list of other namespaces spare it, one whose
/// bytes read the namespace's ID in the other byte order among them. Its own ID in the first, a middle or the last
/// of the 1,024 entries, and its ID behind a zero entry, name it. The entry that names every namespace answers
/// for every namespace, alone and beside the namespace's own ID.
#[test]
fn a_changed_namespace_list_spares_a_namespace_it_does_not_name() {
    use super::checks::ListVerdict;
    /// A row: its name, the list's entries by their place, and the verdict for namespace 5.
    type Row = (&'static str, &'static [(usize, u32)], ListVerdict);
    let list = |entries: &[(usize, u32)]| {
        let mut list = [0u8; 4096];
        for &(at, id) in entries {
            list[4 * at..4 * at + 4].copy_from_slice(&id.to_le_bytes());
        }
        list
    };
    let rows: [Row; 8] = [
        ("an empty list", &[], ListVerdict::Spared),
        (
            "other namespaces alone",
            &[(0, 2), (1, 9), (2, 0x0500_0000)],
            ListVerdict::Spared,
        ),
        ("the first entry", &[(0, 5)], ListVerdict::Named),
        (
            "an entry among other namespaces'",
            &[(0, 2), (1, 5), (2, 9)],
            ListVerdict::Named,
        ),
        ("the last entry", &[(1023, 5)], ListVerdict::Named),
        (
            "an entry behind a zero one",
            &[(0, 2), (2, 5)],
            ListVerdict::Named,
        ),
        ("every namespace", &[(0, u32::MAX)], ListVerdict::Every),
        (
            "every namespace beside the namespace's own ID",
            &[(0, 5), (1, u32::MAX)],
            ListVerdict::Every,
        ),
    ];
    for (name, entries, verdict) in rows {
        assert_eq!(ListVerdict::of(&list(entries), 5), verdict, "{name}");
    }
}

fn mapping(nsid: u32, sector_size: u32, capacity: u64) -> crate::bind::NvmeBinding {
    crate::bind::NvmeBinding {
        nsid,
        sector_size,
        capacity,
        ..crate::bind::mappings_tests::sample(None).nvme.unwrap()
    }
}

#[test]
fn the_writers_gate_admits_a_recorded_geometry_and_namespace_only_where_the_attach_s_own_rules_accept_them()
 {
    use super::checks::{recorded_geometry, recorded_namespace};
    use super::limits::NamespaceFacts;
    let sectors = [0, 1, 255, 256, 511, 512, 513, 1024, 1536, 2048, 4096, 8192];
    let capacities = [
        0,
        2048,
        4095,
        4096,
        4097,
        4608,
        8192,
        1536 << 20,
        64 << 30,
        (64 << 30) + 512,
    ];
    let mut compared = 0;
    for sector_size in sectors {
        for capacity in capacities {
            let whole = sector_size != 0 && capacity % u64::from(sector_size) == 0;
            let live = NamespaceFacts {
                active: true,
                sector_size,
                sectors: if whole {
                    capacity / u64::from(sector_size)
                } else {
                    0
                },
                metadata_size: 0,
                protection_type: 0,
                max_transfer: 128 << 10,
                boundary: 0,
                max_queue_size: 256,
            };
            let attach = whole
                && live
                    .limits(8)
                    .is_ok_and(|limits| limits.sector_size == sector_size)
                && live.sectors.checked_mul(u64::from(sector_size)) == Some(capacity);
            let gate = recorded_geometry(&mapping(1, sector_size, capacity));
            assert_eq!(
                gate,
                attach && sector_size >= 512,
                "sector size {sector_size} with capacity {capacity}: the gate against the attach's limits and equality"
            );
            compared += 1;
        }
    }
    assert_eq!(compared, sectors.len() * capacities.len());
    for nsid in [0, 1, 2, u32::MAX - 1, u32::MAX] {
        let lookup = namespace_listed(nsid, nsid, |_| 0);
        assert_eq!(
            recorded_namespace(&mapping(nsid, 512, 4096)).is_ok(),
            lookup,
            "namespace ID {nsid:#x}: the gate against the attach's walk over a controller that lists the ID"
        );
    }
}

#[test]
fn submit_errors_map_to_refusals_and_only_enxio_makes_the_driver_gone() {
    assert_eq!(
        refusal_for(-libc::ENOMEM),
        (RefusalReason::QueueFull, false)
    );
    assert_eq!(refusal_for(-libc::ENXIO), (RefusalReason::DeviceGone, true));
    assert_eq!(
        refusal_for(-libc::EINVAL),
        (RefusalReason::InvalidRange, false)
    );
    assert_eq!(
        refusal_for(-libc::EFAULT),
        (RefusalReason::InvalidRange, false)
    );
}

#[test]
fn only_valid_reads_with_en_and_rdy_clear_prove_the_disable() {
    let (en, rdy) = (1, 1);
    assert!(disable_proven(0x0046_0000, 0, en, rdy));
    for (cc, csts) in [
        (u32::MAX, 0),
        (0, u32::MAX),
        (0x0046_0001, 0),
        (0x0046_0000, 1),
        (u32::MAX, u32::MAX),
    ] {
        assert!(!disable_proven(cc, csts, en, rdy), "{cc:#x} {csts:#x}");
    }
}

#[test]
fn a_refused_disconnect_is_a_failure_and_a_running_one_is_pending() {
    assert_eq!(disconnect_outcome(0), QuiesceStatus::Pending);
    assert_eq!(disconnect_outcome(-libc::EBUSY), QuiesceStatus::Pending);
    assert_eq!(
        disconnect_outcome(-libc::ENXIO),
        QuiesceStatus::Failed(Some(libc::ENXIO))
    );
}

#[test]
fn a_zero_depth_or_timeout_threshold_is_refused() {
    let good = SpdkConfig {
        queue_depth: 8,
        timeout_io_us: 1,
        timeout_admin_us: 1,
    };
    assert!(good.is_valid());
    for bad in [
        SpdkConfig {
            queue_depth: 0,
            ..good
        },
        SpdkConfig {
            timeout_io_us: 0,
            ..good
        },
        SpdkConfig {
            timeout_admin_us: 0,
            ..good
        },
    ] {
        assert!(!bad.is_valid(), "{bad:?}");
    }
}

#[test]
fn a_binding_that_breaks_several_attach_rules_reads_the_first_in_the_kind_identity_namespace_geometry_order()
 {
    use super::checks::{Unattached, attaches_binding, unattached};
    let sample = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let crossed = |nvme: crate::bind::NvmeBinding| crate::bind::NvmeBinding {
        pci: (0x1d0f, 0xcd01),
        ..nvme
    };
    let off_serial = |nvme: crate::bind::NvmeBinding| crate::bind::NvmeBinding {
        serial: "vol0fedcba9876543210".into(),
        ..nvme
    };
    let no_namespace =
        |nvme: crate::bind::NvmeBinding| crate::bind::NvmeBinding { nsid: 0, ..nvme };
    let no_sector = |nvme: crate::bind::NvmeBinding| crate::bind::NvmeBinding {
        sector_size: 0,
        ..nvme
    };
    let rows = [
        (
            crossed(off_serial(no_namespace(no_sector(sample.clone())))),
            Some(Unattached::Kind),
        ),
        (
            off_serial(no_namespace(no_sector(sample.clone()))),
            Some(Unattached::Identity),
        ),
        (
            no_namespace(no_sector(sample.clone())),
            Some(Unattached::Namespace),
        ),
        (no_sector(sample.clone()), Some(Unattached::Geometry)),
        (sample, None),
    ];
    for (binding, first) in rows {
        assert_eq!(unattached(&binding), first, "{binding:?}");
        assert_eq!(attaches_binding(&binding), first.is_none(), "{binding:?}");
    }
}
