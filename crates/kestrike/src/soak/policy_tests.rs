use std::cell::Cell;

use super::{Refused, admitted, reservation_inputs};
use crate::bind::authority_tests::Setup;
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::records::Reach;
use crate::failover::single_reach::SingleReachCheck;
use crate::soak::bound::{Input, OperatorInputError, operator_reservations};
use crate::soak::bound_tests::{store_files, store_opened};
use crate::storage::OpenReason;

thread_local! {
    pub(super) static SIMULATED: Cell<bool> = const { Cell::new(false) };
}

/// [`admitted`] accepts every reach on the calling thread while `run` executes.
pub(crate) fn simulated<T>(setup: &mut Setup, run: impl FnOnce(&mut Setup) -> T) -> T {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            SIMULATED.set(false);
        }
    }
    SIMULATED.set(true);
    let _restore = Restore;
    run(setup)
}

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

/// For `Reach::Instance`, `admitted` returns `Refused`, and `store_opened` returns its exact display text before
/// store creation; inside [`simulated`] the open creates a store of `Instance` reach, whose bytes a later refusal
/// leaves unchanged.
#[test]
fn a_single_reach_mapping_ends_by_its_reach_code_ahead_of_the_store_and_the_test_entry_alone_opens_it()
 {
    for (kind, device) in [(DeviceKind::Nvme, 0xcd01), (DeviceKind::Hdd, 0xcd02)] {
        let mut setup = Setup::new();
        let host = setup.host().clone();
        let nvme = mapped(&setup, kind, (0x1d0f, device));
        let expected = Refused {
            kind: kind.name(),
            code: OpenReason::SingleReach(SingleReachCheck::Reach(Reach::Instance)),
        };
        assert_eq!(admitted(&nvme, Reach::Instance), Err(expected.clone()));
        let refused = store_opened(&host, &mut setup.lock).map(drop);
        assert_eq!(refused, Err(expected.to_string()), "{kind}");
        assert_eq!(store_files(&setup.state), None, "{kind}: no soak store");
        let _assumed = crate::storage::device::assume_supplies(kind);
        let opened = simulated(&mut setup, |setup| {
            store_opened(&host, &mut setup.lock).map(|(_, reach, opened, _)| {
                (
                    reach,
                    opened.read.read().value().reach,
                    opened.read.read().value().attempts,
                )
            })
        });
        assert_eq!(opened, Ok((Reach::Instance, Reach::Instance, 1)), "{kind}");
        let before = store_files(&setup.state);
        assert!(
            before.is_some(),
            "{kind}: premise: the entry's open left a store"
        );
        let again = store_opened(&host, &mut setup.lock).map(drop);
        assert_eq!(again, Err(expected.to_string()), "{kind}");
        assert_eq!(
            store_files(&setup.state),
            before,
            "{kind}: the store's bytes"
        );
    }
}

#[test]
fn an_ebs_mapping_opens_a_store_of_shared_reach_outside_the_test_entry() {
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
fn the_soak_admits_no_mapping_of_a_single_reach_row_while_the_recovery_block_writes_the_atomic_root_alone()
 {
    use crate::failover::rollout::{Family, FormatSet};
    let setup = Setup::new();
    let single = [
        (DeviceKind::Nvme, (0x1d0f, 0xcd01), Reach::Instance),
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
            Err(Refused {
                code: OpenReason::SingleReach(SingleReachCheck::Reach(reach)),
                ..
            }) => refused.push((kind, pci, reach)),
            Err(other) => panic!("{kind} at {pci:04x?}: {other}"),
        }
    }
    assert_eq!(
        opened,
        [(DeviceKind::Ebs, (0x1d0f, 0x8061))],
        "outside the test entry the soak opens its store for the shared `ebs` row alone"
    );
    assert_eq!(
        refused, single,
        "the soak refuses each single-reach row by its own reach"
    );
    let versions = FormatSet::current().versions(Family::RecoveryBlock);
    let atomic = u32::from(crate::storage::RECOVERY_BLOCK_VERSION);
    let sealed = u32::from(crate::storage::RECOVERY_SEALED_VERSION);
    let written = if cfg!(feature = "measure") {
        sealed
    } else {
        atomic
    };
    assert_eq!(
        versions.writes,
        (atomic, written),
        "the recovery block's declared write range holds the sealed version with the feature `measure` alone, beside a soak that opens no store for a single-reach row"
    );
}
