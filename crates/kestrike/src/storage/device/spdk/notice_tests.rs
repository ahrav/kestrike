//! Namespace change notices that an attach's admin polls serve, over the scripted native double.

use std::path::Path;

use spdk_sys as sys;

use super::super::acceptance::DeviceAcceptance;
use super::super::disk::{Disk, QuiesceStatus};
use super::super::identify::AttachFacts;
use super::super::identify_tests::SERIAL;
use super::attach_tests::{CONFIG, bind_driver, own, script_controller};
use super::checks::IdentityPart;
use super::disk::{SpdkAttachError, SpdkDisk, attached};
use super::disk_tests::{
    Call, Notices, SCRIPT, Script, Scripted, calls, notice_at_next_admin_poll,
};
use super::limits::NamespaceFacts;
use super::native::Native;
use crate::bind::authority_tests::Setup;
use crate::bind::{DEVICE_LOCKS, DeviceKind, DeviceLock};
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::ReservationLimits;

/// The serial an operator states for an instance storage device.
const STATED: &str = "AWS1F2E3D4C5B6A7980";

type Change = (&'static str, fn(&mut Script));

fn padded<const N: usize>(text: &str) -> [i8; N] {
    let mut field = [b' ' as i8; N];
    for (slot, byte) in field.iter_mut().zip(text.bytes()) {
        *slot = byte as i8;
    }
    field
}

/// The recorded geometry is the 1 GiB namespace of 512-byte sectors that [`script_controller`] scripts.
fn recorded(kind: DeviceKind, bdf: &str) -> Setup {
    let setup = Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    let nvme = mappings.nvme.as_mut().unwrap();
    nvme.bdf = bdf.into();
    nvme.kind = kind;
    nvme.capacity = 1 << 30;
    SCRIPT.take();
    if kind == DeviceKind::Nvme {
        nvme.serial = STATED.into();
        nvme.pci = (0x1d0f, 0xcd01);
        script_controller(STATED, 9);
        SCRIPT.with_borrow_mut(|script| {
            script.controller.as_mut().unwrap().mn = padded("Amazon EC2 NVMe Instance Storage");
            script.pci = Some((0x1d0f, 0xcd01));
        });
    } else {
        script_controller(SERIAL, 9);
    }
    mappings.write(&setup.state.join("mappings")).unwrap();
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    setup
}

fn attach<'l>(
    setup: &'l Setup,
    registration: &mut ArenaRegistration<'_>,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    SpdkDisk::<Scripted>::attach_qualification(
        setup.host(),
        &setup.lock,
        registration,
        CONFIG,
        own(),
        ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
}

/// Detach releases the address and its device lock.
fn stop(mut disk: SpdkDisk<'_, Scripted>, mut registration: ArenaRegistration<'_>) {
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    assert!(disk.detach(&registration_tests::undone(registration)));
}

fn free(setup: &Setup, bdf: &str) -> bool {
    let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
    !attached().contains(bdf) && DeviceLock::acquire(&locks, bdf).is_ok()
}

#[test]
fn the_connect_of_an_attach_of_each_kind_carries_the_changed_namespace_list_option() {
    for (index, kind) in [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd]
        .into_iter()
        .enumerate()
    {
        let bdf = format!("0000:cd:01.{index}");
        let setup = recorded(kind, &bdf);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let attached = attach(&setup, &mut registration);
        assert_eq!(
            calls()[..2],
            [Call::ConnectOptions, Call::Connect],
            "{kind}"
        );
        assert_eq!(
            SCRIPT.with_borrow(|script| script.connected_list_option),
            Some(1),
            "{kind}"
        );
        match (kind, attached) {
            (DeviceKind::Ebs, Ok(disk)) => stop(disk, registration),
            (DeviceKind::Nvme | DeviceKind::Hdd, Err(SpdkAttachError::Unsupplied(_))) => {}
            (kind, other) => panic!("{kind}: {other:?}"),
        }
        assert!(free(&setup, &bdf), "{kind}");
    }
}

#[test]
fn a_connect_with_the_option_clear_reads_the_list_and_a_held_read_writes_into_the_freed_list() {
    SCRIPT.take();
    script_controller(SERIAL, 9);
    SCRIPT.with_borrow_mut(|script| script.list_held = true);
    let mut opts = sys::spdk_nvme_ctrlr_opts {
        disable_read_changed_ns_list_log_page: 1,
        ..Default::default()
    };
    let trid = sys::spdk_nvme_transport_id::default();
    notice_at_next_admin_poll(|_| {});
    // SAFETY: `Scripted::process_admin_completions` receives the opaque handle returned by `Scripted::connect`.
    let polled = unsafe {
        Scripted::connect_options(&mut opts, *b"persisted-exhid!");
        let ctrlr = Scripted::connect(&trid, &opts);
        Scripted::process_admin_completions(ctrlr)
    };
    assert_eq!(polled, 0);
    assert_eq!(opts.disable_read_changed_ns_list_log_page, 0);
    assert_eq!(
        SCRIPT.with_borrow(|script| (script.connected_list_option, script.notices)),
        (
            Some(0),
            Notices {
                served: 1,
                list_reads: 1,
                freed_writes: 1,
            }
        )
    );
}

/// When `change` is `Some`, the script holds list reads and the next admin poll serves the notice that applies
/// `change`. The call log ends before `stop`.
fn accepted_ebs(
    bdf: &str,
    change: Option<fn(&mut Script)>,
) -> (
    AttachFacts,
    DeviceAcceptance,
    Vec<Call>,
    Notices,
    Option<u8>,
) {
    let setup = recorded(DeviceKind::Ebs, bdf);
    if let Some(change) = change {
        SCRIPT.with_borrow_mut(|script| script.list_held = true);
        notice_at_next_admin_poll(change);
    }
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = attach(&setup, &mut registration).unwrap();
    let facts = disk.attach_facts().unwrap().clone();
    let record = disk.acceptance().clone();
    let (log, notices, option) =
        SCRIPT.with_borrow(|script| (calls(), script.notices, script.connected_list_option));
    stop(disk, registration);
    assert!(free(&setup, bdf));
    (facts, record, log, notices, option)
}

#[test]
fn an_ebs_attach_under_a_notice_that_keeps_its_namespace_ends_with_the_record_of_the_attach_without_it()
 {
    let bdf = "0000:cd:02.0";
    let (facts, record, log, notices, _) = accepted_ebs(bdf, None);
    assert_eq!(notices, Notices::default());
    let tail = [
        Call::GetFeature,
        Call::Admin,
        Call::ControllerData,
        Call::ActiveNamespace,
        Call::Namespace,
        Call::NamespaceData,
        Call::NamespaceFacts,
        Call::AllocQpair,
        Call::RegisterTimeout,
    ];
    assert!(log.ends_with(&tail), "{log:?}");
    let changes: [Change; 2] = [
        ("alone", |_| {}),
        ("with another ID added", |script| {
            script.active = Some(vec![1, 2]);
        }),
    ];
    for (name, change) in changes {
        let (noticed_facts, noticed_record, noticed_log, noticed, option) =
            accepted_ebs(bdf, Some(change));
        assert_eq!(option, Some(1), "{name}");
        assert_eq!(
            noticed,
            Notices {
                served: 1,
                list_reads: 0,
                freed_writes: 0,
            },
            "{name}"
        );
        assert_eq!(noticed_facts, facts, "{name}");
        assert_eq!(noticed_record, record, "{name}");
        assert_eq!(noticed_log, log, "{name}");
        assert_eq!(
            noticed_log
                .iter()
                .filter(|&&call| call == Call::Admin)
                .count(),
            1,
            "{name}"
        );
    }
}

#[test]
fn an_ebs_attach_refuses_a_namespace_a_notice_changed_and_detaches_before_the_qpair() {
    let changes: [Change; 7] = [
        ("the ID leaves the active list", |script| {
            script.active = Some(vec![2]);
        }),
        ("the lookup answers null", |script| {
            script.no_namespace = true
        }),
        ("the sector count changes", |script| {
            let facts = script.facts.as_mut().unwrap();
            facts.sectors *= 2;
            let data = script.namespace_data.as_mut().unwrap();
            data.nsze *= 2;
            data.ncap *= 2;
        }),
        ("one Identify byte changes at the same geometry", |script| {
            script.namespace_data.as_mut().unwrap().nguid[0] ^= 1;
        }),
        ("the facts read zero", |script| {
            script.facts = Some(NamespaceFacts {
                active: false,
                sector_size: 0,
                sectors: 0,
                metadata_size: 0,
                protection_type: 0,
                max_transfer: 0,
                boundary: 0,
                max_queue_size: 0,
            });
        }),
        ("the controller data is gone", |script| {
            script.controller = None
        }),
        ("the namespace data is gone", |script| {
            script.namespace_data = None;
        }),
    ];
    let mut wrong = Vec::new();
    for (index, (name, change)) in changes.into_iter().enumerate() {
        let bdf = format!("0000:cd:03.{index}");
        let setup = recorded(DeviceKind::Ebs, &bdf);
        SCRIPT.with_borrow_mut(|script| script.list_held = true);
        notice_at_next_admin_poll(change);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let refused = attach(&setup, &mut registration).err();
        let (log, notices) = SCRIPT.with_borrow(|script| (calls(), script.notices));
        let admin = log.iter().position(|&call| call == Call::Admin);
        if refused != Some(SpdkAttachError::Identity(IdentityPart::Namespace))
            || admin.map(|at| log[at + 1]) != Some(Call::ControllerData)
            || log.last() != Some(&Call::Detach)
            || log.contains(&Call::AllocQpair)
            || notices.served != 1
            || notices.list_reads != 0
            || !free(&setup, &bdf)
        {
            wrong.push(format!("{name}: {refused:?} {log:?} {notices:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}
