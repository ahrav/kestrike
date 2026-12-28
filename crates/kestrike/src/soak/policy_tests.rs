use super::{Refused, admitted, reservation_inputs};
use crate::bind::authority_tests::Setup;
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::records::Reach;
use crate::soak::bound::{Input, OperatorInputError, operator_reservations};
use crate::soak::bound_tests::{store_files, store_opened};

pub(in crate::soak) fn mapped(setup: &Setup, kind: DeviceKind, pci: (u16, u16)) -> NvmeBinding {
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    let nvme = NvmeBinding {
        kind,
        pci,
        serial: match (kind, pci) {
            (DeviceKind::Ebs, _) | (_, (0x1d0f, 0x8061)) => {
                crate::bind::serial_of(&recorded.volume).unwrap()
            }
            (DeviceKind::Nvme | DeviceKind::Hdd, _) => "AWS1F2E3D4C5B6A7980".into(),
        },
        ..recorded
    };
    mappings.nvme = Some(nvme.clone());
    mappings.write(&setup.state.join("mappings")).unwrap();
    // The host shows the mapped pair at the function, as a claim of the entry reads it.
    let function = setup.host().pci(&nvme.bdf);
    std::fs::write(function.join("vendor"), format!("{:#06x}\n", pci.0)).unwrap();
    std::fs::write(function.join("device"), format!("{:#06x}\n", pci.1)).unwrap();
    nvme
}

pub(in crate::soak) const UNRULED: &str = "the mappings record kind hdd on reach Instance, where this kind is not ruled supported, so the soak opens no store for it: SingleReachCheck::Reach reach=Instance";

#[test]
fn the_nvme_and_the_st1_mapping_each_open_a_store_of_their_reach_and_the_direct_hdd_mapping_ends_by_its_reach_ahead_of_the_store()
 {
    let opens = [
        (DeviceKind::Nvme, 0xcd01, Reach::Instance),
        (DeviceKind::Hdd, 0x8061, Reach::Attached),
    ];
    for (kind, device, reach) in opens {
        let mut setup = Setup::new();
        let host = setup.host().clone();
        let bound = mapped(&setup, kind, (0x1d0f, device));
        assert_eq!(
            admitted(&bound, reach),
            Ok(()),
            "{kind} on {device:04x}, with no selection held"
        );
        let opened = store_opened(&host, &mut setup.lock).map(|(_, reach, opened, _)| {
            let record = *opened.read.read().value();
            (
                reach,
                record.reach,
                record.generation.get(),
                record.attempts,
            )
        });
        assert_eq!(opened, Ok((reach, reach, 1, 1)), "{kind} on {device:04x}");
    }
    let direct = (0x1d0f, 0xcd02);
    for selected in [false, true] {
        let _assumed = selected.then(|| crate::storage::device::assume_label(DeviceKind::Hdd));
        assert_eq!(
            crate::storage::device::attaches_kind(DeviceKind::Hdd, direct),
            selected,
            "premise: the device table attaches hdd at cd02 under the selection alone"
        );
        let expected = Refused {
            kind: "hdd",
            reach: Reach::Instance,
        };
        assert_eq!(expected.to_string(), UNRULED, "selected: {selected}");
        let mut setup = Setup::new();
        let host = setup.host().clone();
        let hdd = mapped(&setup, DeviceKind::Hdd, direct);
        assert_eq!(
            admitted(&hdd, Reach::Instance),
            Err(expected),
            "selected: {selected}"
        );
        let refused = store_opened(&host, &mut setup.lock).map(drop);
        assert_eq!(refused, Err(UNRULED.to_owned()), "selected: {selected}");
        assert_eq!(
            store_files(&setup.state),
            None,
            "selected: {selected}: no store"
        );
    }
}

#[test]
fn an_ebs_mapping_opens_a_store_of_shared_reach() {
    let mut setup = Setup::new();
    let host = setup.host().clone();
    let nvme = mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
    assert_eq!(admitted(&nvme, Reach::Shared), Ok(()));
    let (_, reach, opened, _) = store_opened(&host, &mut setup.lock).unwrap();
    assert_eq!(
        (reach, opened.read.read().value().reach),
        (Reach::Shared, Reach::Shared)
    );
}

#[test]
fn an_ebs_open_takes_its_store_while_another_holder_keeps_the_device_lock() {
    use crate::storage::device::DeviceClaim;
    let mut setup = Setup::new();
    let host = setup.host().clone();
    let nvme = mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
    let holder = DeviceClaim::acquire(&host, &nvme).unwrap();
    let (_, reach, opened, claim) = store_opened(&host, &mut setup.lock).unwrap();
    assert_eq!(reach, Reach::Shared);
    assert!(claim.is_none(), "the shared open hands the attach no claim");
    assert_eq!(opened.read.read().value().attempts, 1);
    assert!(
        store_files(&setup.state).is_some(),
        "the open left its store"
    );
    assert!(
        DeviceClaim::acquire(&host, &nvme).is_err(),
        "the other holder still keeps the lock"
    );
    drop(holder);
    assert!(
        DeviceClaim::acquire(&host, &nvme).is_ok(),
        "the open left the lock free"
    );
}

/// Across device kinds, `reservation_inputs` matches `operator_reservations` on valid inputs and returns the same
/// error for a missing or refused `KESTRIKE_N_RESV` or `KESTRIKE_T_PA`.
#[test]
fn the_reservation_inputs_stay_mandatory_whatever_the_mappings_record() {
    let setup = Setup::new();
    let full = |name: &'static str| -> Result<String, OperatorInputError> {
        Ok(match name {
            "KESTRIKE_N_REG" => "3",
            "KESTRIKE_N_RESV" => "2",
            "KESTRIKE_T_REPORT" => "10",
            "KESTRIKE_T_PA" => "10",
            _ => return Err(OperatorInputError::Missing(name)),
        }
        .to_owned())
    };
    for (kind, device) in [
        (DeviceKind::Ebs, 0x8061),
        (DeviceKind::Nvme, 0xcd01),
        (DeviceKind::Hdd, 0xcd02),
    ] {
        mapped(&setup, kind, (0x1d0f, device));
        assert_eq!(
            reservation_inputs(full),
            Ok(Some(operator_reservations(full).unwrap())),
            "{kind}"
        );
        for absent in ["KESTRIKE_N_RESV", "KESTRIKE_T_PA"] {
            let without = |name| match name == absent {
                true => Err(OperatorInputError::Missing(name)),
                false => full(name),
            };
            assert_eq!(
                reservation_inputs(without),
                Err(OperatorInputError::Missing(absent)),
                "{kind} without {absent}"
            );
        }
        let three = |name| match name {
            "KESTRIKE_N_RESV" => Ok("3".to_owned()),
            name => full(name),
        };
        assert_eq!(
            reservation_inputs(three),
            Err(OperatorInputError::Invalid(Input::Commands)),
            "{kind}"
        );
    }
}

#[test]
fn the_soak_admits_the_ebs_the_nvme_and_the_st1_row_and_refuses_the_direct_hdd_row_while_the_recovery_block_declares_the_sealed_root()
 {
    use crate::failover::rollout::{Family, FormatSet};
    let setup = Setup::new();
    let mut refused = Vec::new();
    let mut opened = Vec::new();
    for (kind, _, pci) in crate::bind::identities() {
        let nvme = mapped(&setup, kind, pci);
        assert!(
            crate::storage::device::recorded_identity(&nvme).is_ok(),
            "premise: {kind} at {pci:04x?} is a binding its identity row accepts"
        );
        match admitted(&nvme, crate::soak::store::reach(&nvme)) {
            Ok(()) => opened.push((kind, pci)),
            Err(Refused { reach, .. }) => refused.push((kind, pci, reach)),
        }
    }
    assert_eq!(
        opened,
        [
            (DeviceKind::Ebs, (0x1d0f, 0x8061)),
            (DeviceKind::Nvme, (0x1d0f, 0xcd01)),
            (DeviceKind::Hdd, (0x1d0f, 0x8061))
        ],
        "the soak opens its store for the shared `ebs` row, the `nvme` row of instance reach and the `hdd` row of attached reach alone"
    );
    assert_eq!(
        refused,
        [(DeviceKind::Hdd, (0x1d0f, 0xcd02), Reach::Instance)],
        "the soak refuses the `hdd` row of instance reach by its reach"
    );
    let versions = FormatSet::current().versions(Family::RecoveryBlock);
    let atomic = u32::from(crate::storage::RECOVERY_BLOCK_VERSION);
    let sealed = u32::from(crate::storage::RECOVERY_SEALED_VERSION);
    assert_eq!(
        versions.writes,
        (atomic, sealed),
        "every build declares writes of the sealed root, which a soak of the `nvme` row writes"
    );
}
