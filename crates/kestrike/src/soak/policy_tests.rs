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
        serial: match kind {
            DeviceKind::Ebs => crate::bind::serial_of(&recorded.volume).unwrap(),
            DeviceKind::Nvme | DeviceKind::Hdd => "AWS1F2E3D4C5B6A7980".into(),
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

/// These literals give `admitted` and `store_opened` tests an expected message independent of `Refused`'s formatter.
pub(in crate::soak) fn unruled(reach: Reach) -> &'static str {
    match reach {
        Reach::Attached => {
            "the mappings record kind hdd on reach Attached, which is not ruled supported, so the soak opens no store for it: SingleReachCheck::Reach reach=Attached"
        }
        Reach::Instance => {
            "the mappings record kind hdd on reach Instance, where this kind is not ruled supported, so the soak opens no store for it: SingleReachCheck::Reach reach=Instance"
        }
        Reach::Shared => panic!("the soak refuses no shared reach"),
    }
}

#[test]
fn the_nvme_mapping_opens_a_store_of_instance_reach_and_each_hdd_mapping_ends_by_its_reach_ahead_of_the_store()
 {
    let mut setup = Setup::new();
    let host = setup.host().clone();
    let nvme = mapped(&setup, DeviceKind::Nvme, (0x1d0f, 0xcd01));
    assert_eq!(
        admitted(&nvme, Reach::Instance),
        Ok(()),
        "with no selection held"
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
    assert_eq!(opened, Ok((Reach::Instance, Reach::Instance, 1, 1)));
    let rows = [(0xcd02, Reach::Instance), (0x8061, Reach::Attached)];
    for (device, reach) in rows {
        let _assumed = crate::storage::device::assume_label(DeviceKind::Hdd);
        let pci = (0x1d0f, device);
        assert!(
            crate::storage::device::attaches_kind(DeviceKind::Hdd, pci),
            "premise: under the selection the device table attaches hdd at {device:04x}"
        );
        let expected = Refused { kind: "hdd", reach };
        assert_eq!(expected.to_string(), unruled(reach), "{device:04x}");
        let mut setup = Setup::new();
        let host = setup.host().clone();
        let hdd = mapped(&setup, DeviceKind::Hdd, pci);
        assert_eq!(admitted(&hdd, reach), Err(expected), "{device:04x}");
        let refused = store_opened(&host, &mut setup.lock).map(drop);
        assert_eq!(refused, Err(unruled(reach).to_owned()), "{device:04x}");
        assert_eq!(store_files(&setup.state), None, "{device:04x}: no store");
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
fn the_soak_admits_the_ebs_row_and_the_nvme_row_alone_while_the_recovery_block_declares_the_sealed_root()
 {
    use crate::failover::rollout::{Family, FormatSet};
    let setup = Setup::new();
    let unruled = [
        (DeviceKind::Hdd, (0x1d0f, 0x8061), Reach::Attached),
        (DeviceKind::Hdd, (0x1d0f, 0xcd02), Reach::Instance),
    ];
    let mut refused = Vec::new();
    let mut opened = Vec::new();
    for (kind, _, pci) in crate::bind::identities() {
        let mut nvme = mapped(&setup, kind, pci);
        if pci == (0x1d0f, 0x8061) {
            nvme.serial = crate::bind::serial_of(&nvme.volume).unwrap();
        }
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
            (DeviceKind::Nvme, (0x1d0f, 0xcd01))
        ],
        "the soak opens its store for the shared `ebs` row and the `nvme` row of instance reach alone"
    );
    assert_eq!(
        refused, unruled,
        "the soak refuses each `hdd` row by its own reach"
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
