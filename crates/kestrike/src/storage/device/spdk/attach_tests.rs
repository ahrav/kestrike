use std::collections::BTreeMap;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::Duration;

use super::super::acceptance::{
    AcceptedIdentity, AtomicReading, CacheReading, DeviceAcceptance, LossReading, Mechanism,
    Observation, OwnershipReading, SupplyRefusal, SupplyVerdict,
};
use super::super::disk::{CommandToken, CompletionSink, Disk, DmaRange, QuiesceStatus};
use super::super::geometry::DeviceRange;
use super::super::identify::IdentifyRaw;
use super::super::identify_fixture::{
    EBS, Fields, HDD_8061, HDD_CD02, INSTANCE_MODEL, NVME_CD01, RESERVING_EBS, facts_sized,
};
use super::super::identify_tests::{SERIAL, controller, namespace};
use super::super::profile::{
    AtomicsRefusal, DeriveRefusal, PersistenceProfile, ProfileRefusal, UnitSource,
    completion_is_durable,
};
use super::checks::{IdentityPart, recorded_identity};
use super::disk::{BETWEEN_RESTART_READS, SpdkAttachError, SpdkConfig, SpdkDisk, attached};
use super::disk_tests::{Call, SCRIPT, Scripted, calls, facts, identify_pages, namespace_handle};
use super::limits::{LimitsError, NamespaceFacts, Slice};
use crate::bind::fixture::device_acquired_once_free;
use crate::bind::{DEVICE_LOCKS, DeviceKind, DeviceLock, NvmeBinding};
use crate::native::{ArenaRegistration, Environment, Watchdog, registration_tests};
use crate::storage::{PoolKind, ReservationCommand};

pub(super) const CONFIG: SpdkConfig = SpdkConfig {
    queue_depth: 8,
    queue_pairs: 1,
    timeout_io_us: Some(1_000_000),
    timeout_admin_us: 1_000_000,
    slice: None,
};

fn binding(bdf: &str) -> NvmeBinding {
    NvmeBinding {
        volume: "vol-0123456789abcdef0".to_owned(),
        bdf: bdf.to_owned(),
        nsid: 1,
        sector_size: 512,
        capacity: 1 << 30,
        original_driver: "nvme".to_owned(),
        original_override: None,
        kind: DeviceKind::Ebs,
        serial: "vol0123456789abcdef0".to_owned(),
        pci: (0x1d0f, 0x8061),
    }
}

/// The case that took each controller address in this process, which keeps it to the process's end.
static TAKERS: Mutex<BTreeMap<String, Thread>> = Mutex::new(BTreeMap::new());

/// Takes `bdf` for the calling case, ahead of anything that puts it into the process's set of attached addresses,
/// and panics where another case of the process took it before.
///
/// The set is one for the process, and the cases of a test target run on threads of one process. Two cases that attach
/// one address would fail where their attaches meet and pass where they do not; this refuses the second case on an
/// address in either event, also where it only sets the address up, by both names. One case may take its own address
/// again. A case whose body runs in a child process has that process's set and its takers to itself.
///
/// [`bind_driver`], which writes the link that an attach over a host reads, and [`hold_address`], which puts the address
/// into the set, call it. A case of the shared process that reads the set ahead of either calls it first.
///
/// A case is the thread that takes the address: libtest runs each case on a thread of its own that carries the case's
/// name, also with one test thread. Cases that libtest runs on its own thread, where the host refuses it a new one, are
/// not told apart. A thread that a case starts counts as another case, so it takes no address that its case took, and a
/// refusal names it only where the case named it.
fn take_address(bdf: &str) {
    let own = std::thread::current();
    let mut takers = TAKERS.lock().unwrap();
    let taker = takers.entry(bdf.to_owned());
    let taker = taker.or_insert_with(|| own.clone()).clone();
    drop(takers);
    let [case, other] = [&own, &taker].map(|case| case.name().unwrap_or("a thread with no name"));
    assert!(
        taker.id() == own.id(),
        "{case} takes the controller address {bdf}, which {other} took: each case of a test process takes an address of its own"
    );
}

/// Takes `bdf` as [`take_address`] does and puts it into the process's set of attached addresses, as an attach does
/// ahead of its connect. The scripted constructors of `SpdkDisk` call it as well.
pub(super) fn hold_address(bdf: &str) {
    take_address(bdf);
    assert!(
        attached().insert(bdf.to_owned()),
        "{bdf} is already attached"
    );
}

/// Each thread here stands for one case. The second one carries the first one's name, the address stands in the set
/// while each fixture tries it, and the last case tries it behind its release.
#[test]
fn a_second_case_on_an_address_is_refused_by_both_names_behind_the_first_one_s_end() {
    type Takes = fn(&str);
    let bdf = "0000:af:1f.7";
    let case = |name: &str, takes: Takes| {
        let case = std::thread::Builder::new().name(name.to_owned());
        let refused = case.spawn(move || takes(bdf)).unwrap().join().err()?;
        Some(*refused.downcast::<String>().unwrap())
    };
    let first = case("first", |bdf| {
        take_address(bdf);
        hold_address(bdf);
    });
    assert_eq!(first, None, "a case takes its own address again");
    let others: [(&str, Takes); 7] = [
        ("first", take_address),
        ("second", take_address),
        ("holds", hold_address),
        ("script", |bdf| script(bdf, SERIAL, 9)),
        ("recorded", |bdf| {
            script_recorded(bdf, &RECORDED[0], 1 << 21)
        }),
        ("binds", |bdf| {
            let setup = crate::bind::authority_tests::Setup::new();
            bind_driver(setup.host(), bdf, crate::bind::VFIO);
        }),
        ("scripts", |bdf| {
            SpdkDisk::<Scripted>::scripted(bdf, super::disk_tests::limits(2));
        }),
    ];
    let refusal = |name: &str| {
        Some(format!(
            "{name} takes the controller address {bdf}, which first took: each case of a test process takes an address of its own"
        ))
    };
    for (name, takes) in others {
        assert_eq!(case(name, takes), refusal(name));
    }
    assert!(attached().remove(bdf));
    let later = case("later", take_address);
    assert_eq!(later, refusal("later"), "the set holds the address no more");
}

/// Scripts the controller and holds `bdf` in the process's set of attached addresses, as an attach does ahead of
/// its connect. The entry stays until the case's driver or the case takes it out, and `bdf` is the case's own, as
/// [`take_address`] states.
pub(super) fn script(bdf: &str, serial: &str, lbads: u32) {
    script_controller(serial, lbads);
    hold_address(bdf);
}

/// Scripts an EDS-capable controller of `serial` with a namespace of `2^lbads`-byte sectors, whose Get Features
/// reads back the host ID [`own`] carries.
pub(super) fn script_controller(serial: &str, lbads: u32) {
    SCRIPT.with_borrow_mut(|script| {
        let mut data = controller(serial);
        data.ctratt = sys_ctratt();
        script.controller = Some(data);
        script.namespace_data = Some(namespace(1 << (30 - lbads), lbads));
        script.pci = Some((0x1d0f, 0x8061));
        script.facts = Some(facts());
        script.list_namespaces(&[1], 1);
        script.feature_host_id = *b"persisted-exhid!";
    });
}

pub(super) fn configure<'l>(
    bdf: &str,
    registration: &mut ArenaRegistration<'_>,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    configure_with(
        bdf,
        registration,
        CONFIG,
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
}

/// The persisted pair the scripted controller is connected with.
pub(super) fn own() -> crate::failover::evidence::Pair {
    crate::failover::evidence::Pair {
        exhid: crate::failover::identity::Exhid::new(*b"persisted-exhid!").unwrap(),
        key: crate::failover::identity::Key::decode((5 << 32) | 5).unwrap(),
    }
}

/// `Recorded` represents one controller in the identity table, with the Identify fields its pages carry.
#[derive(Clone, Copy)]
struct Recorded {
    kind: DeviceKind,
    pci: (u16, u16),
    serial: &'static str,
    fields: Fields,
    unit: Option<(u64, UnitSource)>,
}

const RECORDED: [Recorded; 4] = [
    Recorded {
        kind: DeviceKind::Ebs,
        pci: (0x1d0f, 0x8061),
        serial: SERIAL,
        fields: RESERVING_EBS,
        unit: Some((32, UnitSource::Both)),
    },
    Recorded {
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: NVME_CD01.serial,
        fields: NVME_CD01,
        unit: Some((1, UnitSource::OneBlock)),
    },
    Recorded {
        kind: DeviceKind::Hdd,
        pci: (0x1d0f, 0xcd02),
        serial: HDD_CD02.serial,
        fields: HDD_CD02,
        unit: None,
    },
    Recorded {
        kind: DeviceKind::Hdd,
        pci: (0x1d0f, 0x8061),
        serial: HDD_8061.serial,
        fields: HDD_8061,
        unit: Some((32, UnitSource::Both)),
    },
];

impl Recorded {
    fn binding(&self, bdf: &str, capacity: u64) -> NvmeBinding {
        NvmeBinding {
            kind: self.kind,
            serial: self.serial.to_owned(),
            pci: self.pci,
            sector_size: 1 << self.fields.lbads,
            capacity,
            ..binding(bdf)
        }
    }
}

/// The Identify namespace page and `NamespaceFacts` both use `2^lbads` bytes per logical block.
/// `NamespaceFacts.sectors` counts complete logical blocks in `sectors * 512` bytes.
///
/// Holds `bdf`, the case's own by [`take_address`], in the process's set of attached addresses, and panics where it
/// stands there already.
fn script_recorded(bdf: &str, live: &Recorded, sectors: u64) {
    let fields = Fields {
        serial: live.serial,
        ..live.fields
    };
    let pages = facts_sized(fields, sectors);
    let (controller, namespace) = identify_pages(pages.identify.raw());
    let sector_size = 1 << fields.lbads;
    let mut namespace_facts = NamespaceFacts {
        sector_size,
        sectors: sectors * 512 / u64::from(sector_size),
        ..facts()
    };
    if live.kind != DeviceKind::Ebs {
        namespace_facts.max_transfer = fields.limits.namespace_max;
        namespace_facts.boundary = fields.limits.boundary;
    }
    SCRIPT.with_borrow_mut(|script| {
        script.controller = Some(controller);
        script.namespace_data = Some(namespace);
        script.pci = Some(live.pci);
        script.facts = Some(namespace_facts);
        script.list_namespaces(&[1], 1);
        script.feature_host_id = *b"persisted-exhid!";
    });
    hold_address(bdf);
}

pub(super) fn configure_with<'l>(
    bdf: &str,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    limits: crate::storage::ReservationLimits,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    configure_binding(&binding(bdf), registration, config, limits)
}

pub(super) fn configure_within<'l>(
    bdf: &str,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    limits: crate::storage::ReservationLimits,
    deadline: &Watchdog,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    configure_binding_within(&binding(bdf), registration, config, limits, Some(deadline))
}

/// Scripts the recorded local drive at `bdf`, as [`script_recorded`] does, and returns its entry.
pub(super) fn local_drive(bdf: &str) -> NvmeBinding {
    let [_, nvme, ..] = RECORDED;
    script_recorded(bdf, &nvme, 1 << 21);
    nvme.binding(bdf, 1 << 30)
}

/// The caller must supply a `binding` with a recorded identity, script the controller, and mark `binding.bdf`
/// attached before calling `configure_binding`.
pub(super) fn configure_binding<'l>(
    binding: &NvmeBinding,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    limits: crate::storage::ReservationLimits,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    configure_binding_within(binding, registration, config, limits, None)
}

fn configure_binding_within<'l>(
    binding: &NvmeBinding,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    limits: crate::storage::ReservationLimits,
    deadline: Option<&Watchdog>,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    let expected = recorded_identity(binding).unwrap();
    // SAFETY: `Scripted` must treat the dangling handle as opaque and run callbacks on the calling thread; the
    // caller must mark `binding.bdf` attached before calling `configure_binding`.
    // `configured` requires `disable_read_changed_ns_list_log_page` at 1 where the admin poll runs SPDK's notice
    // handler.
    unsafe {
        SpdkDisk::<Scripted>::configured(
            NonNull::dangling(),
            binding.kind,
            &expected,
            config,
            Some(limits),
            Some(own()),
            (registration, deadline),
        )
    }
}

enum Formed {
    Attached(DeviceAcceptance),
    Unsupplied(DeviceAcceptance),
    Refused(SpdkAttachError),
}

fn formed(binding: &NvmeBinding, limits: crate::storage::ReservationLimits) -> (Formed, Vec<Call>) {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let outcome = configure_binding(binding, &mut registration, CONFIG, limits);
    let order = calls();
    let formed = match outcome {
        Ok(disk) => {
            let record = disk.acceptance().clone();
            stop(disk, registration);
            Formed::Attached(record)
        }
        Err(SpdkAttachError::Unsupplied(record)) => Formed::Unsupplied(*record),
        Err(refused) => Formed::Refused(refused),
    };
    (formed, order)
}

#[test]
fn attach_owns_the_identify_data_after_the_native_data_is_gone_and_through_the_stop() {
    let bdf = "scripted:identify";
    script(bdf, SERIAL, 9);
    SCRIPT.with_borrow_mut(|script| {
        script.facts = Some(NamespaceFacts {
            max_transfer: 512 << 10,
            ..facts()
        });
    });
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = configure(bdf, &mut registration).unwrap();
    let (c, n) = SCRIPT.with_borrow_mut(|script| {
        (
            script.controller.take().unwrap(),
            script.namespace_data.take().unwrap(),
        )
    });
    // SAFETY: both fixtures are readable structures.
    let expected = unsafe { IdentifyRaw::capture(&c, &*n, 1) }.unwrap();
    drop((c, n));
    let before = disk.attach_facts().cloned().unwrap();
    assert_eq!(before.identify.raw(), &expected);
    assert_eq!(
        before.identify.decoded().map(|facts| facts.sector_size),
        Ok(512)
    );
    assert_eq!(before.identity.serial, SERIAL);
    assert_eq!(before.identity.capacity, 1 << 30);
    let transfer = before.identify.transfer();
    assert_eq!(
        (transfer.namespace_max, transfer.boundary, transfer.command),
        (512 << 10, 0, 256 << 10)
    );
    assert_eq!(
        completion_is_durable(before.identify.raw().record(), &before.identity),
        Ok(())
    );
    let order = calls();
    let at = |call| order.iter().position(|&c| c == call).unwrap();
    assert!(at(Call::NamespaceData) < at(Call::NamespaceFacts));
    assert!(at(Call::NamespaceFacts) < at(Call::GetFeature));
    assert!(at(Call::GetFeature) < at(Call::AllocQpair));
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    assert_eq!(disk.attach_facts(), Some(&before));
    let native = super::disk_tests::calls().len();
    let held = (disk.loss_word()).expect("a stopped driver hands out its loss handle");
    assert!(!held.is_lost(), "a clean stop latches no loss");
    assert_eq!(
        super::disk_tests::calls().len(),
        native,
        "the stopped driver's handle takes no native call"
    );
    assert!(
        disk.detach(&registration_tests::undone(registration))
            .is_ok()
    );
    let native = super::disk_tests::calls().len();
    assert!(!held.is_lost(), "a clean detach latches no loss");
    assert_eq!(
        super::disk_tests::calls().len(),
        native,
        "the held handle's read behind the detach takes no native call"
    );
}

#[derive(Clone, Copy)]
enum Absent {
    Nothing,
    Namespace,
    OtherNamespace,
    BetweenActive,
    NoActive,
    AboveActive,
    ListedAboveCount,
    Controller,
    ControllerAndNamespace,
}

#[test]
fn each_attach_refusal_detaches_the_controller_and_frees_its_address() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    type Case = (&'static str, &'static str, u32, fn(), &'static str);
    let cases: [Case; 5] = [
        (
            "scripted:namespace",
            SERIAL,
            9,
            || SCRIPT.with_borrow_mut(|script| script.no_namespace = true),
            "SpdkAttachError::Identity part=namespace",
        ),
        (
            "scripted:serial",
            "vol0fedcba9876543210",
            9,
            || {},
            "SpdkAttachError::Identity part=serial read=\"vol0fedcba9876543210\"",
        ),
        (
            "scripted:geometry",
            SERIAL,
            12,
            || {
                SCRIPT.with_borrow_mut(|script| {
                    script.facts = Some(NamespaceFacts {
                        sector_size: 4096,
                        sectors: 1 << 18,
                        ..facts()
                    });
                });
            },
            "SpdkAttachError::Geometry",
        ),
        (
            "scripted:capture",
            SERIAL,
            9,
            || SCRIPT.with_borrow_mut(|script| script.namespace_data = None),
            "SpdkAttachError::Capture",
        ),
        (
            "scripted:qpair",
            SERIAL,
            9,
            || SCRIPT.with_borrow_mut(|script| script.no_qpair = true),
            "SpdkAttachError::Qpair",
        ),
    ];
    for (bdf, serial, lbads, adjust, code) in cases {
        SCRIPT.with_borrow_mut(|script| *script = Default::default());
        script(bdf, serial, lbads);
        adjust();
        let refused = configure(bdf, &mut registration).unwrap_err();
        assert_eq!(refused.to_string(), code);
        let order = calls();
        assert_eq!(order.last(), Some(&Call::Detach), "{bdf}: {order:?}");
        assert!(!order.contains(&Call::RegisterTimeout), "{bdf}: {order:?}");
        match &refused {
            SpdkAttachError::Qpair(record) => {
                assert_eq!(
                    (record.identity().address.as_str(), record.unsupplied()),
                    (bdf, false),
                    "the refusal carries the record the attach formed ahead of the queue pair"
                );
            }
            _ => {
                assert!(!order.contains(&Call::AllocQpair), "{bdf}: {order:?}");
                assert!(!order.contains(&Call::GetFeature), "{bdf}: {order:?}");
            }
        }
        assert!(!attached().contains(bdf), "{bdf}");
        if refused == SpdkAttachError::Capture {
            assert!(!order.contains(&Call::NamespaceFacts), "{order:?}");
        }
    }
    // For each recorded kind, `configure_binding` detaches a mismatched controller before `GetFeature`,
    // `AllocQpair` or `RegisterTimeout`, and returns `Identity` naming the failing part. Serial, model and PCI
    // errors also include the value read.
    let mut wrong = Vec::new();
    for (index, recorded) in RECORDED.iter().enumerate() {
        let other_serial = match recorded.serial {
            SERIAL => "vol0fedcba9876543210",
            _ => "AWS0F0E0D0C0B0A0999",
        };
        let other_model = match recorded.fields.model {
            INSTANCE_MODEL => EBS.model,
            _ => INSTANCE_MODEL,
        };
        let mut differing: Vec<(&str, Recorded, Absent, SpdkAttachError)> = vec![
            (
                "serial",
                Recorded {
                    serial: other_serial,
                    ..*recorded
                },
                Absent::Nothing,
                SpdkAttachError::Identity(IdentityPart::Serial {
                    read: Some(other_serial.to_owned()),
                }),
            ),
            (
                "model",
                Recorded {
                    fields: Fields {
                        model: other_model,
                        ..recorded.fields
                    },
                    ..*recorded
                },
                Absent::Nothing,
                SpdkAttachError::Identity(IdentityPart::Model {
                    read: Some(other_model.to_owned()),
                }),
            ),
            (
                "pci",
                Recorded {
                    pci: (0x1d0f, 0xcd00),
                    ..*recorded
                },
                Absent::Nothing,
                SpdkAttachError::Identity(IdentityPart::Pci {
                    read: Some((0x1d0f, 0xcd00)),
                }),
            ),
            (
                "pci-vendor",
                Recorded {
                    pci: (0x144d, recorded.pci.1),
                    ..*recorded
                },
                Absent::Nothing,
                SpdkAttachError::Identity(IdentityPart::Pci {
                    read: Some((0x144d, recorded.pci.1)),
                }),
            ),
            (
                "namespace",
                *recorded,
                Absent::Namespace,
                SpdkAttachError::Identity(IdentityPart::Namespace),
            ),
            (
                "controller",
                *recorded,
                Absent::Controller,
                SpdkAttachError::Identity(IdentityPart::Controller),
            ),
            (
                "controller-and-namespace",
                *recorded,
                Absent::ControllerAndNamespace,
                SpdkAttachError::Identity(IdentityPart::Controller),
            ),
            (
                "other-namespace-id",
                *recorded,
                Absent::OtherNamespace,
                SpdkAttachError::Identity(IdentityPart::Namespace),
            ),
            (
                "inactive-id-between-active-ids",
                *recorded,
                Absent::BetweenActive,
                SpdkAttachError::Identity(IdentityPart::Namespace),
            ),
            (
                "no-active-namespace-within-the-namespace-count",
                *recorded,
                Absent::NoActive,
                SpdkAttachError::Identity(IdentityPart::Namespace),
            ),
            (
                "inactive-id-above-the-last-active-id-within-the-namespace-count",
                *recorded,
                Absent::AboveActive,
                SpdkAttachError::Identity(IdentityPart::Namespace),
            ),
            (
                "listed-id-above-the-namespace-count",
                *recorded,
                Absent::ListedAboveCount,
                SpdkAttachError::Identity(IdentityPart::Namespace),
            ),
            (
                "serial-and-model",
                Recorded {
                    serial: other_serial,
                    fields: Fields {
                        model: other_model,
                        ..recorded.fields
                    },
                    ..*recorded
                },
                Absent::Nothing,
                SpdkAttachError::Identity(IdentityPart::Serial {
                    read: Some(other_serial.to_owned()),
                }),
            ),
            (
                "model-and-pci",
                Recorded {
                    pci: (0x1d0f, 0xcd00),
                    fields: Fields {
                        model: other_model,
                        ..recorded.fields
                    },
                    ..*recorded
                },
                Absent::Nothing,
                SpdkAttachError::Identity(IdentityPart::Model {
                    read: Some(other_model.to_owned()),
                }),
            ),
            (
                "namespace-and-serial",
                Recorded {
                    serial: other_serial,
                    ..*recorded
                },
                Absent::Namespace,
                SpdkAttachError::Identity(IdentityPart::Namespace),
            ),
        ];
        if recorded.kind == DeviceKind::Hdd && recorded.pci == (0x1d0f, 0x8061) {
            differing.push((
                "pci-of-another-hdd-row",
                Recorded {
                    pci: (0x1d0f, 0xcd02),
                    ..*recorded
                },
                Absent::Nothing,
                SpdkAttachError::Identity(IdentityPart::Pci {
                    read: Some((0x1d0f, 0xcd02)),
                }),
            ));
        }
        for (part, live, absent, error) in differing {
            let bdf = format!("scripted:differs-{index}-{part}");
            SCRIPT.take();
            script_recorded(&bdf, &live, 1 << 21);
            type Listing = (Vec<u32>, u32, u32, Vec<u32>, bool);
            let listing: Option<Listing> = match absent {
                Absent::OtherNamespace => Some((vec![2], 2, 1, Vec::new(), false)),
                Absent::BetweenActive => Some((vec![2, 5, 9], 9, 7, vec![2, 5], false)),
                Absent::NoActive => Some((Vec::new(), 1, 1, Vec::new(), false)),
                Absent::AboveActive => Some((vec![2, 5], 9, 7, vec![2, 5], false)),
                Absent::ListedAboveCount => Some((vec![2, 5, 9], 8, 9, vec![2, 5], true)),
                Absent::Nothing
                | Absent::Namespace
                | Absent::Controller
                | Absent::ControllerAndNamespace => None,
            };
            SCRIPT.with_borrow_mut(|script| {
                if let Some((active, count, ..)) = &listing {
                    script.list_namespaces(active, *count);
                }
                match absent {
                    Absent::Namespace => script.no_namespace = true,
                    Absent::Controller => script.controller = None,
                    Absent::ControllerAndNamespace => {
                        script.controller = None;
                        script.no_namespace = true;
                    }
                    Absent::Nothing
                    | Absent::OtherNamespace
                    | Absent::BetweenActive
                    | Absent::NoActive
                    | Absent::AboveActive
                    | Absent::ListedAboveCount => {}
                }
            });
            let nsid = listing.as_ref().map_or(1, |listing| listing.2);
            let cursors = listing
                .as_ref()
                .map_or(Vec::new(), |listing| listing.3.clone());
            let refused = configure_binding(
                &NvmeBinding {
                    nsid,
                    ..recorded.binding(&bdf, 1 << 30)
                },
                &mut registration,
                CONFIG,
                crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
            );
            let order = calls();
            let walked = match (absent, &listing) {
                (Absent::Controller | Absent::ControllerAndNamespace, _) => {
                    vec![Call::ControllerData]
                }
                (_, Some((.., cursors, looks_up))) => {
                    let mut order = vec![Call::ControllerData, Call::Pci];
                    order.resize(3 + cursors.len(), Call::ActiveNamespace);
                    if *looks_up {
                        order.push(Call::Namespace);
                    }
                    order
                }
                (_, None) => EARLY_DETACH[..4].to_vec(),
            };
            let looked_up = match walked.contains(&Call::Namespace) {
                true => vec![nsid],
                false => Vec::new(),
            };
            let field = matches!(
                error,
                SpdkAttachError::Identity(
                    IdentityPart::Serial { .. }
                        | IdentityPart::Model { .. }
                        | IdentityPart::Pci { .. }
                )
            );
            if refused.as_ref().err() != Some(&error)
                || order.last() != Some(&Call::Detach)
                || [Call::GetFeature, Call::AllocQpair, Call::RegisterTimeout]
                    .iter()
                    .any(|call| order.contains(call))
                || (field && order.contains(&Call::NamespaceData))
                || order != [&walked[..], &ROLLBACK].concat()
                || SCRIPT.with_borrow(|script| script.lookups != looked_up)
                || SCRIPT.with_borrow(|script| script.cursors != cursors)
                || attached().contains(&bdf)
            {
                wrong.push(format!(
                    "{} {part}: {:?} {order:?}",
                    recorded.kind,
                    refused.err()
                ));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_refused_detach_after_a_capture_failure_keeps_the_address_reserved() {
    let bdf = "scripted:capture-detach";
    script(bdf, SERIAL, 9);
    SCRIPT.with_borrow_mut(|script| {
        script.namespace_data = None;
        script.detach.push_back(-libc::ENOMEM);
    });
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    assert_eq!(
        configure(bdf, &mut registration).unwrap_err(),
        SpdkAttachError::Capture
    );
    assert!(attached().contains(bdf));
    assert!(!calls().contains(&Call::AllocQpair));
}

fn sys_ctratt() -> spdk_sys::spdk_nvme_cdata_ctratt {
    spdk_sys::spdk_nvme_cdata_ctratt { raw: 1 }
}

#[test]
fn a_controller_without_eds_detaches_before_qpair_or_reservation_commands() {
    let bdf = "scripted:no-eds";
    script(bdf, SERIAL, 9);
    SCRIPT.with_borrow_mut(|s| {
        s.controller.as_mut().unwrap().ctratt = spdk_sys::spdk_nvme_cdata_ctratt { raw: 0 }
    });
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    assert_eq!(
        configure(bdf, &mut registration).unwrap_err(),
        SpdkAttachError::ExtendedReportUnsupported
    );
    assert_eq!(calls().last(), Some(&Call::Detach));
    for call in [
        Call::Register,
        Call::Report,
        Call::Acquire,
        Call::AllocQpair,
        Call::GetFeature,
    ] {
        assert!(!calls().contains(&call));
    }
    assert!(!attached().contains(bdf));
}

#[test]
fn attach_refuses_reservation_depth_and_report_transfer_limits_before_allocating_a_qpair() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    for (name, limits) in [
        (
            "depth",
            crate::storage::ReservationLimits::new(2, 8, 10, 10).unwrap(),
        ),
        (
            "transfer",
            crate::storage::ReservationLimits::new(2048, 2, 10, 10).unwrap(),
        ),
    ] {
        SCRIPT.take();
        let bdf = format!("scripted:attach-reservation-{name}");
        script(&bdf, SERIAL, 9);
        assert_eq!(
            configure_with(&bdf, &mut registration, CONFIG, limits).unwrap_err(),
            SpdkAttachError::ReservationLimits
        );
        assert_eq!(calls().last(), Some(&Call::Detach));
        assert!(!calls().contains(&Call::AllocQpair));
        assert!(!calls().contains(&Call::GetFeature));
        assert!(!attached().contains(&bdf));
    }
}

/// `sliced` models a 1 GiB namespace with `stripe` measured in blocks.
///
/// `sliced` returns the capacity in bytes or the attach error, the native call sequence, and whether `bdf` was
/// held when the attach returned.
fn sliced(
    bdf: &str,
    recorded: &Recorded,
    stripe: u32,
    slice: Slice,
) -> (Result<u64, SpdkAttachError>, Vec<Call>, bool) {
    SCRIPT.take();
    script_recorded(bdf, recorded, 1 << 21);
    SCRIPT.with_borrow_mut(|script| script.facts.as_mut().unwrap().boundary = stripe);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let config = SpdkConfig {
        slice: Some(slice),
        ..CONFIG
    };
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let ended = configure_binding(
        &recorded.binding(bdf, 1 << 30),
        &mut registration,
        config,
        limits,
    );
    let (order, held) = (calls(), attached().contains(bdf));
    let ended = ended.map(|disk| {
        let capacity = disk.geometry().capacity;
        stop(disk, registration);
        capacity
    });
    (ended, order, held)
}

/// The slice base must be a multiple of the atomic unit, each reported boundary period, and the stripe length.
/// Each rejected base violates exactly one alignment requirement; the rejected `every` row isolates the stripe
/// length.
#[test]
fn an_attach_holds_a_slice_s_base_to_the_atomic_unit_each_boundary_s_period_and_the_stripe() {
    let (ebs, nvme) = (RECORDED[0], RECORDED[1]);
    let of = |recorded: Recorded, fields: Fields| Recorded { fields, ..recorded };
    let unit = Fields {
        nsfeat: 0x02,
        nawupf: 31,
        ..NVME_CD01
    };
    let standard = Fields {
        nsfeat: 0x02,
        nabspf: 63,
        ..NVME_CD01
    };
    let vendor = Fields {
        vendor: Some((31, 7, 127)),
        ..RESERVING_EBS
    };
    let every = Fields {
        nabspf: 63,
        ..vendor
    };
    let wide = Fields {
        lbads: 12,
        nsfeat: 0x02,
        nabspf: 7,
        ..NVME_CD01
    };
    let grain = |bytes| Some(LimitsError::SliceBase(bytes));
    let split = |stripe| Some(LimitsError::Boundary(stripe));
    let rows: [(&str, Recorded, u32, u64, Option<LimitsError>); 8] = [
        ("unit", of(nvme, unit), 0, 4096, grain(32 * 512)),
        ("standard", of(nvme, standard), 0, 4096, grain(64 * 512)),
        ("vendor", of(ebs, vendor), 0, 3 * 32 * 512, grain(128 * 512)),
        ("stripe", nvme, 256, 4096, split(256)),
        ("wide", of(nvme, wide), 0, 4096, grain(8 * 4096)),
        ("wide", of(nvme, wide), 32, 8 * 4096, split(32)),
        ("every", of(ebs, every), 256, 128 * 512, split(256)),
        ("every", of(ebs, every), 0, 3 * 256 * 512, None),
    ];
    for (name, recorded, stripe, base, off) in rows {
        let bdf = format!("scripted:slice-{name}-{base}");
        let length = 1 << 29;
        let slice = Slice { base, length };
        let (ended, order, held) = sliced(&bdf, &recorded, stripe, slice);
        let row = format!("{name} at {base}: {ended:?} {order:?}");
        match off {
            Some(refusal) => {
                assert_eq!(ended, Err(SpdkAttachError::Limits(refusal)), "{row}");
                assert_eq!(order, EARLY_DETACH, "{row}");
                assert!(!held, "{row}");
            }
            None => {
                assert_eq!(ended, Ok(length), "{row}");
                let attached = [Call::AllocQpair, Call::RegisterTimeout];
                assert!(order.ends_with(&attached) && held, "{row}");
            }
        }
    }
}

#[test]
fn an_attach_registers_the_timeout_callback_only_where_its_configuration_names_a_threshold() {
    for (timeout_io_us, registered) in [(Some(1_000_000), 1), (None, 0)] {
        let recorded = RECORDED[1];
        let bdf = format!("scripted:report-{registered}");
        SCRIPT.take();
        script_recorded(&bdf, &recorded, 1 << 21);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let config = SpdkConfig {
            timeout_io_us,
            ..CONFIG
        };
        let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
        let disk = configure_binding(
            &recorded.binding(&bdf, 1 << 30),
            &mut registration,
            config,
            limits,
        );
        let disk = disk.expect("the attach stands");
        let calls = calls();
        let count = |named| calls.iter().filter(|&&call| call == named).count();
        assert_eq!(
            (count(Call::AllocQpair), count(Call::RegisterTimeout)),
            (1, registered),
            "{timeout_io_us:?}: {calls:?}"
        );
        stop(disk, registration);
    }
}

/// A volatile write cache restricts EBS slice attachment to base zero.
#[test]
fn a_device_whose_profile_does_not_derive_takes_a_slice_at_base_zero_alone() {
    let cached = Recorded {
        fields: Fields {
            vwc: 1,
            ..RESERVING_EBS
        },
        ..RECORDED[0]
    };
    let length = 1 << 29;
    let above = Slice {
        base: length,
        length,
    };
    let (ended, order, held) = sliced("scripted:slice-no-profile-above", &cached, 0, above);
    assert!(
        matches!(
            ended,
            Err(SpdkAttachError::Limits(LimitsError::SliceBase(_)))
        ),
        "{ended:?}"
    );
    assert_eq!(order, EARLY_DETACH);
    assert!(!held);
    let zero = Slice { base: 0, length };
    let (ended, order, held) = sliced("scripted:slice-no-profile-zero", &cached, 0, zero);
    assert_eq!(ended, Ok(length), "{order:?}");
    assert!(held);
}

#[test]
fn configured_reports_count_records_by_the_confirmed_host_id_at_every_controller_id() {
    let bdf = "scripted:configured-exhid-report";
    script(bdf, SERIAL, 9);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = configure(bdf, &mut registration).unwrap();
    let order = calls();
    let at = |call| order.iter().position(|&c| c == call).unwrap();
    assert!(
        at(Call::GetFeature) < at(Call::Admin),
        "the confirmation polls its Get Features"
    );
    // Every row reads controller ID 65535; only the host ID identifies the own record.
    let mut bytes = [0; 192];
    bytes[5] = 2;
    for row in [64, 128] {
        bytes[row..row + 2].copy_from_slice(&0xFFFFu16.to_le_bytes());
        bytes[row + 16..row + 32].fill(7);
    }
    let key = own().key.encode().to_le_bytes();
    bytes[72..80].copy_from_slice(&key);
    bytes[80..96].copy_from_slice(b"persisted-exhid!");
    assert_eq!(disk.check_reservation_report(&bytes), Ok(()));
    bytes[5] = 3;
    assert_eq!(
        disk.check_reservation_report(&bytes),
        Err(crate::storage::ReportError::Inconclusive { regctl: 3 }),
        "a header over the bound with one visible own record"
    );
    bytes[136..144].copy_from_slice(&key);
    bytes[144..160].copy_from_slice(b"persisted-exhid!");
    for regctl in [2, 3] {
        bytes[5] = regctl;
        assert_eq!(
            disk.check_reservation_report(&bytes),
            Err(crate::storage::ReportError::DuplicateOwnHostId { records: 2 }),
            "a visible duplicate refuses with its own cause under REGCTL {regctl}"
        );
    }
    bytes[5] = 0;
    assert_eq!(disk.check_reservation_report(&bytes[..64]), Ok(()));
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    assert!(
        disk.detach(&registration_tests::undone(registration))
            .is_ok()
    );
}

#[test]
fn duplicate_production_attach_preserves_the_live_pair_before_authentication() {
    use crate::failover::assignment_tests::record;
    let setup = crate::bind::authority_tests::Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    let bdf = "0000:ab:1f.0";
    mappings.nvme.as_mut().unwrap().bdf = bdf.into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let before = std::fs::read(setup.state.join("authority")).unwrap();
    std::fs::remove_file(setup.state.join("host.key")).unwrap();
    hold_address(bdf);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let host = setup.host().clone();
    SCRIPT.take();
    let refused = SpdkDisk::<Scripted>::attach(
        &host,
        &setup.lock,
        &crate::bind::authority_tests::Placement,
        &mut registration,
        CONFIG,
        crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap(),
    );
    assert!(matches!(refused, Err(SpdkAttachError::AlreadyAttached)));
    assert!(calls().is_empty());
    assert_eq!(
        std::fs::read(setup.state.join("authority")).unwrap(),
        before
    );
    assert_eq!(
        crate::failover::record::LocalRecord::decode(&before).unwrap(),
        record()
    );
    assert!(attached().remove(bdf));
}

#[test]
fn the_running_driver_holds_its_address_s_device_lock_until_detach() {
    let setup = crate::bind::authority_tests::Setup::new();
    let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
    let bdf = "0000:ab:1d.7";
    script(bdf, SERIAL, 9);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = configure(bdf, &mut registration).unwrap();
    disk.hold(DeviceLock::acquire(&locks, bdf).unwrap());
    assert_eq!(
        DeviceLock::acquire(&locks, bdf)
            .map(drop)
            .map_err(|error| error.kind()),
        Err(std::io::ErrorKind::WouldBlock),
        "the running driver holds its address's lock"
    );
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    assert!(
        disk.detach(&registration_tests::undone(registration))
            .is_ok()
    );
    device_acquired_once_free(&locks, bdf).expect("detach released the lock");
}

/// The fixture mirrors the kernel's bind-time `driver` symlink of `bdf`, and the device's `vendor` and `device`
/// files with the pair the fixtures record unless a case records another ([`stamp_pci`]). It takes `bdf` for the
/// case first ([`take_address`]).
pub(crate) fn bind_driver(host: &crate::bind::Host, bdf: &str, driver: &str) {
    take_address(bdf);
    let pci = host.pci(bdf);
    std::fs::create_dir_all(&pci).unwrap();
    let target = host.sys.join("bus/pci/drivers").join(driver);
    std::fs::create_dir_all(&target).unwrap();
    std::os::unix::fs::symlink(target, pci.join("driver")).unwrap();
    stamp_pci(host, bdf, (0x1d0f, 0x8061));
}

/// Writes the `vendor` and `device` files of `bdf` with `pair`, as the kernel shows a device's PCI identity: the
/// pair an attach holds to the recorded one ahead of its connect.
pub(crate) fn stamp_pci(host: &crate::bind::Host, bdf: &str, pair: (u16, u16)) {
    let pci = host.pci(bdf);
    std::fs::write(pci.join("vendor"), format!("{:#06x}\n", pair.0)).unwrap();
    std::fs::write(pci.join("device"), format!("{:#06x}\n", pair.1)).unwrap();
}

fn recorded_setup(recorded: &Recorded, bdf: &str) -> crate::bind::authority_tests::Setup {
    recorded_in(crate::bind::authority_tests::Setup::new(), recorded, bdf)
}

/// The owner's setup and the scripted controller of `RECORDED[row]` at `bdf`. It holds `bdf` in the process's set
/// of attached addresses as [`recorded_attach`] does, and `bdf` is the case's own, as [`take_address`] states.
pub(crate) fn recorded_owner_attach(row: usize, bdf: &str) -> crate::bind::authority_tests::Setup {
    let recorded = RECORDED[row];
    let setup = recorded_in(crate::bind::authority_tests::owner_setup(), &recorded, bdf);
    SCRIPT.take();
    script_recorded(bdf, &recorded, super::super::identify_fixture::SECTORS);
    assert!(attached().remove(bdf));
    setup
}

fn recorded_in(
    setup: crate::bind::authority_tests::Setup,
    recorded: &Recorded,
    bdf: &str,
) -> crate::bind::authority_tests::Setup {
    let mut mappings = setup.lock.mappings().unwrap();
    let nvme = mappings.nvme.as_mut().unwrap();
    nvme.bdf = bdf.into();
    nvme.kind = recorded.kind;
    nvme.serial = recorded.serial.into();
    nvme.pci = recorded.pci;
    nvme.sector_size = 1 << recorded.fields.lbads;
    mappings.write(&setup.state.join("mappings")).unwrap();
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    stamp_pci(setup.host(), bdf, recorded.pci);
    setup
}

#[derive(Clone, Copy)]
pub(crate) enum Live {
    Recorded,
    Serial(&'static str),
    VolatileCache,
    Nawupf15,
    Nmic1,
    NoQpair,
    DetachRefused,
    Unconnected,
}

pub(crate) fn grant_transfer(max_transfer: u32) {
    SCRIPT.with_borrow_mut(|script| {
        let facts = script.facts.as_mut().expect("scripted namespace facts");
        facts.max_transfer = max_transfer;
    });
}

pub(crate) fn granted_transfer() -> Option<u32> {
    SCRIPT.with_borrow(|script| script.facts.map(|facts| facts.max_transfer))
}

/// [`recorded_attach`] of the first recorded row as it stands, with a controller whose Get Features reads back the
/// host identifier of the pair that the assignment tests' record holds. `bdf` is the case's own, as [`take_address`]
/// states.
pub(crate) fn recorded_serving_attach(bdf: &str) -> crate::bind::authority_tests::Setup {
    let setup = recorded_attach(0, Live::Recorded, bdf);
    let pair = crate::failover::assignment_tests::record().pair();
    SCRIPT.with_borrow_mut(|script| script.feature_host_id = pair.exhid.bytes());
    setup
}

/// The setup and the scripted controller of `RECORDED[row]` at `bdf`, as `live` alters it.
///
/// While it scripts, the fixture holds `bdf` in the process's set of attached addresses: `script_recorded` puts it
/// there and this function takes it out before it returns. An attach that `mark` accepts puts the address into the set
/// before the native connect, for as long as the case's driver holds the controller. `bdf` is the case's own, as
/// [`take_address`] states, and one case may attach it more than once.
pub(crate) fn recorded_attach(
    row: usize,
    live: Live,
    bdf: &str,
) -> crate::bind::authority_tests::Setup {
    let recorded = RECORDED[row];
    let setup = recorded_setup(&recorded, bdf);
    let scripted = match live {
        Live::Recorded | Live::DetachRefused | Live::Nmic1 | Live::NoQpair | Live::Unconnected => {
            recorded
        }
        Live::Serial(serial) => Recorded { serial, ..recorded },
        Live::VolatileCache => Recorded {
            fields: Fields {
                vwc: 1,
                ..recorded.fields
            },
            ..recorded
        },
        Live::Nawupf15 => Recorded {
            fields: Fields {
                nawupf: 15,
                ..recorded.fields
            },
            ..recorded
        },
    };
    SCRIPT.take();
    script_recorded(bdf, &scripted, super::super::identify_fixture::SECTORS);
    if let Live::Nmic1 = live {
        SCRIPT.with_borrow_mut(|script| {
            let namespace = script.namespace_data.as_mut().unwrap();
            namespace.nmic._bitfield_1 = spdk_sys::__BindgenBitfieldUnit::new([1]);
        });
    }
    if let Live::NoQpair = live {
        SCRIPT.with_borrow_mut(|script| script.no_qpair = true);
    }
    if let Live::DetachRefused = live {
        SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
    }
    assert!(attached().remove(bdf));
    if let Live::Unconnected = live {
        SCRIPT.with_borrow_mut(|script| script.controller = None);
    }
    setup
}

/// `hook` runs on this thread's next scripted detach, before the script answers it.
pub(crate) fn on_detach(hook: Box<dyn FnOnce()>) {
    SCRIPT.with_borrow_mut(|script| script.detaching = Some(hook));
}

/// `unit` comes from the derived profile.
fn readings(
    recorded: &Recorded,
    unit: Option<(u64, UnitSource)>,
    share_fits: bool,
) -> (CacheReading, AtomicReading, OwnershipReading) {
    (
        CacheReading {
            volatile_write_cache: recorded.fields.vwc & 1 == 1,
        },
        AtomicReading {
            sector_size: 1 << recorded.fields.lbads,
            awupf: recorded.fields.awupf,
            nawupf: recorded.fields.nawupf,
            namespace_atomics: recorded.fields.nsfeat & 2 != 0,
            unit,
        },
        OwnershipReading {
            extended_host_id: recorded.fields.ctratt & 1 == 1,
            reservations: recorded.fields.oncs >> 5 & 1 == 1,
            share_fits,
            shared_namespace: false,
        },
    )
}

fn holds(
    record: &DeviceAcceptance,
    (cache, atomic, ownership): (CacheReading, AtomicReading, OwnershipReading),
    verdicts: [SupplyVerdict; 4],
) -> bool {
    *record.durable().reading() == Observation::Read(cache)
        && *record.atomic().reading() == Observation::Read(atomic)
        && *record.ownership().reading() == Observation::Read(ownership)
        && matches!(record.loss().reading(), LossReading::LabelAtOpen { .. })
            == (verdicts[3] == LABEL_AT_OPEN)
        && record.verdicts() == verdicts
}

const NO_MECHANISM: SupplyVerdict = SupplyVerdict::Refused(SupplyRefusal::NoMechanism);

const LABEL_AT_OPEN: SupplyVerdict = SupplyVerdict::Accepted(Mechanism::LabelAtOpen);

const SINGLE_REACH: SupplyVerdict = SupplyVerdict::Accepted(Mechanism::SingleReach);

pub(super) const EARLY_DETACH: [Call; 10] = [
    Call::ControllerData,
    Call::Pci,
    Call::ActiveNamespace,
    Call::Namespace,
    Call::NamespaceData,
    Call::NamespaceFacts,
    Call::Disconnect,
    Call::Admin,
    Call::Registers,
    Call::Detach,
];

pub(super) const ROLLBACK: [Call; 4] =
    [Call::Disconnect, Call::Admin, Call::Registers, Call::Detach];

pub(super) const ATTACHED_UNIDENTIFIED: [Call; 8] = [
    Call::ControllerData,
    Call::Pci,
    Call::ActiveNamespace,
    Call::Namespace,
    Call::NamespaceData,
    Call::NamespaceFacts,
    Call::AllocQpair,
    Call::RegisterTimeout,
];

fn local_verdicts(recorded: &Recorded) -> [SupplyVerdict; 4] {
    let durable = ACCEPTED[0];
    let cached = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    )));
    match (recorded.kind, recorded.pci) {
        (DeviceKind::Ebs, _) => ACCEPTED,
        (DeviceKind::Nvme, (0x1d0f, 0xcd01)) => [
            durable,
            SupplyVerdict::Accepted(Mechanism::Sealed),
            SINGLE_REACH,
            LABEL_AT_OPEN,
        ],
        (DeviceKind::Hdd, (0x1d0f, 0xcd02)) => [cached, cached, SINGLE_REACH, NO_MECHANISM],
        (DeviceKind::Hdd, (0x1d0f, 0x8061)) => [durable, ACCEPTED[1], SINGLE_REACH, LABEL_AT_OPEN],
        (kind, pci) => panic!("{kind} on {pci:04x?} is no recorded row"),
    }
}

fn labelled(recorded: &Recorded) -> bool {
    matches!(
        (recorded.kind, recorded.pci),
        (DeviceKind::Nvme, (0x1d0f, 0xcd01)) | (DeviceKind::Hdd, (0x1d0f, 0x8061))
    )
}

fn unsupplied_record() -> DeviceAcceptance {
    let facts = super::super::identify_fixture::facts(HDD_CD02);
    let identity =
        recorded_identity(&RECORDED[2].binding("0000:ab:1c.0", facts.identity.capacity)).unwrap();
    DeviceAcceptance::form(
        DeviceKind::Hdd,
        identity.address,
        identity.model,
        identity.pci,
        &facts,
        true,
    )
}

struct Local {
    name: &'static str,
    recorded: Recorded,
    registrants: u32,
    report_bytes: u32,
    ownership: OwnershipReading,
    verdicts: [SupplyVerdict; 4],
}

fn local_cases() -> [Local; 7] {
    let (nvme, cd02, hdd) = (RECORDED[1], RECORDED[2], RECORDED[3]);
    let reads = |extended_host_id, reservations, share_fits| OwnershipReading {
        extended_host_id,
        reservations,
        share_fits,
        shared_namespace: false,
    };
    let (durable, atomic) = (ACCEPTED[0], ACCEPTED[1]);
    let sealed = SupplyVerdict::Accepted(Mechanism::Sealed);
    let cached = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    )));
    [
        Local {
            name: "nvme cd01",
            recorded: nvme,
            registrants: 2048,
            report_bytes: 131_200,
            ownership: reads(false, false, false),
            verdicts: [durable, sealed, SINGLE_REACH, LABEL_AT_OPEN],
        },
        Local {
            name: "nvme cd01 with one 4096-byte block",
            recorded: Recorded {
                fields: Fields {
                    lbads: 12,
                    ..NVME_CD01
                },
                ..nvme
            },
            registrants: 2048,
            report_bytes: 131_200,
            ownership: reads(false, false, false),
            verdicts: [durable, atomic, SINGLE_REACH, LABEL_AT_OPEN],
        },
        Local {
            name: "hdd cd02",
            recorded: cd02,
            registrants: 2048,
            report_bytes: 131_200,
            ownership: reads(false, false, true),
            verdicts: [cached, cached, SINGLE_REACH, NO_MECHANISM],
        },
        Local {
            name: "hdd cd02 with a Report of the 262144-byte command cap",
            recorded: cd02,
            registrants: 4094,
            report_bytes: 262_144,
            ownership: reads(false, false, true),
            verdicts: [cached, cached, SINGLE_REACH, NO_MECHANISM],
        },
        Local {
            name: "hdd cd02 with a Report one row above the command cap",
            recorded: cd02,
            registrants: 4095,
            report_bytes: 262_208,
            ownership: reads(false, false, false),
            verdicts: [cached, cached, SINGLE_REACH, NO_MECHANISM],
        },
        Local {
            name: "hdd 8061",
            recorded: hdd,
            registrants: 2048,
            report_bytes: 131_200,
            ownership: reads(false, false, true),
            verdicts: [durable, atomic, SINGLE_REACH, LABEL_AT_OPEN],
        },
        Local {
            name: "hdd 8061 with CTRATT bit 0 and ONCS bit 5",
            recorded: Recorded {
                fields: Fields {
                    ctratt: 1,
                    oncs: 1 << 5,
                    ..HDD_8061
                },
                ..hdd
            },
            registrants: 2048,
            report_bytes: 131_200,
            ownership: reads(true, true, true),
            verdicts: [durable, atomic, SINGLE_REACH, LABEL_AT_OPEN],
        },
    ]
}

#[test]
fn an_authority_attaches_no_nvme_or_hdd_device_and_with_none_the_nvme_and_st1_records_accept_and_the_cd02_record_ends_unsupplied()
 {
    use crate::failover::admission::AdmissionError;
    let mut wrong = Vec::new();
    let cases = local_cases();
    let each = |case| [(case, "fresh"), (case, "qualification"), (case, "restart")];
    let entries = cases.iter().enumerate().flat_map(each);
    for (entry, ((index, case), name)) in entries.enumerate() {
        let recorded = &case.recorded;
        let bdf = format!("0000:ac:0{index}.{}", entry % 3);
        let setup = recorded_setup(recorded, &bdf);
        let authority = std::fs::read(setup.state.join("authority")).unwrap();
        let host = setup.host().clone();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        SCRIPT.take();
        script_recorded(&bdf, recorded, super::super::identify_fixture::SECTORS);
        assert!(attached().remove(&bdf));
        let limits = crate::storage::ReservationLimits::new(case.registrants, 2, 10, 10).unwrap();
        assert_eq!(limits.report_bytes(), case.report_bytes, "{}", case.name);
        let under_authority = name != "qualification";
        let held_lock =
            under_authority.then(|| super::connect_tests::held_device_lock(&setup, &bdf));
        let ended = match name {
            "fresh" => SpdkDisk::<Scripted>::attach(
                &host,
                &setup.lock,
                &crate::bind::authority_tests::Placement,
                &mut registration,
                CONFIG,
                limits,
            ),
            "restart" => SpdkDisk::<Scripted>::attach_restart(
                &host,
                &setup.lock,
                &mut registration,
                CONFIG,
                crate::failover::assignment_tests::record(),
                limits,
            ),
            _ => SpdkDisk::<Scripted>::attach_without_authority(
                &host,
                &setup.lock,
                &mut registration,
                CONFIG,
                own(),
                limits,
            ),
        };
        drop(held_lock);
        let order = calls();
        let identity = AcceptedIdentity {
            address: bdf.clone(),
            serial: recorded.serial.to_owned(),
            model: recorded.fields.model.to_owned(),
            pci: recorded.pci,
            nsid: 1,
            sector_size: 1 << recorded.fields.lbads,
            capacity: 64 << 30,
        };
        let (cache, atomic, _) = readings(recorded, recorded.unit, case.ownership.share_fits);
        let judged = |record: &DeviceAcceptance| {
            record.kind() == recorded.kind
                && *record.identity() == identity
                && holds(record, (cache, atomic, case.ownership), case.verdicts)
        };
        let connect = [Call::ConnectOptions, Call::Connect];
        let nvme = labelled(recorded);
        let (held, refusal) = match (name, ended) {
            (
                "fresh" | "restart",
                Err(refusal @ SpdkAttachError::Authority(AdmissionError::Unattached)),
            ) => (order.is_empty(), Some(refusal)),
            ("qualification", Ok(disk)) if nvme => {
                let accepted = judged(disk.acceptance())
                    && disk.acceptance().accepted()
                    && order == [&connect[..], &ATTACHED_UNIDENTIFIED].concat();
                stop(disk, registration);
                (accepted, None)
            }
            ("qualification", Err(SpdkAttachError::Unsupplied(record))) if !nvme => (
                judged(&record) && order == [&connect[..], &EARLY_DETACH].concat(),
                Some(SpdkAttachError::Unsupplied(record)),
            ),
            (_, other) => (false, other.err()),
        };
        // The take stands right behind a release of the same lock, and the kernel ends a lock with the last
        // reference to its open file: a listing of this process's descriptors can hold one past the drop.
        let lock = device_acquired_once_free(&host.under_root(Path::new(DEVICE_LOCKS)), &bdf);
        if !held
            || attached().contains(&bdf)
            || lock.is_err()
            || std::fs::read(setup.state.join("authority")).unwrap() != authority
        {
            wrong.push(format!("{} {name} {bdf}: {refusal:?} {order:?}", case.name));
        }
    }
    assert_eq!(
        wrong,
        Vec::<String>::new(),
        "an admission that follows the table attaches nvme under an authority and confirms nothing of its owner, and one that refuses behind the device lock reads the lock the case holds"
    );
}

/// The supply check requires a root span of 524,288 bytes. The attach of a single-reach disk one sector short of
/// it returns `Unsupplied` with `BelowRootSpan` before queue allocation or command submission, detaches the
/// controller, and frees the address and the device lock. A disk of exactly 524,288 bytes passes the supply check.
#[test]
fn the_attach_of_a_single_reach_disk_one_sector_below_524288_bytes_ends_unsupplied_ahead_of_a_queue_pair()
 {
    let connect = [Call::ConnectOptions, Call::Connect];
    for (row, recorded) in [(1, RECORDED[1]), (3, RECORDED[3])] {
        for (short, sectors) in [(true, 1023u64), (false, 1024)] {
            let case = format!("{} of {sectors} sectors", recorded.kind);
            let bdf = format!("0000:b5:0{row}.{}", u8::from(short));
            let setup = recorded_setup(&recorded, &bdf);
            let mut mappings = setup.lock.mappings().unwrap();
            mappings.nvme.as_mut().unwrap().capacity = sectors * 512;
            mappings.write(&setup.state.join("mappings")).unwrap();
            let host = setup.host().clone();
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &arena);
            SCRIPT.take();
            script_recorded(&bdf, &recorded, sectors);
            assert!(attached().remove(&bdf));
            let limits = crate::storage::ReservationLimits::new(2048, 2, 10, 10).unwrap();
            let ended = SpdkDisk::<Scripted>::attach_without_authority(
                &host,
                &setup.lock,
                &mut registration,
                CONFIG,
                own(),
                limits,
            );
            let order = calls();
            match (short, ended) {
                (true, Err(SpdkAttachError::Unsupplied(record))) => {
                    let sector = u64::from(record.identity().sector_size);
                    let below = SupplyRefusal::BelowRootSpan {
                        capacity: 524_288 - sector,
                        least: 524_288,
                    };
                    assert_eq!(
                        record.atomic().verdict(),
                        SupplyVerdict::Refused(below),
                        "{case}"
                    );
                    assert_eq!(
                        order,
                        [&connect[..], &EARLY_DETACH].concat(),
                        "{case}: the refusal allocates no queue pair, submits no command and detaches"
                    );
                    assert!(!attached().contains(&bdf), "{case}: the address is free");
                    let locks = host.under_root(Path::new(DEVICE_LOCKS));
                    assert!(
                        device_acquired_once_free(&locks, &bdf).is_ok(),
                        "{case}: the device lock is free"
                    );
                }
                (false, Ok(disk)) => {
                    assert!(disk.acceptance().accepted(), "{case}");
                    assert_eq!(
                        order,
                        [&connect[..], &ATTACHED_UNIDENTIFIED].concat(),
                        "{case}: the attach passes the supply check and allocates its queue pair"
                    );
                    stop(disk, registration);
                }
                (true, Ok(disk)) => {
                    stop(disk, registration);
                    panic!("{case}: the attach passed the supply check: {order:?}");
                }
                (_, Err(refused)) => panic!("{case}: {refused:?} {order:?}"),
            }
        }
    }
}

/// The scripted device uses the submitting driver's sector size to determine how many bytes to fill.
#[test]
fn a_scripted_read_fills_its_own_driver_s_sectors_by_turns_over_two_attaches_and_behind_a_detach() {
    SCRIPT.take();
    let env = Environment::detached();
    let arenas = [(); 3].map(|()| registration_tests::new_arena());
    let mut page = [0u8; 3 * 4096];
    let backing = NonNull::from(&mut page).cast::<u8>();
    let memory = |len: u32| DmaRange::new(backing, 0, len);
    let attached = |bdf: &str, lbads: u32, registration: &mut ArenaRegistration<'_>| {
        script(bdf, SERIAL, lbads);
        SCRIPT.with_borrow_mut(|script| {
            script.facts = Some(NamespaceFacts {
                sector_size: 1 << lbads,
                sectors: 1 << (30 - lbads),
                ..facts()
            });
        });
        let recorded = NvmeBinding {
            sector_size: 1 << lbads,
            ..binding(bdf)
        };
        let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
        let mut disk = configure_binding(&recorded, registration, CONFIG, limits).unwrap();
        disk.mark_verified(memory(4096));
        disk
    };
    let filled = |disk: &mut SpdkDisk<'_, Scripted>, len: u32| {
        let before = SCRIPT.with_borrow(|script| script.fills.len());
        let (token, device) = (CommandToken::from_raw(0), DeviceRange::new(0, len).unwrap());
        // SAFETY: `page` outlives the command and holds 12,288 bytes, the most that three sectors of 4,096 bytes fill.
        unsafe { disk.submit_read(token, device, memory(len)) }.unwrap();
        let mut out = Vec::with_capacity(1);
        disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
        assert_eq!(out.len(), 1, "premise: the read of {len} bytes ended");
        SCRIPT.with_borrow(|script| script.fills[before..].to_vec())
    };
    let mut first = registration_tests::ready(&env, &arenas[0]);
    let mut second = registration_tests::ready(&env, &arenas[1]);
    let mut narrow = attached("scripted:fills-512", 9, &mut first);
    let mut wide = attached("scripted:fills-4096", 12, &mut second);
    let by_turns = [
        filled(&mut narrow, 512),
        filled(&mut wide, 4096),
        filled(&mut narrow, 1536),
        filled(&mut wide, 8192),
        filled(&mut narrow, 512),
    ];
    assert_eq!(
        by_turns,
        [[512], [4096], [1536], [8192], [512]].map(Vec::from),
        "each read fills the bytes its own driver asked for"
    );
    stop(narrow, first);
    let mut third = registration_tests::ready(&env, &arenas[2]);
    let mut later = attached("scripted:fills-512-later", 9, &mut third);
    SCRIPT.with_borrow_mut(|script| script.medium = true);
    let behind = [
        filled(&mut later, 1024),
        filled(&mut wide, 4096),
        filled(&mut later, 512),
    ];
    assert_eq!(
        behind,
        [[1024], [4096], [512]].map(Vec::from),
        "a driver attached behind a detach fills its own sectors from the modeled medium"
    );
    stop(wide, second);
    stop(later, third);
}

#[test]
fn the_soak_s_attach_connects_each_nvme_and_st1_row_that_attach_refuses_and_refuses_each_direct_hdd_row_ahead_of_the_device_lock()
 {
    use crate::failover::admission::AdmissionError;
    let unattached = SpdkAttachError::Authority(AdmissionError::Unattached);
    let connect = [Call::ConnectOptions, Call::Connect];
    let mut wrong = Vec::new();
    let cases = local_cases();
    let each = |case| [(case, false), (case, true)];
    let entries = cases.iter().enumerate().flat_map(each);
    for (entry, ((index, case), soak)) in entries.enumerate() {
        let recorded = &case.recorded;
        let bdf = format!("0000:ad:0{index}.{}", entry % 2);
        let setup = recorded_setup(recorded, &bdf);
        let authority = std::fs::read(setup.state.join("authority")).unwrap();
        let host = setup.host().clone();
        let mapped = setup.lock.mappings().unwrap().nvme.unwrap();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        SCRIPT.take();
        script_recorded(&bdf, recorded, super::super::identify_fixture::SECTORS);
        assert!(attached().remove(&bdf));
        let ruled = recorded.kind == DeviceKind::Nvme || recorded.pci == RECORDED[3].pci;
        let connects = soak && ruled;
        let held_lock = (!connects).then(|| super::connect_tests::held_device_lock(&setup, &bdf));
        let placement = crate::bind::authority_tests::Placement;
        let ended = if soak {
            let admitted = (None, &mapped, None);
            SpdkDisk::<Scripted>::attach_mapped(
                &host,
                &setup.lock,
                &placement,
                &mut registration,
                CONFIG,
                admitted,
            )
        } else {
            let limits =
                crate::storage::ReservationLimits::new(case.registrants, 2, 10, 10).unwrap();
            SpdkDisk::<Scripted>::attach(
                &host,
                &setup.lock,
                &placement,
                &mut registration,
                CONFIG,
                limits,
            )
        };
        drop(held_lock);
        let order = calls();
        let (as_stated, refusal) = match ended {
            Ok(disk) if connects => {
                let record = disk.acceptance();
                let judged = record.kind() == recorded.kind
                    && record.accepted()
                    && record.verdicts() == case.verdicts;
                let connected = order == [&connect[..], &ATTACHED_UNIDENTIFIED].concat();
                let unidentified = SCRIPT.with_borrow(|script| {
                    let extended = script.connected.as_ref().map(|(extended, _)| *extended);
                    (script.connected_host_id, extended) == (Some([0; 8]), Some([0; 16]))
                });
                stop(disk, registration);
                (judged && connected && unidentified, None)
            }
            Err(refusal) if !connects => (refusal == unattached && order.is_empty(), Some(refusal)),
            other => (false, other.err()),
        };
        if !as_stated
            || attached().contains(&bdf)
            || std::fs::read(setup.state.join("authority")).unwrap() != authority
        {
            let entry = if soak { "attach_mapped" } else { "attach" };
            wrong.push(format!(
                "{} {entry} {bdf}: {refusal:?} {order:?}",
                case.name
            ));
        }
    }
    assert_eq!(
        wrong,
        Vec::<String>::new(),
        "a soak attach that asks `serves_kind` alone refuses nvme and the st1 row, and one that follows the reach alone connects a direct hdd row"
    );
}

#[test]
fn the_soak_s_attach_of_an_nvme_or_st1_row_with_no_local_record_ends_ahead_of_the_connect_and_writes_none()
 {
    use crate::failover::admission::AdmissionError;
    let rows = [
        (
            "0000:ae:02.5",
            &RECORDED[1],
            DeviceKind::Nvme,
            (0x1d0f, 0xcd01),
        ),
        (
            "0000:ae:02.6",
            &RECORDED[3],
            DeviceKind::Hdd,
            (0x1d0f, 0x8061),
        ),
    ];
    for (bdf, recorded, kind, pci) in rows {
        assert_eq!(
            (recorded.kind, recorded.pci),
            (kind, pci),
            "premise: the nvme row and the st1 row"
        );
        let setup = recorded_setup(recorded, bdf);
        let authority = setup.state.join("authority");
        std::fs::remove_file(&authority).unwrap();
        let mapped = setup.lock.mappings().unwrap().nvme.unwrap();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        SCRIPT.take();
        script_recorded(bdf, recorded, super::super::identify_fixture::SECTORS);
        assert!(attached().remove(bdf));
        let held_lock = super::connect_tests::held_device_lock(&setup, bdf);
        let ended = SpdkDisk::<Scripted>::attach_mapped(
            setup.host(),
            &setup.lock,
            &crate::bind::authority_tests::Placement,
            &mut registration,
            CONFIG,
            (None, &mapped, None),
        );
        drop(held_lock);
        assert_eq!(
            (ended.err(), calls()),
            (
                Some(SpdkAttachError::Authority(AdmissionError::Record)),
                vec![]
            ),
            "{kind:?} on {bdf}: a soak attach that looks for no local record, or looks for it behind the device lock, ends at the lock the case holds"
        );
        assert!(
            !authority.exists(),
            "{kind:?} on {bdf}: the attach writes no local record"
        );
    }
}

#[test]
fn a_record_without_a_table_row_or_against_the_volume_id_serial_rule_is_refused_before_any_native_call()
 {
    let (ebs, nvme, hdd) = (RECORDED[0], RECORDED[1], RECORDED[3]);
    let vfio = crate::bind::VFIO;
    let cases = [
        (
            "nvme-8061",
            Recorded {
                pci: ebs.pci,
                ..nvme
            },
            IdentityPart::Row,
            vfio,
        ),
        (
            "nvme-8061-bound-to-nvme",
            Recorded {
                pci: ebs.pci,
                ..nvme
            },
            IdentityPart::Row,
            "nvme",
        ),
        (
            "an ebs record whose nvme.pci is in no row of ebs",
            Recorded {
                pci: nvme.pci,
                ..ebs
            },
            IdentityPart::Row,
            vfio,
        ),
        (
            "an ebs record whose nvme.pci differs from its row in the vendor alone",
            Recorded {
                pci: (0x144d, ebs.pci.1),
                ..ebs
            },
            IdentityPart::Row,
            vfio,
        ),
        (
            "an nvme record whose nvme.pci differs from its row in the vendor alone",
            Recorded {
                pci: (0x144d, nvme.pci.1),
                ..nvme
            },
            IdentityPart::Row,
            vfio,
        ),
        (
            "an nvme record whose nvme.pci differs from its row in the device alone",
            Recorded {
                pci: (nvme.pci.0, 0xcd00),
                ..nvme
            },
            IdentityPart::Row,
            vfio,
        ),
        (
            "ebs-cd02",
            Recorded {
                pci: (0x1d0f, 0xcd02),
                ..ebs
            },
            IdentityPart::Row,
            vfio,
        ),
        (
            "ebs-stated",
            Recorded {
                serial: NVME_CD01.serial,
                ..ebs
            },
            IdentityPart::SerialRule,
            vfio,
        ),
        (
            "an ebs record whose nvme.serial is not the vol form of its nvme.volume",
            Recorded {
                serial: "vol0fedcba9876543210",
                ..ebs
            },
            IdentityPart::SerialRule,
            vfio,
        ),
        (
            "hdd-other-volume",
            Recorded {
                serial: "vol0fedcba9876543210",
                ..hdd
            },
            IdentityPart::SerialRule,
            "nvme",
        ),
        ("absent", ebs, IdentityPart::Record, vfio),
    ];
    let mut wrong = Vec::new();
    for (index, (name, recorded, part, driver)) in cases.into_iter().enumerate() {
        let bdf = format!("0000:ab:0{}.{}", index / 8 + 4, index % 8);
        let setup = recorded_setup(&recorded, &bdf);
        if driver != vfio {
            std::fs::remove_file(setup.host().pci(&bdf).join("driver")).unwrap();
            bind_driver(setup.host(), &bdf, driver);
        }
        if part == IdentityPart::Record {
            let mut mappings = setup.lock.mappings().unwrap();
            mappings.nvme = None;
            mappings.eni = Some(crate::bind::mappings_tests::eni(1));
            mappings.write(&setup.state.join("mappings")).unwrap();
        }
        let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
        let held = DeviceLock::acquire(&locks, &bdf).unwrap();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        SCRIPT.take();
        let refused = SpdkDisk::<Scripted>::attach_without_authority(
            setup.host(),
            &setup.lock,
            &mut registration,
            CONFIG,
            own(),
            crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        );
        drop(held);
        let error = refused.err();
        if error != Some(SpdkAttachError::Identity(part))
            || !calls().is_empty()
            || attached().contains(&bdf)
            || device_acquired_once_free(&locks, &bdf).is_err()
        {
            wrong.push(format!("{name}: {error:?} {:?}", calls()));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    let stated = |serial: &str| {
        recorded_identity(&NvmeBinding {
            serial: serial.to_owned(),
            ..nvme.binding("0000:ab:06.0", 1 << 30)
        })
        .map(|identity| identity.serial)
    };
    assert_eq!(
        stated("vol0123456789abcdef0"),
        Ok("vol0123456789abcdef0".to_owned()),
        "a 20-byte stated serial of the vol form is a serial an operator may state"
    );
    assert_eq!(
        stated("vol0123456789abcdef01"),
        Err(IdentityPart::SerialRule),
        "a 21-byte stated serial breaks the stated row's rule"
    );
}

pub(super) fn stop(mut disk: SpdkDisk<'_, Scripted>, registration: ArenaRegistration<'_>) {
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    let mut registration = registration;
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    assert!(
        disk.detach(&registration_tests::undone(registration))
            .is_ok()
    );
}

const ACCEPTED: [SupplyVerdict; 4] = [
    SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache),
    SupplyVerdict::Accepted(Mechanism::IdentifyAtomicUnit),
    SupplyVerdict::Accepted(Mechanism::NvmeReservations),
    SupplyVerdict::Accepted(Mechanism::ControlPlaneListing),
];

#[test]
fn an_ebs_attach_over_the_ebs_fixture_accepts_every_supply_in_the_baseline_call_order() {
    let bdf = "scripted:ebs-fixture";
    let ebs = RECORDED[0];
    SCRIPT.take();
    script_recorded(bdf, &ebs, 1 << 21);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = configure_binding(
        &ebs.binding(bdf, 1 << 30),
        &mut registration,
        CONFIG,
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .unwrap();
    let order = calls();
    let record = disk.acceptance().clone();
    assert_eq!(record.kind(), DeviceKind::Ebs);
    assert_eq!(
        *record.identity(),
        AcceptedIdentity {
            address: bdf.to_owned(),
            serial: SERIAL.to_owned(),
            model: "Amazon Elastic Block Store".to_owned(),
            pci: (0x1d0f, 0x8061),
            nsid: 1,
            sector_size: 512,
            capacity: 1 << 30,
        }
    );
    assert!(
        holds(
            &record,
            readings(&ebs, Some((32, UnitSource::Both)), true),
            ACCEPTED
        ),
        "{record:?}"
    );
    assert_eq!(
        order,
        EBS_ATTACH[2..],
        "the baseline's native call order of an ebs attach"
    );
    stop(disk, registration);
}

#[test]
fn an_owner_alone_on_an_nvme_drive_spreads_its_commands_over_both_pairs_from_the_first() {
    use super::disk_tests::Kind::{Read, Write};
    use super::pairs_tests::{pick, submit_at};
    let bdf = "scripted:nvme-alone";
    SCRIPT.take();
    script_recorded(bdf, &RECORDED[1], 1 << 21);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let config = SpdkConfig {
        queue_depth: 8,
        queue_pairs: 2,
        ..CONFIG
    };
    let mut disk = configure_binding(
        &RECORDED[1].binding(bdf, 1 << 30),
        &mut registration,
        config,
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .unwrap();
    let mut pages = vec![0u8; 8 * 4096];
    let len = u32::try_from(pages.len()).unwrap();
    disk.mark_verified(DmaRange::new(NonNull::from(&mut pages[..]).cast(), 0, len));
    let pairs = SCRIPT.with_borrow(|script| script.live_pairs.clone());
    let sent: Vec<usize> = (0..8)
        .map(|token| {
            let (kind, lane) = match token % 4 {
                0 | 1 => (Read, None),
                _ => (Write, Some((token as u32, 1))),
            };
            disk.write_lane(lane);
            let taken = submit_at(&mut disk, kind, (token, 2 * token), &mut pages);
            assert_eq!(taken, Ok(()));
            SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 2]));
            assert!(pick(&mut disk, 4).is_empty());
            let sent = SCRIPT.with_borrow(|script| script.submits.last().unwrap().qpair);
            pairs.iter().position(|&pair| pair == sent).unwrap()
        })
        .collect();
    assert_eq!(
        sent,
        [0, 1, 0, 1, 0, 1, 0, 1],
        "two reads and the first writes of two fills by turns, each beside those that are out"
    );
    SCRIPT.with_borrow_mut(|script| script.finished.clear());
    assert_eq!(pick(&mut disk, 8).len(), 8);
    stop(disk, registration);
}

#[test]
fn an_ebs_write_cache_refuses_s1_and_s2_as_derive_and_leaves_the_driver_attached() {
    let bdf = "scripted:ebs-write-cache";
    let cached = Recorded {
        fields: Fields {
            vwc: 1,
            ..RESERVING_EBS
        },
        ..RECORDED[0]
    };
    SCRIPT.take();
    script_recorded(bdf, &cached, 1 << 21);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = configure_binding(
        &cached.binding(bdf, 1 << 30),
        &mut registration,
        CONFIG,
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .unwrap();
    let derive = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    )));
    let record = disk.acceptance().clone();
    assert!(
        holds(
            &record,
            readings(&cached, None, true),
            [derive, derive, ACCEPTED[2], ACCEPTED[3]]
        ),
        "{record:?}"
    );
    assert!(calls().contains(&Call::AllocQpair), "the driver attached");
    assert!(attached().contains(bdf));
    stop(disk, registration);
}

/// Setting `fr[0]` to `0x7f` preserves the identity match and makes decoding return `IdentifyMalformed::Text`.
#[test]
fn an_undecodable_snapshot_reads_undecodable_in_the_record_of_each_kind_s_attach() {
    use super::super::IdentifyMalformed;
    let mut wrong = Vec::new();
    for (case, malformed) in [IdentifyMalformed::Text, IdentifyMalformed::SectorSize(8)]
        .into_iter()
        .enumerate()
    {
        let derive = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
            ProfileRefusal::Malformed(malformed),
        )));
        let undecodable = |record: &DeviceAcceptance, verdicts: [SupplyVerdict; 4]| {
            *record.durable().reading() == Observation::Undecodable(malformed)
                && *record.atomic().reading() == Observation::Undecodable(malformed)
                && *record.ownership().reading() == Observation::Undecodable(malformed)
                && matches!(record.loss().reading(), LossReading::LabelAtOpen { .. })
                    == (verdicts[3] == LABEL_AT_OPEN)
                && record.verdicts() == verdicts
        };
        for (index, recorded) in RECORDED.iter().enumerate() {
            let bdf = format!("scripted:undecodable-{case}-{index}");
            SCRIPT.take();
            match malformed {
                IdentifyMalformed::Text => {
                    script_recorded(&bdf, recorded, 1 << 21);
                    SCRIPT
                        .with_borrow_mut(|script| script.controller.as_mut().unwrap().fr[0] = 0x7f);
                }
                _ => {
                    let live = Recorded {
                        fields: Fields {
                            lbads: 8,
                            ..recorded.fields
                        },
                        ..*recorded
                    };
                    script_recorded(&bdf, &live, 1 << 21);
                    SCRIPT.with_borrow_mut(|script| {
                        let facts = script.facts.as_mut().unwrap();
                        facts.sector_size = 512;
                        facts.sectors = 1 << 21;
                    });
                }
            }
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &arena);
            let outcome = configure_binding(
                &recorded.binding(&bdf, 1 << 30),
                &mut registration,
                CONFIG,
                crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
            );
            let order = calls();
            match (recorded.kind, outcome) {
                (DeviceKind::Ebs, Ok(disk)) => {
                    let accepted = [derive, derive, ACCEPTED[2], ACCEPTED[3]];
                    if !undecodable(disk.acceptance(), accepted)
                        || !order.contains(&Call::AllocQpair)
                    {
                        wrong.push(format!(
                            "{malformed:?} ebs: {:?} {order:?}",
                            disk.acceptance()
                        ));
                    }
                    stop(disk, registration);
                }
                (kind @ (DeviceKind::Nvme | DeviceKind::Hdd), Ok(disk)) if labelled(recorded) => {
                    let judged = [derive, derive, SINGLE_REACH, LABEL_AT_OPEN];
                    if !undecodable(disk.acceptance(), judged)
                        || disk.acceptance().accepted()
                        || order != ATTACHED_UNIDENTIFIED
                    {
                        wrong.push(format!(
                            "{malformed:?} {kind}: {:?} {order:?}",
                            disk.acceptance()
                        ));
                    }
                    stop(disk, registration);
                }
                (DeviceKind::Hdd, Err(SpdkAttachError::Unsupplied(record)))
                    if undecodable(&record, [derive, derive, SINGLE_REACH, NO_MECHANISM])
                        && order == EARLY_DETACH
                        && !attached().contains(&bdf) => {}
                (kind, other) => {
                    wrong.push(format!("{malformed:?} {kind}: {:?} {order:?}", other.err()))
                }
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn an_ebs_command_below_the_atomic_unit_refuses_s2_alone_as_the_volume_s_profile_does() {
    let bdf = "scripted:ebs-short-command";
    let ebs = RECORDED[0];
    SCRIPT.take();
    script_recorded(bdf, &ebs, 1 << 21);
    SCRIPT.with_borrow_mut(|script| {
        script.facts = Some(NamespaceFacts {
            max_transfer: 8704,
            ..script.facts.unwrap()
        });
    });
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = configure_binding(
        &ebs.binding(bdf, 1 << 30),
        &mut registration,
        CONFIG,
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .unwrap();
    let refusal = DeriveRefusal::Atomics(AtomicsRefusal::UnitExceedsCommand {
        unit_bytes: 32 * 512,
        command: 8192,
    });
    assert_eq!(
        disk.acceptance().verdicts(),
        [
            ACCEPTED[0],
            SupplyVerdict::Refused(SupplyRefusal::Derive(refusal)),
            ACCEPTED[2],
            ACCEPTED[3],
        ]
    );
    assert_eq!(
        PersistenceProfile::derive(disk.attach_facts().unwrap()).err(),
        Some(refusal),
        "the record and the volume derive over the same facts"
    );
    stop(disk, registration);
}

#[test]
fn a_refusal_ahead_of_the_record_keeps_its_error_and_s3_checks_only_read_on_nvme_and_hdd() {
    let fits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let over = crate::storage::ReservationLimits::new(2, 8, 10, 10).unwrap();
    type Adjust = fn(&mut super::disk_tests::Script);
    let cases: [(
        &str,
        u64,
        Adjust,
        crate::storage::ReservationLimits,
        Option<SpdkAttachError>,
    ); 6] = [
        (
            "capture",
            1 << 21,
            |script| script.namespace_data = None,
            fits,
            Some(SpdkAttachError::Capture),
        ),
        (
            "limits",
            1 << 21,
            |script| {
                script.facts = Some(NamespaceFacts {
                    active: false,
                    ..facts()
                });
            },
            fits,
            Some(SpdkAttachError::Limits(LimitsError::Inactive)),
        ),
        (
            "boundary",
            1 << 21,
            |script| script.facts.as_mut().unwrap().boundary = 256,
            fits,
            Some(SpdkAttachError::Limits(LimitsError::Boundary(256))),
        ),
        (
            "geometry",
            1 << 21,
            |script| {
                script.facts = Some(NamespaceFacts {
                    sector_size: 4096,
                    sectors: 1 << 18,
                    ..facts()
                });
            },
            fits,
            Some(SpdkAttachError::Geometry),
        ),
        (
            "capacity",
            1 << 20,
            |_| {},
            fits,
            Some(SpdkAttachError::Geometry),
        ),
        ("share", 1 << 21, |_| {}, over, None),
    ];
    let mut wrong = Vec::new();
    for (index, recorded) in RECORDED.iter().enumerate() {
        for (name, sectors, adjust, limits, error) in cases.clone() {
            let bdf = format!("scripted:ahead-{index}-{name}");
            SCRIPT.take();
            script_recorded(&bdf, recorded, sectors);
            SCRIPT.with_borrow_mut(adjust);
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &arena);
            let outcome = configure_binding(
                &recorded.binding(&bdf, 1 << 30),
                &mut registration,
                CONFIG,
                limits,
            );
            let order = calls();
            let refused = match outcome {
                Ok(disk) => {
                    let judged = labelled(recorded)
                        && name == "share"
                        && order == ATTACHED_UNIDENTIFIED
                        && holds(
                            disk.acceptance(),
                            readings(recorded, recorded.unit, false),
                            local_verdicts(recorded),
                        );
                    stop(disk, registration);
                    if !judged || attached().contains(&bdf) {
                        wrong.push(format!("{} {name}: attached {order:?}", recorded.kind));
                    }
                    continue;
                }
                Err(refused) => Some(refused),
            };
            let error = match (recorded.kind, error) {
                (DeviceKind::Ebs, None) => Some(SpdkAttachError::ReservationLimits),
                (_, error) => error,
            };
            let expected = match &refused {
                Some(SpdkAttachError::Unsupplied(record)) => {
                    error.is_none()
                        && recorded.kind == DeviceKind::Hdd
                        && holds(
                            record,
                            readings(recorded, recorded.unit, false),
                            local_verdicts(recorded),
                        )
                }
                other => *other == error,
            };
            let calls = match name {
                "capture" => &[&EARLY_DETACH[..5], &ROLLBACK].concat(),
                _ => &EARLY_DETACH[..],
            };
            if !expected || order != calls || attached().contains(&bdf) {
                wrong.push(format!("{} {name}: {refused:?} {order:?}", recorded.kind));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}
#[test]
fn attach_refuses_a_held_device_lock_before_connecting() {
    let setup = crate::bind::authority_tests::Setup::new();
    let bdf = "0000:ab:1f.1";
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().bdf = bdf.into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let host = setup.host().clone();
    bind_driver(&host, bdf, crate::bind::VFIO);
    let held = DeviceLock::acquire(&host.under_root(Path::new(DEVICE_LOCKS)), bdf).unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SCRIPT.take();
    let refused = SpdkDisk::<Scripted>::attach_without_authority(
        &host,
        &setup.lock,
        &mut registration,
        CONFIG,
        own(),
        crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap(),
    );
    let Err(error) = refused else {
        panic!("a held device lock refuses the attach");
    };
    assert_eq!(
        error,
        SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)
    );
    assert_eq!(
        crate::failover::restart::Driver::of_attach(&error),
        Some(crate::failover::restart::Driver::LiveQueues),
        "a held device lock is the restart's live-queue refusal"
    );
    assert!(!attached().contains(bdf));
    assert!(calls().is_empty(), "no native call");
    drop(held);
}

#[test]
fn attach_refuses_a_device_lock_directory_open_to_its_group_before_connecting() {
    use std::os::unix::fs::PermissionsExt;
    let setup = crate::bind::authority_tests::Setup::new();
    let bdf = "0000:ae:02.3";
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().bdf = bdf.into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let host = setup.host().clone();
    bind_driver(&host, bdf, crate::bind::VFIO);
    let locks = host.under_root(Path::new(DEVICE_LOCKS));
    std::fs::create_dir_all(&locks).unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut attach = |mode: u32| {
        std::fs::set_permissions(&locks, std::fs::Permissions::from_mode(mode)).unwrap();
        SCRIPT.take();
        let error = SpdkDisk::<Scripted>::attach_without_authority(
            &host,
            &setup.lock,
            &mut registration,
            CONFIG,
            own(),
            crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap(),
        )
        .err();
        let entries = std::fs::read_dir(&locks).and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<std::io::Result<Vec<_>>>()
        });
        (
            error,
            calls(),
            attached().contains(bdf),
            entries.map_err(|error| error.kind()),
        )
    };
    let open_to_group = attach(0o710);
    let private = attach(0o700);
    assert_eq!(
        open_to_group,
        (
            Some(SpdkAttachError::DeviceLock(
                std::io::ErrorKind::PermissionDenied
            )),
            Vec::new(),
            false,
            Ok(Vec::new())
        )
    );
    assert_eq!(
        private,
        (
            Some(SpdkAttachError::Connect),
            vec![Call::ConnectOptions, Call::Connect],
            false,
            Ok(vec![format!("{bdf}.lock").into()])
        ),
        "with the group bit cleared the same attach takes the lock and reaches its connect"
    );
}

#[test]
fn an_inspection_connects_with_both_host_identifier_fields_zero_and_confirms_none() {
    use crate::storage::Provenance;
    for (function, readback) in [*b"persisted-exhid!", [0; 16]].into_iter().enumerate() {
        SCRIPT.take();
        let bdf = format!("0000:ab:15.{function}");
        let setup = recorded_attach(0, Live::Recorded, &bdf);
        SCRIPT.with_borrow_mut(|script| script.feature_host_id = readback);
        let mappings = setup.lock.mappings().unwrap();
        let provenance = Provenance {
            instance: &mappings.instance,
            boot: &mappings.boot,
        };
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let inspected = SpdkDisk::<Scripted>::inspect(
            setup.host(),
            &setup.lock,
            &mut registration,
            CONFIG,
            provenance,
            mappings.nvme.as_ref().unwrap(),
            crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        )
        .unwrap_or_else(|error| panic!("{readback:?}: {error}"));
        let connected = SCRIPT.with_borrow(|script| {
            let extended = script.connected.as_ref().map(|(extended, _)| *extended);
            (script.connected_host_id, extended)
        });
        assert_eq!(connected, (Some([0; 8]), Some([0; 16])), "{readback:?}");
        assert!(
            calls().contains(&Call::AllocQpair) && !calls().contains(&Call::GetFeature),
            "{readback:?}: {:?}",
            calls()
        );
        assert!(inspected.acceptance().accepted(), "{readback:?}");
        stop(inspected.into_disk(), registration);
    }
}

#[test]
fn an_inspection_s_driver_refuses_a_reservation_command_before_the_native_layer() {
    use super::super::disk::{CommandToken, DmaRange, RefusalReason};
    use crate::storage::{PoolKind, Provenance, ReservationCommand};
    SCRIPT.take();
    let bdf = "0000:ab:15.2";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    let mappings = setup.lock.mappings().unwrap();
    let provenance = Provenance {
        instance: &mappings.instance,
        boot: &mappings.boot,
    };
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = SpdkDisk::<Scripted>::inspect(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        provenance,
        mappings.nvme.as_ref().unwrap(),
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .unwrap()
    .into_disk();
    let attached = calls();
    assert_eq!(
        disk.enable_reservations(&registration)
            .map_err(|refusal| refusal.reason),
        Err(RefusalReason::NotVerified)
    );
    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(buffer.range(4096).unwrap());
    let register = ReservationCommand::Register { new: own().key };
    register.encode(&mut buffer.bytes_mut()[..16]);
    let memory = DmaRange::new(buffer.range(4096).unwrap().addr(), buffer.offset(), 16);
    // SAFETY: `buffer` backs `memory` throughout the call, and the inspection driver refuses `register` before native submission.
    let refused = unsafe { disk.submit_reservation(CommandToken::from_raw(1), register, memory) };
    assert_eq!(
        refused.map_err(|refusal| refusal.reason),
        Err(RefusalReason::NotVerified)
    );
    assert_eq!(calls(), attached, "no command reached the native layer");
    assert_eq!(
        disk.check_reservation_report(&[0; 64]),
        Err(crate::storage::ReportError::Unchecked)
    );
    stop(disk, registration);
}

/// A matching checked read reaches `control`, and a read that differs in instance, boot or binding reaches the
/// binding refusal with no native call and no lock entry. With `locked`, the test holds the device's lock across the
/// control and a second round of the differing reads.
fn checked_reads_refuse_ahead_of(bdf: &str, driver: &str, locked: bool, control: SpdkAttachError) {
    use crate::failover::admission::AdmissionError;
    use crate::storage::Provenance;
    let setup = crate::bind::authority_tests::Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().bdf = bdf.into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let host = setup.host().clone();
    bind_driver(&host, bdf, driver);
    let locks = host.under_root(Path::new(DEVICE_LOCKS));
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let mut inspected = |instance: &str, boot: &str, nvme: &NvmeBinding| {
        SCRIPT.take();
        let provenance = Provenance { instance, boot };
        let refused = SpdkDisk::<Scripted>::inspect(
            &host,
            &setup.lock,
            &mut registration,
            CONFIG,
            provenance,
            nvme,
            limits,
        );
        (refused.err(), calls(), attached().contains(bdf))
    };
    let (instance, boot) = (mappings.instance.as_str(), mappings.boot.as_str());
    let nvme = mappings.nvme.as_ref().unwrap();
    let renamed = NvmeBinding {
        volume: "vol-0fedcba9876543210".into(),
        ..nvme.clone()
    };
    let differing = [
        ("instance", "i-0fedcba9876543210", boot, nvme),
        (
            "boot",
            instance,
            "6f2a9a1c-0000-4000-8000-000000000002",
            nvme,
        ),
        ("binding", instance, boot, &renamed),
    ];
    let mut held = None;
    for round in ["unlocked", "locked"] {
        if round == "locked" {
            held = locked.then(|| DeviceLock::acquire(&locks, bdf).unwrap());
            assert_eq!(
                inspected(instance, boot, nvme),
                (Some(control.clone()), vec![], false),
                "the checked read reaches its control"
            );
            if !locked {
                break;
            }
        }
        for (name, instance, boot, nvme) in differing {
            assert_eq!(
                inspected(instance, boot, nvme),
                (
                    Some(SpdkAttachError::Authority(AdmissionError::Binding)),
                    vec![],
                    false
                ),
                "{name}, {round}"
            );
            if round == "unlocked" {
                assert!(!locks.join(format!("{bdf}.lock")).exists(), "{name}");
            }
        }
    }
    drop(held);
}

#[test]
fn an_inspection_refuses_a_file_that_differs_from_its_checked_read_before_the_driver_check() {
    checked_reads_refuse_ahead_of(
        "0000:ab:1f.6",
        "nvme",
        false,
        SpdkAttachError::KernelBinding,
    );
}

#[test]
fn an_inspection_refuses_a_file_that_differs_from_its_checked_read_before_the_device_lock() {
    let control = SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock);
    checked_reads_refuse_ahead_of("0000:ab:1f.7", crate::bind::VFIO, true, control);
}

#[test]
fn an_inspection_of_an_attached_address_refuses_behind_its_free_device_lock_with_no_native_call() {
    use crate::storage::Provenance;
    let setup = crate::bind::authority_tests::Setup::new();
    let bdf = "0000:ab:1e.6";
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().bdf = bdf.into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let host = setup.host().clone();
    bind_driver(&host, bdf, crate::bind::VFIO);
    let locks = host.under_root(Path::new(DEVICE_LOCKS));
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let provenance = Provenance {
        instance: mappings.instance.as_str(),
        boot: mappings.boot.as_str(),
    };
    let nvme = mappings.nvme.as_ref().unwrap();
    hold_address(bdf);
    SCRIPT.take();
    let refused = SpdkDisk::<Scripted>::inspect(
        &host,
        &setup.lock,
        &mut registration,
        CONFIG,
        provenance,
        nvme,
        limits,
    );
    let order = calls();
    let kept = attached().remove(bdf);
    assert_eq!(
        (refused.err(), order, kept),
        (Some(SpdkAttachError::AlreadyAttached), vec![], true)
    );
    drop(
        device_acquired_once_free(&locks, bdf)
            .expect("the refused connect released the device lock"),
    );
}

#[test]
fn attach_restart_refuses_an_attached_address_and_a_record_of_another_volume_before_connecting() {
    use crate::failover::record::{Binding, LocalRecord};
    let setup = crate::bind::authority_tests::Setup::new();
    let bdf = "0000:ab:1f.4";
    take_address(bdf);
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().bdf = bdf.into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let host = setup.host().clone();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let limits = crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap();
    let sample = crate::failover::assignment_tests::record();
    let rebound = |binding: Binding| {
        let pair = sample.pair();
        LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes())).unwrap()
    };
    for (name, record) in [
        (
            "another volume",
            rebound(Binding {
                volume: "vol-0fffffffffffffff0".into(),
                ..sample.binding().clone()
            }),
        ),
        (
            "another instance",
            rebound(Binding {
                instance: "i-0fffffffffffffff0".into(),
                ..sample.binding().clone()
            }),
        ),
    ] {
        SCRIPT.take();
        let refused = SpdkDisk::<Scripted>::attach_restart(
            &host,
            &setup.lock,
            &mut registration,
            CONFIG,
            record,
            limits,
        );
        assert!(calls().is_empty(), "{name}: no native call");
        assert!(
            matches!(
                refused,
                Err(SpdkAttachError::Authority(
                    crate::failover::admission::AdmissionError::Binding
                ))
            ),
            "{name}"
        );
    }
    hold_address(bdf);
    SCRIPT.take();
    let refused = SpdkDisk::<Scripted>::attach_restart(
        &host,
        &setup.lock,
        &mut registration,
        CONFIG,
        sample.clone(),
        limits,
    );
    assert!(attached().remove(bdf));
    assert!(matches!(refused, Err(SpdkAttachError::AlreadyAttached)));
    assert!(calls().is_empty(), "no native call");
}

#[test]
fn attach_restart_refuses_a_recorded_sector_size_of_zero_before_the_device_claim_and_the_connect() {
    let bdf = "0000:ab:1e.5";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().sector_size = 0;
    mappings.write(&setup.state.join("mappings")).unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let before = calls().len();
    let refused = SpdkDisk::<Scripted>::attach_restart(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        crate::failover::assignment_tests::record(),
        crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap(),
    )
    .map(drop);
    assert_eq!(
        calls()[before..].to_vec(),
        Vec::<Call>::new(),
        "no native call"
    );
    assert_eq!(refused, Err(SpdkAttachError::Geometry));
    assert!(
        !super::connect_tests::lock_entry_stands(&setup, bdf),
        "no device claim was taken"
    );
    assert!(
        !attached().contains(bdf),
        "the address is not in the attached set"
    );
}

#[test]
fn attach_refuses_a_kernel_bound_controller_before_locking_or_connecting() {
    for (bdf, driver) in [("0000:ab:1f.2", Some("nvme")), ("0000:ab:1f.3", None)] {
        take_address(bdf);
        let setup = crate::bind::authority_tests::Setup::new();
        std::fs::remove_file(setup.state.join("assignment")).unwrap();
        std::fs::remove_file(setup.state.join("host.key")).unwrap();
        let mut mappings = setup.lock.mappings().unwrap();
        mappings.nvme.as_mut().unwrap().bdf = bdf.into();
        mappings.write(&setup.state.join("mappings")).unwrap();
        let host = setup.host().clone();
        std::fs::create_dir_all(host.pci(bdf)).unwrap();
        if let Some(driver) = driver {
            bind_driver(&host, bdf, driver);
        }
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        SCRIPT.take();
        let refused = SpdkDisk::<Scripted>::attach_restart(
            &host,
            &setup.lock,
            &mut registration,
            CONFIG,
            crate::failover::assignment_tests::record(),
            crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap(),
        );
        let Err(error) = refused else {
            panic!("{driver:?}: the binding refuses the attach");
        };
        assert_eq!(error, SpdkAttachError::KernelBinding, "{driver:?}");
        assert_eq!(
            crate::failover::restart::Driver::of_attach(&error),
            Some(crate::failover::restart::Driver::KernelBinding)
        );
        assert!(!attached().contains(bdf));
        assert!(calls().is_empty(), "{driver:?}: no native call");
        drop(DeviceLock::acquire(&host.under_root(Path::new(DEVICE_LOCKS)), bdf).unwrap());
    }
    use crate::failover::restart::Driver;
    for (error, driver) in [
        (SpdkAttachError::AlreadyAttached, Some(Driver::LiveQueues)),
        (SpdkAttachError::Stale, Some(Driver::StaleRecord)),
        (SpdkAttachError::Mappings, None),
        (
            SpdkAttachError::Authority(crate::failover::admission::AdmissionError::Binding),
            None,
        ),
        (SpdkAttachError::OtherController, None),
        (
            SpdkAttachError::DeviceLock(std::io::ErrorKind::PermissionDenied),
            None,
        ),
        (SpdkAttachError::Config, None),
        (
            SpdkAttachError::Identity(IdentityPart::Serial {
                read: Some("vol0fedcba9876543210".to_owned()),
            }),
            None,
        ),
        (
            SpdkAttachError::Unsupplied(Box::new(unsupplied_record())),
            None,
        ),
    ] {
        assert_eq!(Driver::of_attach(&error), driver, "{error:?}");
    }
}

/// What the teardown after an attach whose configure refused `refusal`
/// showed: whether the registration undid, how many finalizers the
/// environment's finish ran, and whether the address stayed marked attached.
/// `Capture` is scripted by a controller with no namespace data and
/// `ExtendedReportUnsupported` by one whose attributes lack the extended
/// reservation report. `detach` is the scripted result of the refused
/// attach's detach, 0 when `None`; a negative errno fails the detach, so the
/// controller stays attached. The attach detaches once and allocates no
/// qpair.
fn teardown_after_a_refused_attach(
    bdf: &str,
    refusal: SpdkAttachError,
    detach: Option<i32>,
) -> (bool, usize, bool) {
    script(bdf, SERIAL, 9);
    SCRIPT.with_borrow_mut(|script| {
        match refusal.clone() {
            SpdkAttachError::Capture => script.namespace_data = None,
            SpdkAttachError::ExtendedReportUnsupported => {
                script.controller.as_mut().unwrap().ctratt =
                    spdk_sys::spdk_nvme_cdata_ctratt { raw: 0 };
            }
            other => panic!("no script refuses {other:?}"),
        }
        script.detach.extend(detach);
    });
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    // The scripted call log runs on through every attach of the thread.
    let detaches = || calls().iter().filter(|call| **call == Call::Detach).count();
    let earlier = detaches();
    assert_eq!(configure(bdf, &mut registration).unwrap_err(), refusal);
    assert_eq!(detaches() - earlier, 1);
    assert!(!calls().contains(&Call::AllocQpair));
    let watchdog = Watchdog::arm(
        Duration::from_secs(60),
        Arc::new(registration_tests::Recorder::new()),
    )
    .unwrap();
    let undone = registration.unregister(&watchdog).is_ok();
    let mut finalized = 0;
    drop(env.finish_with(&watchdog, |_| finalized += 1));
    (undone, finalized, attached().contains(bdf))
}

/// A refused attach whose controller detached leaves no native user: the
/// registration undoes and the finish runs both finalizers, with the
/// script's default detach and with a scripted result of 0.
#[test]
fn the_environment_finishes_after_a_refused_attach_that_detached() {
    for (bdf, detach) in [
        ("scripted:refused-attach-detached", None),
        ("scripted:refused-attach-detach-zero", Some(0)),
    ] {
        assert_eq!(
            teardown_after_a_refused_attach(bdf, SpdkAttachError::Capture, detach),
            (true, 2, false),
            "{bdf}"
        );
    }
}

/// The environment's finalizers require that no DPDK memory user is live. A
/// refused attach whose detach SPDK refused leaves the controller attached
/// with no driver to stop it, so the registration it attached through never
/// undoes and the finish runs no finalizer.
#[test]
fn the_environment_runs_no_finalizer_under_a_controller_a_refused_attach_left() {
    assert_eq!(
        teardown_after_a_refused_attach(
            "scripted:refused-attach-kept",
            SpdkAttachError::Capture,
            Some(-libc::ENOMEM)
        ),
        (false, 0, true),
        "the registration undid or the finish finalized under the controller the refused attach left attached"
    );
}

/// The same pair for a refusal later in the configuration, with another
/// errno: a controller without the extended reservation report whose detach
/// returns `-EBUSY` keeps its address, and one whose detach returns 0 frees
/// it.
#[test]
fn an_extended_report_refusal_keeps_the_address_only_when_its_detach_fails() {
    let refusal = SpdkAttachError::ExtendedReportUnsupported;
    assert_eq!(
        teardown_after_a_refused_attach(
            "scripted:no-eds-detach-ebusy",
            refusal.clone(),
            Some(-libc::EBUSY)
        ),
        (false, 0, true)
    );
    assert_eq!(
        teardown_after_a_refused_attach("scripted:no-eds-detach-zero", refusal, Some(0)),
        (true, 2, false)
    );
}

/// The address a failed detach keeps is that controller's alone: a later
/// refused attach at another address that detaches frees its own address
/// and leaves the kept one marked attached.
#[test]
fn a_kept_address_stays_marked_through_a_later_refusal_that_detaches() {
    let (kept, other) = (
        "scripted:kept-across-a-later-refusal",
        "scripted:freed-after-a-kept-address",
    );
    assert_eq!(
        teardown_after_a_refused_attach(kept, SpdkAttachError::Capture, Some(-libc::EIO)),
        (false, 0, true)
    );
    assert_eq!(
        teardown_after_a_refused_attach(other, SpdkAttachError::Capture, Some(0)),
        (true, 2, false)
    );
    // Two statements: each read takes the address set's lock, and the first guard must be gone before the second.
    let kept_marked = attached().contains(kept);
    let other_marked = attached().contains(other);
    assert_eq!((kept_marked, other_marked), (true, false));
}

#[test]
fn the_s3_reading_holds_ctratt_bit_0_and_oncs_bit_5_apart_on_nvme() {
    let mut wrong = Vec::new();
    for (ctratt, reservations) in [(true, false), (false, true), (true, true), (false, false)] {
        let bdf = format!("scripted:s3-apart-{ctratt}-{reservations}");
        let live = Recorded {
            fields: Fields {
                ctratt: u32::from(ctratt),
                oncs: NVME_CD01.oncs | u16::from(reservations) << 5,
                ..NVME_CD01
            },
            ..RECORDED[1]
        };
        SCRIPT.take();
        script_recorded(&bdf, &live, 1 << 21);
        SCRIPT.with_borrow_mut(|script| {
            let controller = script.controller.as_mut().unwrap();
            controller.ctratt = spdk_sys::spdk_nvme_cdata_ctratt {
                raw: u32::from(ctratt) | 0b10,
            };
            let mut oncs = controller.oncs;
            oncs.set_compare(1);
            controller.oncs = oncs;
        });
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let outcome = configure_binding(
            &live.binding(&bdf, 1 << 30),
            &mut registration,
            CONFIG,
            crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        );
        let expected = OwnershipReading {
            extended_host_id: ctratt,
            reservations,
            share_fits: true,
            shared_namespace: false,
        };
        let order = calls();
        let (read, refused) = match outcome {
            Ok(disk) => {
                let read = *disk.acceptance().ownership().reading();
                stop(disk, registration);
                (read, None)
            }
            Err(refused) => (
                Observation::Undecodable(super::super::IdentifyMalformed::Text),
                Some(refused),
            ),
        };
        if read != Observation::Read(expected)
            || order != ATTACHED_UNIDENTIFIED
            || attached().contains(&bdf)
        {
            wrong.push(format!("{ctratt} {reservations}: {refused:?} {order:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// Both Identify pages are complete, but FLBAS selects format 1 when NLBAF permits only format 0.
#[test]
fn a_complete_identify_page_that_does_not_decode_reads_its_malformation_in_the_attach_record() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let malformed = super::super::IdentifyMalformed::LbaFormat { index: 1, last: 0 };
    let derive = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::Malformed(malformed),
    )));
    let script = |bdf: &str, recorded: &Recorded| {
        SCRIPT.take();
        script_recorded(bdf, recorded, 1 << 21);
        SCRIPT.with_borrow_mut(|script| {
            let namespace = script.namespace_data.as_mut().unwrap();
            let mut flbas = namespace.flbas;
            flbas.set_format(1);
            namespace.flbas = flbas;
        });
    };
    let undecodable = |record: &DeviceAcceptance| {
        *record.durable().reading() == Observation::Undecodable(malformed)
            && *record.atomic().reading() == Observation::Undecodable(malformed)
            && *record.ownership().reading() == Observation::Undecodable(malformed)
    };
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    for (index, recorded) in RECORDED.iter().enumerate().skip(1) {
        let bdf = format!("scripted:undecoded-page-{index}");
        script(&bdf, recorded);
        let at = format!("{} on {:04x?}", recorded.kind, recorded.pci);
        let (record, loss, order) = match formed(&recorded.binding(&bdf, 1 << 30), limits) {
            (Formed::Attached(record), order) if labelled(recorded) => {
                assert_eq!(order, ATTACHED_UNIDENTIFIED, "{at}");
                assert!(!record.accepted(), "{at}: {record}");
                (record, LABEL_AT_OPEN, order)
            }
            (Formed::Unsupplied(record), order) if recorded.kind == DeviceKind::Hdd => {
                assert_eq!(order, EARLY_DETACH, "{at}");
                (record, NO_MECHANISM, order)
            }
            (Formed::Attached(_) | Formed::Unsupplied(_), order) => panic!("{at}: {order:?}"),
            (Formed::Refused(refused), order) => panic!("{at}: {refused:?} {order:?}"),
        };
        assert!(undecodable(&record), "{record:?}");
        assert_eq!(
            matches!(record.loss().reading(), LossReading::LabelAtOpen { .. }),
            loss == LABEL_AT_OPEN,
            "{at}"
        );
        assert_eq!(
            record.verdicts(),
            [derive, derive, SINGLE_REACH, loss],
            "{at}: {order:?}"
        );
        assert!(!attached().contains(&bdf));
    }
    let bdf = "scripted:undecoded-page-ebs";
    let ebs = RECORDED[0];
    script(bdf, &ebs);
    let disk = configure_binding(
        &ebs.binding(bdf, 1 << 30),
        &mut registration,
        CONFIG,
        limits,
    )
    .expect("a derive refusal leaves the ebs driver attached");
    let record = disk.acceptance().clone();
    assert!(undecodable(&record), "{record:?}");
    assert_eq!(*record.loss().reading(), LossReading::NothingAtAttach);
    assert_eq!(
        record.verdicts(),
        [derive, derive, ACCEPTED[2], ACCEPTED[3]]
    );
    assert!(calls().contains(&Call::AllocQpair), "the driver attached");
    stop(disk, registration);
}

/// The scripted namespace takes 128 KiB commands and `CONFIG` asks for a depth of 8. A Report buffer of
/// `64 * (registrants + 2)` bytes equals the 128 KiB limit at 2046 registrants. With `max_queue_size` 8 the derived
/// depth is 6. With `max_transfer` 512 KiB the derived transfer is 256 KiB, which a Report buffer equals at 4094
/// registrants.
#[test]
fn the_reservation_share_fits_up_to_one_command_below_the_depth_and_a_report_of_the_transfer_limit()
{
    let (ebs, nvme) = (RECORDED[0], RECORDED[1]);
    let mut wrong = Vec::new();
    let scripted = facts();
    let odd_transfer = NamespaceFacts {
        max_transfer: scripted.max_transfer + 512,
        ..scripted
    };
    let short_queue = NamespaceFacts {
        max_queue_size: 8,
        ..scripted
    };
    assert_eq!(
        (
            odd_transfer.limits(CONFIG.queue_depth).unwrap().transfer,
            short_queue.limits(CONFIG.queue_depth).unwrap().depth
        ),
        (128 << 10, 6),
        "premise: each effective limit is below its raw input"
    );
    let transfer_of_512_kib = NamespaceFacts {
        max_transfer: 512 << 10,
        ..scripted
    };
    let transfer_of_255_sectors = NamespaceFacts {
        max_transfer: 255 * 512,
        ..scripted
    };
    for (case, (registrants, commands, fits, live)) in [
        (2046, 7, true, scripted),
        (2047, 7, false, scripted),
        (2046, 8, false, scripted),
        (1, 2, true, scripted),
        (2046, 7, true, odd_transfer),
        (2047, 7, false, odd_transfer),
        (2046, 5, true, short_queue),
        (2046, 6, false, short_queue),
        (1, 5, true, short_queue),
        (1, 6, false, short_queue),
        (4094, 2, true, transfer_of_512_kib),
        (4095, 2, false, transfer_of_512_kib),
        (1982, 2, true, transfer_of_255_sectors),
        (1983, 2, false, transfer_of_255_sectors),
    ]
    .into_iter()
    .enumerate()
    {
        let reads = |script: &mut super::disk_tests::Script| {
            script.facts = Some(NamespaceFacts {
                sectors: 1 << 21,
                ..live
            });
        };
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let limits = crate::storage::ReservationLimits::new(registrants, commands, 10, 10).unwrap();
        let (queue, transfer) = (live.max_queue_size, live.max_transfer);
        let row = format!(
            "{case}: {registrants} {commands} over a queue of {queue} and {transfer} bytes"
        );
        let bdf = format!("scripted:share-bound-nvme-{case}-{registrants}-{commands}");
        SCRIPT.take();
        script_recorded(&bdf, &nvme, 1 << 21);
        SCRIPT.with_borrow_mut(reads);
        let (attached, order) = formed(&nvme.binding(&bdf, 1 << 30), limits);
        let read = match &attached {
            Formed::Attached(record) => match record.ownership().reading() {
                Observation::Read(reading) => Some(reading.share_fits),
                Observation::Undecodable(_) => None,
            },
            Formed::Unsupplied(_) | Formed::Refused(_) => None,
        };
        if read != Some(fits) {
            wrong.push(format!("nvme {row}: {order:?}"));
        }
        let bdf = format!("scripted:share-bound-ebs-{case}-{registrants}-{commands}");
        SCRIPT.take();
        script_recorded(&bdf, &ebs, 1 << 21);
        SCRIPT.with_borrow_mut(reads);
        let attached = configure_binding(
            &ebs.binding(&bdf, 1 << 30),
            &mut registration,
            CONFIG,
            limits,
        );
        let read = match &attached {
            Ok(disk) => match disk.acceptance().ownership().reading() {
                Observation::Read(reading) => Ok(reading.share_fits),
                Observation::Undecodable(_) => Ok(false),
            },
            Err(error) => Err(error.clone()),
        };
        let expected = match fits {
            true => Ok(true),
            false => Err(SpdkAttachError::ReservationLimits),
        };
        if read != expected {
            wrong.push(format!("ebs {row}: {read:?}"));
        }
        if let Ok(disk) = attached {
            stop(disk, registration);
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn the_scripted_lookup_answers_a_handle_for_an_inactive_id_within_the_namespace_count() {
    SCRIPT.take();
    SCRIPT.with_borrow_mut(|script| {
        script.list_namespaces(&[2, 4], 6);
    });
    let lookup = |nsid| {
        // SAFETY: `Scripted` treats the dangling controller handle as opaque.
        unsafe {
            <Scripted as super::native::Native>::namespace(NonNull::dangling().as_ptr(), nsid)
        }
        .addr()
    };
    let handles = [0, 1, 2, 3, 4, 5, 6, 7].map(lookup);
    assert_eq!(
        handles.map(|handle| handle != 0),
        [false, true, true, true, true, true, true, false],
        "IDs 1, 3, 5 and 6 are inactive and within the count of 6"
    );
    let mut distinct = handles[1..7].to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 6, "one handle for each ID: {handles:x?}");
    assert_eq!(handles[1..7], [1, 2, 3, 4, 5, 6].map(namespace_handle));
    SCRIPT.with_borrow_mut(|script| script.no_namespace = true);
    assert_eq!([1, 2, 4].map(lookup), [0; 3]);
}

#[test]
fn the_scripted_namespace_accessors_take_the_handle_of_the_last_successful_lookup_alone() {
    use super::native::Native;
    SCRIPT.take();
    script_controller(SERIAL, 9);
    SCRIPT.with_borrow_mut(|script| {
        script.list_namespaces(&[1, 2], 2);
    });
    let ctrlr = NonNull::<spdk_sys::spdk_nvme_ctrlr>::dangling().as_ptr();
    let data = |ns| {
        // SAFETY: `Scripted` treats the namespace handle as opaque.
        std::panic::catch_unwind(|| unsafe { Scripted::namespace_data(ns) }.is_null()).ok()
    };
    let facts = |ns| {
        let mut opts = spdk_sys::spdk_nvme_io_qpair_opts::default();
        // SAFETY: `Scripted` treats the controller and namespace handles as opaque.
        let read = || unsafe { Scripted::namespace_facts(ctrlr, ns, &mut opts) }.sectors;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).ok()
    };
    let stale = std::ptr::without_provenance_mut(namespace_handle(1));
    assert_eq!(
        (data(stale), facts(stale)),
        (None, None),
        "before any lookup"
    );
    // SAFETY: `Scripted` treats the dangling controller handle as opaque.
    let (first, second, beyond) = unsafe {
        (
            Scripted::namespace(ctrlr, 1),
            Scripted::namespace(ctrlr, 2),
            Scripted::namespace(ctrlr, 3),
        )
    };
    assert!(beyond.is_null(), "ID 3 is above the count of 2");
    assert_eq!(first, stale);
    assert_eq!(
        (data(second), facts(second)),
        (Some(false), Some(1 << 21)),
        "the handle of namespace 2, the last successful lookup"
    );
    assert_eq!(
        (data(first), facts(first)),
        (None, None),
        "the handle of namespace 1, an earlier lookup"
    );
    assert_eq!(
        (data(beyond), facts(beyond)),
        (None, None),
        "the null handle of the failed lookup"
    );
}

#[test]
fn an_nvme_connect_asks_1024_queue_entries_and_the_attach_states_what_the_controller_grants() {
    use crate::storage::QueueGrant;
    const WHOLE: u32 = 131_072;
    let rows = [
        (
            1,
            4096,
            1024,
            1024,
            896,
            WHOLE,
            "nvme: 1,024 entries keep 128 of completion headroom",
        ),
        (
            1,
            1024,
            1024,
            1024,
            896,
            WHOLE,
            "nvme: the controller's largest queue is the ask",
        ),
        (
            1,
            256,
            1024,
            256,
            192,
            WHOLE,
            "nvme: a queue of 256 keeps 64, as without the ask",
        ),
        (1, 64, 1024, 64, 48, WHOLE, "nvme: a queue of 64 keeps 16"),
        (
            0,
            4096,
            256,
            256,
            192,
            WHOLE,
            "ebs: the connect keeps the layer's default",
        ),
        (
            3,
            4096,
            256,
            256,
            192,
            65_536,
            "hdd: the row's 47 commands of four parts and one long write of four are 192: 256 entries",
        ),
        (
            3,
            256,
            256,
            256,
            192,
            65_536,
            "hdd: a controller that grants 256 entries holds the attach's 7 x 4 + 4 parts and more",
        ),
        (
            3,
            40,
            256,
            40,
            30,
            262_144,
            "hdd: a queue of 40 holds 30, under the 32 parts and too few to share, so each command stays one transfer",
        ),
        (
            3,
            24,
            256,
            24,
            18,
            262_144,
            "hdd: a queue of 24 holds 18, under the 32 parts, so each command stays one transfer",
        ),
    ];
    for (case, row) in rows.into_iter().enumerate() {
        let (row, largest, asked, entries, commands, part, why) = row;
        SCRIPT.take();
        let bdf = format!("0000:ab:{:02x}.{}", 7 + case / 8, case % 8);
        let setup = recorded_attach(row, Live::Recorded, &bdf);
        SCRIPT.with_borrow_mut(|script| script.largest_queue = Some(largest));
        let mappings = setup.lock.mappings().unwrap();
        let provenance = crate::storage::Provenance {
            instance: &mappings.instance,
            boot: &mappings.boot,
        };
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let inspected = SpdkDisk::<Scripted>::inspect(
            setup.host(),
            &setup.lock,
            &mut registration,
            CONFIG,
            provenance,
            mappings.nvme.as_ref().unwrap(),
            crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        )
        .unwrap_or_else(|error| panic!("{why}: {error}"));
        let disk = inspected.into_disk();
        let (connected, allocated) = SCRIPT.with_borrow(|script| {
            let allocated = script.allocated.map(|(entries, ..)| entries);
            (script.connected_queue_size, allocated)
        });
        assert_eq!(connected, Some(asked), "{why}: the connect's ask");
        assert_eq!(allocated, Some(entries), "{why}: the qpair's entries");
        let granted = QueueGrant {
            entries,
            commands,
            pairs: 1,
            part,
        };
        let stated = disk.attach_facts().unwrap().identify.queue();
        assert_eq!(stated, Some(granted), "{why}");
        let said = disk.attach_facts().unwrap().part_grant();
        let lengths = match entries {
            24 | 40 => (part, part),
            _ => (32_768, part),
        };
        let owed = (row == 3).then_some((lengths, commands));
        assert_eq!(said, owed, "{why}: the kind that sends parts says its part");
        assert_eq!(
            disk.geometry().queue_depth,
            CONFIG.queue_depth,
            "{why}: the depth the attach asked, which every row's queue holds"
        );
        stop(disk, registration);
    }
}

#[test]
fn an_nvme_attach_walks_the_active_list_to_a_namespace_behind_two_others() {
    let bdf = "scripted:nvme-namespace-9";
    let nvme = RECORDED[1];
    SCRIPT.take();
    script_recorded(bdf, &nvme, 1 << 21);
    SCRIPT.with_borrow_mut(|script| {
        script.list_namespaces(&[2, 5, 9], 9);
    });
    let ninth = NvmeBinding {
        nsid: 9,
        ..nvme.binding(bdf, 1 << 30)
    };
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let (Formed::Attached(record), order) = formed(&ninth, limits) else {
        panic!("the nvme attach returned no driver");
    };
    assert_eq!(record.identity().nsid, 9);
    assert_eq!(
        order,
        [
            Call::ControllerData,
            Call::Pci,
            Call::ActiveNamespace,
            Call::ActiveNamespace,
            Call::ActiveNamespace,
            Call::Namespace,
            Call::NamespaceData,
            Call::NamespaceFacts,
            Call::AllocQpair,
            Call::RegisterTimeout,
        ],
        "one walk call for each of the IDs 2, 5 and 9, then the lookup"
    );
    assert_eq!(SCRIPT.with_borrow(|script| script.lookups.clone()), [9]);
    assert_eq!(
        SCRIPT.with_borrow(|script| script.cursors.clone()),
        [2, 5],
        "each next call names the ID the call before it answered"
    );
    assert!(!attached().contains(bdf));
}

#[test]
fn an_ebs_attach_reads_its_namespace_and_record_at_the_recorded_namespace_id() {
    let bdf = "scripted:ebs-namespace-7";
    let ebs = RECORDED[0];
    SCRIPT.take();
    script_recorded(bdf, &ebs, 1 << 21);
    SCRIPT.with_borrow_mut(|script| {
        script.list_namespaces(&[3, 7], 9);
    });
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = configure_binding(
        &NvmeBinding {
            nsid: 7,
            ..ebs.binding(bdf, 1 << 30)
        },
        &mut registration,
        CONFIG,
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .unwrap();
    assert_eq!(
        calls()[..6],
        [
            Call::ControllerData,
            Call::Pci,
            Call::ActiveNamespace,
            Call::ActiveNamespace,
            Call::Namespace,
            Call::NamespaceData,
        ],
        "the walk reaches namespace 7 behind namespace 3, and the lookup and the namespace data follow it"
    );
    assert_eq!(
        SCRIPT.with_borrow(|script| script.lookups.clone()),
        [7, 7],
        "the lookup names the recorded namespace"
    );
    assert_eq!(
        SCRIPT.with_borrow(|script| script.cursors.clone()),
        [3, 3],
        "the next call names the first active ID"
    );
    assert_eq!(disk.acceptance().identity().nsid, 7);
    assert_eq!(disk.attach_facts().unwrap().identity.nsid, 7);
    assert_eq!(disk.attach_facts().unwrap().identify.raw().record().nsid, 7);
    let nn = std::mem::offset_of!(spdk_sys::spdk_nvme_ctrlr_data, nn);
    assert_eq!(
        disk.attach_facts().unwrap().identify.raw().controller()[nn..nn + 4],
        9u32.to_le_bytes(),
        "the captured controller page holds the namespace count, above the last active ID"
    );
    assert_eq!(disk.acceptance().verdicts(), ACCEPTED);
    let mut disk = disk;
    let reading = arena.acquire(PoolKind::ReadResponse).unwrap();
    let mut registering = arena.acquire(PoolKind::ReadResponse).unwrap();
    let read = reading.range(4096).unwrap();
    disk.mark_verified(read);
    let command = ReservationCommand::Register { new: own().key };
    command.encode(&mut registering.bytes_mut()[..16]);
    let register = DmaRange::new(
        registering.range(4096).unwrap().addr(),
        registering.offset(),
        16,
    );
    // SAFETY: both buffers stay with their commands until the pick below returns their terminals.
    unsafe {
        disk.submit_read(
            CommandToken::from_raw(1),
            DeviceRange::new(0, 4096).unwrap(),
            read,
        )
        .unwrap();
        disk.submit_reservation(CommandToken::from_raw(2), command, register)
            .unwrap();
    }
    let mut out = Vec::with_capacity(2);
    disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
    assert_eq!(out.len(), 2);
    let named: Vec<usize> =
        SCRIPT.with_borrow(|script| script.submits.iter().map(|submit| submit.ns).collect());
    assert_eq!(
        named,
        [namespace_handle(7) + 1; 2],
        "the read and the reservation command name the handle the lookup of namespace 7 answered"
    );
    stop(disk, registration);
}
#[test]
fn every_attach_refusal_writes_its_code_and_the_values_it_carries() {
    use super::disk::HostIdFailure;
    use crate::failover::admission::AdmissionError;
    let record = unsupplied_record();
    let cases = [
        (
            SpdkAttachError::Config,
            "SpdkAttachError::Config".to_owned(),
        ),
        (
            SpdkAttachError::Authority(AdmissionError::Binding),
            "SpdkAttachError::Authority error=Binding".to_owned(),
        ),
        (
            SpdkAttachError::ExtendedReportUnsupported,
            "SpdkAttachError::ExtendedReportUnsupported".to_owned(),
        ),
        (
            SpdkAttachError::ReservationLimits,
            "SpdkAttachError::ReservationLimits".to_owned(),
        ),
        (
            SpdkAttachError::Mappings,
            "SpdkAttachError::Mappings".to_owned(),
        ),
        (SpdkAttachError::Stale, "SpdkAttachError::Stale".to_owned()),
        (
            SpdkAttachError::AlreadyAttached,
            "SpdkAttachError::AlreadyAttached".to_owned(),
        ),
        (
            SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock),
            "SpdkAttachError::DeviceLock error=WouldBlock".to_owned(),
        ),
        (
            SpdkAttachError::Connect,
            "SpdkAttachError::Connect".to_owned(),
        ),
        (
            SpdkAttachError::OverflowUser(crate::bind::OverflowUserRefusal::expected_owner(65534)),
            "SpdkAttachError::OverflowUser path=/proc/sys/kernel/overflowuid expected-owner=65534"
                .to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Record),
            "SpdkAttachError::Identity part=record".to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Row),
            "SpdkAttachError::Identity part=row".to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::SerialRule),
            "SpdkAttachError::Identity part=serial-rule".to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Controller),
            "SpdkAttachError::Identity part=controller".to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Namespace),
            "SpdkAttachError::Identity part=namespace".to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Serial {
                read: Some("AWS 1".to_owned()),
            }),
            "SpdkAttachError::Identity part=serial read=\"AWS 1\"".to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Serial { read: None }),
            "SpdkAttachError::Identity part=serial read=unreadable".to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Model {
                read: Some(INSTANCE_MODEL.to_owned()),
            }),
            format!("SpdkAttachError::Identity part=model read={INSTANCE_MODEL:?}"),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Model { read: None }),
            "SpdkAttachError::Identity part=model read=unreadable".to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Pci {
                read: Some((0x1d0f, 0xcd00)),
            }),
            "SpdkAttachError::Identity part=pci read=1d0f:cd00".to_owned(),
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Pci { read: None }),
            "SpdkAttachError::Identity part=pci read=unreadable".to_owned(),
        ),
        (
            SpdkAttachError::Limits(LimitsError::SectorSize(3)),
            "SpdkAttachError::Limits error=SectorSize(3)".to_owned(),
        ),
        (
            SpdkAttachError::Limits(LimitsError::Boundary(256)),
            "SpdkAttachError::Limits error=Boundary(256)".to_owned(),
        ),
        (
            SpdkAttachError::Geometry,
            "SpdkAttachError::Geometry".to_owned(),
        ),
        (
            SpdkAttachError::Capture,
            "SpdkAttachError::Capture".to_owned(),
        ),
        (
            SpdkAttachError::Qpair(Box::new(record.clone())),
            "SpdkAttachError::Qpair".to_owned(),
        ),
        (
            SpdkAttachError::HostIdMismatch,
            "SpdkAttachError::HostIdMismatch".to_owned(),
        ),
        (
            SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Poll(-5)),
            "SpdkAttachError::HostIdUnconfirmed failure=Poll(-5)".to_owned(),
        ),
        (
            SpdkAttachError::KernelBinding,
            "SpdkAttachError::KernelBinding".to_owned(),
        ),
        (
            SpdkAttachError::Unsupplied(Box::new(record.clone())),
            format!("SpdkAttachError::Unsupplied\n{record}"),
        ),
    ];
    for (error, text) in cases {
        assert_eq!(error.to_string(), text, "{error:?}");
    }
    assert!(
        record
            .to_string()
            .starts_with("address=0000:ab:1c.0 kind=hdd serial=AWS1F2E3D4C5B6A79802 nsid=1\n"),
        "{record}"
    );
    let reason = crate::storage::OpenReason::Driver(SpdkAttachError::Unsupplied(Box::new(record)));
    assert_eq!(
        reason.to_string(),
        "SpdkAttachError::Unsupplied",
        "the code of an Unsupplied refusal carries no field; the record follows in the driver's own text"
    );
}

fn attach_refusal(setup: &crate::bind::authority_tests::Setup) -> Option<SpdkAttachError> {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SpdkDisk::<Scripted>::attach_without_authority(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        own(),
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .err()
}

#[test]
fn a_test_s_write_of_its_identify_fixtures_during_a_paused_call_leaves_the_attach_as_an_unpaused_one()
 {
    let attach = |bdf: &'static str, paused: Option<super::disk_tests::Paused>| {
        std::thread::spawn(move || {
            let setup = recorded_attach(0, Live::Recorded, bdf);
            if let Some(paused) = paused {
                Scripted::entering(Call::Pci, paused);
            }
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &arena);
            let attached = SpdkDisk::<Scripted>::attach_without_authority(
                setup.host(),
                &setup.lock,
                &mut registration,
                CONFIG,
                own(),
                crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
            );
            let log = calls();
            let refusal = match attached {
                Ok(disk) => {
                    stop(disk, registration);
                    None
                }
                Err(refusal) => Some(refusal),
            };
            (refusal, log)
        })
    };
    SCRIPT.with_borrow_mut(|script| {
        script.controller = Some(Box::default());
        script.namespace_data = Some(Box::default());
    });
    let plain = attach("0000:ae:0d.0", None).join().unwrap();
    assert_eq!(plain.0, None, "the unpaused attach connects");
    let (pause, paused) = super::disk_tests::pause();
    let attaching = attach("0000:ae:0d.1", Some(paused));
    pause.entered();
    SCRIPT.with_borrow_mut(|script| {
        assert!(
            script.controller.take().is_some() && script.namespace_data.take().is_some(),
            "this thread's script held both fixtures"
        );
    });
    assert_eq!(calls(), [], "this thread's script logged no call");
    pause.resume();
    let (refusal, log) = attaching.join().unwrap();
    assert_eq!((&refusal, &log), (&plain.0, &plain.1));
    let at = log.iter().position(|call| *call == Call::Pci).unwrap();
    assert!(log[at + 1..].contains(&Call::NamespaceData), "{log:?}");
}

#[test]
fn spdk_attach_error_mappings() {
    let bdf = "0000:ae:00.0";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    std::fs::remove_file(setup.state.join("mappings")).unwrap();
    assert_eq!(attach_refusal(&setup), Some(SpdkAttachError::Mappings));
    assert_eq!(calls(), []);
    assert!(!attached().contains(bdf));
}

#[test]
fn spdk_attach_error_stale() {
    let bdf = "0000:ae:00.1";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.boot = "6f2a9a1c-0000-4000-8000-0000000000ff".to_owned();
    mappings.write(&setup.state.join("mappings")).unwrap();
    assert_eq!(attach_refusal(&setup), Some(SpdkAttachError::Stale));
    assert_eq!(calls(), []);
    assert!(!attached().contains(bdf));
}

/// A mount over the board asset tag's file or the boot ID's refuses the connect `Stale` ahead of the device claim
/// and with no call of the controller's native interface, though the covered file reads the value the mappings
/// file records. The case holds the address's device lock across the run, so a connect that took the covered
/// file's text would refuse `DeviceLock`. The call log holds the calls of the scripted native interface alone:
/// the transport address parse, which the connect makes through the SPDK binding itself behind its device claim,
/// is outside it.
#[test]
fn a_connect_refuses_stale_ahead_of_the_device_claim_where_a_mount_covers_the_host_s_instance_or_boot()
 {
    use crate::bind::authority_tests::covering_tables;
    let [instance, boot] = covering_tables();
    let rows = [(instance, "0000:ae:00.3"), (boot, "0000:ae:00.4")].map(|(table, bdf)| {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        setup.cover(&table);
        let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
        let held =
            DeviceLock::acquire(&locks, bdf).expect("the device lock is free ahead of the run");
        let refused = attach_refusal(&setup);
        drop(held);
        (refused, calls(), attached().contains(bdf))
    });
    let refused = (Some(SpdkAttachError::Stale), Vec::<Call>::new(), false);
    assert_eq!(
        rows,
        [refused.clone(), refused],
        "the refusal, the controller's native calls and whether the address is attached, under the board asset \
         tag's cover, then under the boot ID's"
    );
}

/// Whether `bdf`'s lock entry stands behind a run. Where none stands, the control acquires the lock and reads the
/// entry the acquisition made, so an absent entry was read at the path an acquisition writes.
fn lock_entry_behind(setup: &crate::bind::authority_tests::Setup, bdf: &str) -> bool {
    use super::connect_tests::{held_device_lock, lock_entry_stands};
    let entry = lock_entry_stands(setup, bdf);
    if !entry {
        drop(held_device_lock(setup, bdf));
        assert!(
            lock_entry_stands(setup, bdf),
            "control: an acquisition of {bdf} makes the entry the case looks for"
        );
    }
    entry
}

/// Under the same covers a connect whose device lock is free makes no lock entry for the address: the refusal
/// stands ahead of an attempt at the device claim. The case with the lock held tells a connect that returns its
/// failed claim, which would refuse `DeviceLock`, and misses one that tries the claim and drops the try's failure
/// for `Stale`; under a free lock that try makes the lock's entry, which this case reads absent. The acquisition
/// behind the refusal is the case's own control: it makes the entry the case looks for, at the path the case
/// reads. The empty call log shows no call of the controller's native interface ahead of the refusal; the
/// transport address parse, which the connect makes through the SPDK binding itself, is outside that log.
#[test]
fn a_connect_makes_no_device_lock_entry_ahead_of_its_stale_refusal_where_a_mount_covers_the_host_s_instance_or_boot()
 {
    use super::connect_tests::lock_entry_stands;
    use crate::bind::authority_tests::covering_tables;
    let [instance, boot] = covering_tables();
    let rows = [(instance, "0000:ae:00.5"), (boot, "0000:ae:00.6")].map(|(table, bdf)| {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        setup.cover(&table);
        assert!(
            !lock_entry_stands(&setup, bdf),
            "premise: {bdf} has no lock entry ahead of the connect"
        );
        let refused = attach_refusal(&setup);
        (refused, calls(), lock_entry_behind(&setup, bdf))
    });
    let refused = (Some(SpdkAttachError::Stale), Vec::<Call>::new(), false);
    assert_eq!(
        rows,
        [refused.clone(), refused],
        "the refusal, the controller's native calls and whether a lock entry stands, under the board asset \
         tag's cover, then under the boot ID's"
    );
}

/// A mount table that cannot be read refuses the connect and a restart's attach `Stale`: each identity refusal
/// wins over the refusal of the connect's driver check, which judges the same table and owes `KernelBinding`.
/// The restart's attach refuses at its admission, which a host that shows no instance and boot ends, and the
/// refusal carries the stale record's driver condition, as a mappings file of another instance or boot does.
/// The case reads which refusal each call returns and counts no read of the driver. Both
/// identifier files read the recorded values, so the refusal rests on the table alone. The empty call log shows
/// no call of the controller's native interface ahead of either refusal; the transport address parse, which the
/// connect makes through the SPDK binding itself, is outside that log.
#[test]
fn the_identity_refusal_of_a_connect_and_of_a_restart_attach_wins_over_the_driver_check_s_where_the_host_s_mount_table_cannot_be_read()
 {
    use crate::bind::authority_tests::{Setup, remove_mount_table};
    use crate::failover::restart::Driver;
    type Refusal = fn(&Setup) -> Option<SpdkAttachError>;
    let rows: [(&str, Refusal); 2] = [
        ("0000:ae:00.7", attach_refusal),
        ("0000:ae:01.3", restart_refusal),
    ];
    let rows = rows.map(|(bdf, refusal)| {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        remove_mount_table(&setup);
        assert_eq!(
            setup.host().driver(bdf),
            None,
            "premise: the driver check reads no driver without the table"
        );
        (refusal(&setup), calls(), attached().contains(bdf))
    });
    let refused = (Some(SpdkAttachError::Stale), Vec::<Call>::new(), false);
    assert_eq!(
        rows.each_ref()
            .map(|(refusal, ..)| refusal.as_ref().and_then(Driver::of_attach)),
        [Some(Driver::StaleRecord); 2],
        "the driver condition of each refusal"
    );
    assert_eq!(
        rows,
        [refused.clone(), refused],
        "the connect, then the restart's attach"
    );
}

/// A world in which a host shows a checked connect no instance and boot: its name in a case's rows, and the step
/// that puts a setup's host into it and asserts its premise.
type Unshown = (&'static str, fn(&crate::bind::authority_tests::Setup));

/// A mount over the board asset tag's file, a mount over the boot ID's, and a mount table that is gone.
const UNSHOWN: [Unshown; 3] = [
    ("the board asset tag's cover", |setup| {
        let [tag, _] = crate::bind::authority_tests::covering_tables();
        setup.cover(&tag);
    }),
    ("the boot ID's cover", |setup| {
        let [_, boot] = crate::bind::authority_tests::covering_tables();
        setup.cover(&boot);
    }),
    (
        "no mount table",
        crate::bind::authority_tests::remove_mount_table,
    ),
];

/// The refusal of an inspection of `setup` that enters as the acceptance step does, through `inspect_within`,
/// under a scripted watchdog that is not due and with an empty slot for the claim's share, beside whether the
/// slot holds a share behind the run. `provenance` and `nvme` are the caller's read.
fn inspection_refusal(
    setup: &crate::bind::authority_tests::Setup,
    provenance: crate::storage::Provenance<'_>,
    nvme: &NvmeBinding,
) -> (Option<SpdkAttachError>, bool) {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let supervisor = Arc::new(registration_tests::Recorder::new());
    let (watchdog, _clock) = crate::native::watchdog_tests::scripted(supervisor);
    assert!(!watchdog.due(), "premise: the watchdog is not due");
    let mut slot = None;
    let within = super::connect::Within {
        deadline: &watchdog,
        claim: &mut slot,
    };
    let refused = SpdkDisk::<Scripted>::inspect_within(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        (provenance, nvme),
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        (within, None),
    )
    .err();
    (refused, slot.is_some())
}

/// A mount over the board asset tag's file or the boot ID's, and a mount table that is gone behind the caller's
/// read, each refuse an inspection whose checked read matches the file `Stale`, ahead of the device claim and with
/// no call of the controller's native interface: an inspection's connect holds the file to the host by its own
/// read. The claim's slot stays empty. Each world runs twice. The first run holds the address's device lock: a
/// connect that took the identifier files' text would refuse `DeviceLock` under a cover and, with no mount table,
/// `KernelBinding` at its driver check. The second runs on an address of its own whose lock is free and reads no
/// lock entry behind the refusal, so the connect made no try at the claim.
#[test]
fn an_inspection_refuses_stale_ahead_of_the_device_claim_where_a_mount_covers_the_host_s_instance_or_boot_or_the_mount_table_is_gone()
 {
    use super::connect_tests::{held_device_lock, lock_entry_stands};
    use crate::storage::Provenance;
    /// A world's name, the refusal, the controller's native calls, whether the address is attached, whether the
    /// claim's slot holds a share, and whether a lock entry stands behind the run.
    type Row = (
        &'static str,
        Option<SpdkAttachError>,
        Vec<Call>,
        bool,
        bool,
        bool,
    );
    let run = |(world, unshow): Unshown, bdf: &str, hold: bool| -> Row {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        let read = setup.lock.mappings().unwrap();
        unshow(&setup);
        let provenance = Provenance {
            instance: &read.instance,
            boot: &read.boot,
        };
        let held = hold.then(|| held_device_lock(&setup, bdf));
        assert_eq!(
            lock_entry_stands(&setup, bdf),
            hold,
            "premise: {bdf} has a lock entry only under the case's own lock"
        );
        let (refused, shared) = inspection_refusal(&setup, provenance, read.nvme.as_ref().unwrap());
        drop(held);
        let entry = lock_entry_behind(&setup, bdf);
        (
            world,
            refused,
            calls(),
            attached().contains(bdf),
            shared,
            entry,
        )
    };
    let addresses = [
        ("0000:ae:01.6", "0000:ae:03.1"),
        ("0000:ae:01.7", "0000:ae:03.2"),
        ("0000:ae:03.0", "0000:ae:03.3"),
    ];
    let mut rows = Vec::new();
    for (world, (held, free)) in UNSHOWN.into_iter().zip(addresses) {
        rows.push(run(world, held, true));
        rows.push(run(world, free, false));
    }
    let refused = |(world, _): Unshown, entry: bool| -> Row {
        let stale = Some(SpdkAttachError::Stale);
        (world, stale, Vec::new(), false, false, entry)
    };
    let expected: Vec<Row> = UNSHOWN
        .into_iter()
        .flat_map(|world| [refused(world, true), refused(world, false)])
        .collect();
    assert_eq!(
        rows, expected,
        "each world under a held device lock, then under a free one"
    );
}

#[test]
fn spdk_attach_error_connect() {
    let bdf = "0000:ae:00.2";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    SCRIPT.with_borrow_mut(|script| script.controller = None);
    assert_eq!(attach_refusal(&setup), Some(SpdkAttachError::Connect));
    assert_eq!(calls().last(), Some(&Call::Connect));
    assert!(!attached().contains(bdf));
    let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
    device_acquired_once_free(&locks, bdf).expect("the refused connect released the device lock");
}

/// The refusal of the restart's attach over `setup` under the fixture's local record.
fn restart_refusal(setup: &crate::bind::authority_tests::Setup) -> Option<SpdkAttachError> {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SpdkDisk::<Scripted>::attach_restart(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        crate::failover::assignment_tests::record(),
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .err()
}

/// A mappings file that is gone at the restart's authority read refuses `Mappings` ahead of every native call. The
/// restart's admission passes over the recorded setup before the file is removed.
#[test]
fn a_restart_attach_over_a_removed_mappings_file_refuses_mappings_before_any_native_call() {
    let bdf = "0000:ae:02.0";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    let record = crate::failover::assignment_tests::record();
    setup
        .lock
        .restart_authority(setup.host(), record)
        .expect("premise: the restart's authority read reads the mappings")
        .expect("premise: the restart's admission passes");
    std::fs::remove_file(setup.state.join("mappings")).unwrap();
    assert_eq!(restart_refusal(&setup), Some(SpdkAttachError::Mappings));
    assert_eq!(calls(), []);
    assert!(!attached().contains(bdf));
}

#[test]
fn an_attach_and_a_restart_refuse_a_mappings_record_that_other_users_can_write_before_any_native_call()
 {
    use std::os::unix::fs::PermissionsExt as _;
    type Refusal = fn(&crate::bind::authority_tests::Setup) -> Option<SpdkAttachError>;
    let rows: [(&str, Refusal); 2] = [
        ("0000:ae:05.0", attach_refusal),
        ("0000:ae:05.1", restart_refusal),
    ];
    for (bdf, refusal) in rows {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        let record = setup.state.join("mappings");
        let mode = |bits| std::fs::set_permissions(&record, std::fs::Permissions::from_mode(bits));
        mode(0o666).unwrap();
        assert_eq!(refusal(&setup), Some(SpdkAttachError::Mappings), "{bdf}");
        assert_eq!(calls(), [], "{bdf}");
        assert!(!attached().contains(bdf));
        mode(0o600).unwrap();
        assert_ne!(refusal(&setup), Some(SpdkAttachError::Mappings), "{bdf}");
        assert_ne!(
            calls(),
            [],
            "{bdf}: a record of mode 0600 reaches the native layer"
        );
    }
}

/// A mappings file rewritten with another boot between the restart's authority read and the connect's reread
/// refuses `Stale` ahead of the device lock and every native call. The rewrite runs only behind a passed
/// admission, so the authority read admitted the file, and the connect's reread compares it with the host's
/// current IDs. The first round holds the address's device lock across the run, so a comparison behind the device
/// claim would refuse `DeviceLock`. The second leaves the lock free and reads its entry absent ahead of the run and
/// behind it: the refused restart makes no entry, so it takes no device lock. The first round reads its own entry
/// standing, so the path each round reads is the one the lock makes. The first round takes its lock, and each
/// round reads its mappings, ahead of setting the step, so a panic of either leaves no step set. A file that is
/// stale at the authority read refuses there, with the same error.
#[test]
fn a_restart_attach_over_mappings_of_another_boot_behind_its_admission_refuses_stale() {
    let boot = "6f2a9a1c-0000-4000-8000-0000000000ff";
    let rounds = [("0000:ae:02.1", true), ("0000:ae:02.4", false)].map(|(bdf, hold)| {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
        let entry = locks.join(format!("{bdf}.lock"));
        let held = hold.then(|| {
            DeviceLock::acquire(&locks, bdf).expect("the device lock is free ahead of the run")
        });
        let mut other = setup.lock.mappings().unwrap();
        other.boot = boot.to_owned();
        let path = setup.state.join("mappings");
        let before = entry.exists();
        BETWEEN_RESTART_READS.set(Some(Box::new(move || other.write(&path).unwrap())));
        let refused = restart_refusal(&setup);
        let left = BETWEEN_RESTART_READS.take();
        drop(held);
        assert!(
            left.is_none(),
            "the restart ran the rewrite behind its admission and ahead of the connect's reread"
        );
        assert_eq!(
            setup.lock.mappings().unwrap().boot,
            boot,
            "the rewrite stands in the file the lock reads"
        );
        let entries = (before, entry.exists());
        (refused, calls(), attached().contains(bdf), entries)
    });
    let refused = |entries| {
        (
            Some(SpdkAttachError::Stale),
            Vec::<Call>::new(),
            false,
            entries,
        )
    };
    assert_eq!(
        rounds,
        [refused((true, true)), refused((false, false))],
        "the refusal, the controller's native calls, whether the address is attached, and whether the device \
         lock's entry stands ahead of the run and behind it, under a held lock, then under a free one"
    );
}

/// A mount that covers the board asset tag's file or the boot ID's, and a mount table that goes, between the
/// restart's authority read and the connect each refuse `Stale` ahead of the device claim and with no call of the
/// controller's native interface: a connect behind an admission holds the file to the host by its own read. The
/// step between the restart's two reads changes the host and asserts the world's premise, so the authority read
/// admitted the host. Each world runs twice. The first run holds the address's device lock: a connect that took
/// the identifier files' text would refuse `DeviceLock` under a cover and, with no mount table, `KernelBinding`
/// at its driver check. The second runs on an address of its own whose lock is free and reads no lock entry
/// behind the refusal, so the connect made no try at the claim. Each run takes its lock ahead of setting the step
/// and takes the step back ahead of its assertions, so a run that fails leaves no step set.
#[test]
fn a_restart_attach_refuses_stale_at_its_connect_where_a_mount_covers_the_host_s_instance_or_boot_or_the_mount_table_is_gone_behind_its_admission()
 {
    use super::connect_tests::{held_device_lock, lock_entry_stands};
    use std::rc::Rc;
    /// A world's name, the refusal, the controller's native calls, whether the address is attached and whether a
    /// lock entry stands behind the run.
    type Row = (&'static str, Option<SpdkAttachError>, Vec<Call>, bool, bool);
    let run = |(world, unshow): Unshown, bdf: &str, hold: bool| -> Row {
        let setup = Rc::new(recorded_attach(0, Live::Recorded, bdf));
        let changed = Rc::clone(&setup);
        let held = hold.then(|| held_device_lock(&setup, bdf));
        assert_eq!(
            lock_entry_stands(&setup, bdf),
            hold,
            "premise: {bdf} has a lock entry only under the case's own lock"
        );
        BETWEEN_RESTART_READS.set(Some(Box::new(move || unshow(&changed))));
        let refused = restart_refusal(&setup);
        let left = BETWEEN_RESTART_READS.take();
        drop(held);
        assert!(
            left.is_none(),
            "{world}: the restart changed the host behind its admission and ahead of the connect's read"
        );
        let entry = lock_entry_behind(&setup, bdf);
        (world, refused, calls(), attached().contains(bdf), entry)
    };
    let addresses = [
        ("0000:ae:01.4", "0000:ae:03.5"),
        ("0000:ae:01.5", "0000:ae:03.6"),
        ("0000:ae:03.4", "0000:ae:03.7"),
    ];
    let mut rows = Vec::new();
    for (world, (held, free)) in UNSHOWN.into_iter().zip(addresses) {
        rows.push(run(world, held, true));
        rows.push(run(world, free, false));
    }
    let refused = |(world, _): Unshown, entry: bool| -> Row {
        let stale = Some(SpdkAttachError::Stale);
        (world, stale, Vec::new(), false, entry)
    };
    let expected: Vec<Row> = UNSHOWN
        .into_iter()
        .flat_map(|world| [refused(world, true), refused(world, false)])
        .collect();
    assert_eq!(
        rows, expected,
        "each world under a held device lock, then under a free one"
    );
}

/// Under a mount over the board asset tag's file or the boot ID's an inspection whose checked read differs from
/// the file in its boot refuses `Authority(Binding)`, and not `Stale`, with no call of the controller's native
/// interface and an empty slot for the claim's share: the comparison with the caller's read stands ahead of the
/// host's check.
#[test]
fn an_inspection_whose_read_differs_refuses_binding_ahead_of_stale_where_a_mount_covers_the_host_s_instance_or_boot()
 {
    use crate::bind::authority_tests::covering_tables;
    use crate::failover::admission::AdmissionError;
    use crate::storage::Provenance;
    let [instance, boot] = covering_tables();
    let rows = [(instance, "0000:ae:04.0"), (boot, "0000:ae:04.1")].map(|(table, bdf)| {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        setup.cover(&table);
        let read = setup.lock.mappings().unwrap();
        let provenance = Provenance {
            instance: &read.instance,
            boot: "6f2a9a1c-0000-4000-8000-0000000000ff",
        };
        assert_ne!(
            provenance.boot, read.boot,
            "premise: the read's boot differs"
        );
        let (refused, shared) = inspection_refusal(&setup, provenance, read.nvme.as_ref().unwrap());
        (refused, calls(), attached().contains(bdf), shared)
    });
    let binding = Some(SpdkAttachError::Authority(AdmissionError::Binding));
    let refused = (binding, Vec::<Call>::new(), false, false);
    assert_eq!(
        rows,
        [refused.clone(), refused],
        "the refusal, the controller's native calls, whether the address is attached and whether the claim's \
         slot holds a share, under the board asset tag's cover, then under the boot ID's"
    );
}

/// Under the same covers a connect over a file that holds no device entry refuses `Stale`, and not
/// `Identity(Record)`, with no call of the controller's native interface: the host's check stands ahead of the
/// look for the device entry.
#[test]
fn a_connect_over_a_file_with_no_device_entry_refuses_stale_ahead_of_record_where_a_mount_covers_the_host_s_instance_or_boot()
 {
    use crate::bind::authority_tests::covering_tables;
    let [instance, boot] = covering_tables();
    let rows = [(instance, "0000:ae:04.2"), (boot, "0000:ae:04.3")].map(|(table, bdf)| {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        let mut mappings = setup.lock.mappings().unwrap();
        mappings.nvme = None;
        mappings.eni = Some(crate::bind::mappings_tests::eni(1));
        mappings.write(&setup.state.join("mappings")).unwrap();
        setup.cover(&table);
        assert_eq!(
            setup.lock.mappings().unwrap().nvme,
            None,
            "premise: the file the lock reads holds no device entry"
        );
        (attach_refusal(&setup), calls(), attached().contains(bdf))
    });
    let refused = (Some(SpdkAttachError::Stale), Vec::<Call>::new(), false);
    assert_eq!(
        rows,
        [refused.clone(), refused],
        "the refusal, the controller's native calls and whether the address is attached, under the board asset \
         tag's cover, then under the boot ID's"
    );
}

/// A restart's connect compares the file's device entry with the admitted one behind its two refusals of the file
/// itself. The step between the restart's two reads rewrites the file, so the authority read admitted the entry.
/// Where the step changes the entry's namespace ID and covers an identifier's file, the connect refuses `Stale`.
/// Where it takes the device entry out of the file, on a host that shows its pair, the connect refuses
/// `Identity(Record)`. No run refuses `Authority(Binding)`, the comparison's refusal, and none makes a call of the
/// controller's native interface.
#[test]
fn a_restart_attach_refuses_stale_and_record_ahead_of_the_mapped_entry_s_comparison_behind_its_admission()
 {
    use crate::bind::authority_tests::{Setup, covering_tables};
    use std::rc::Rc;
    type Rewrite = fn(&mut crate::bind::Mappings);
    let renumbered: Rewrite = |mappings| mappings.nvme.as_mut().unwrap().nsid += 1;
    let emptied: Rewrite = |mappings| {
        mappings.nvme = None;
        mappings.eni = Some(crate::bind::mappings_tests::eni(1));
    };
    let [instance, boot] = covering_tables();
    let worlds = [
        ("0000:ae:04.4", renumbered, Some(instance)),
        ("0000:ae:04.5", renumbered, Some(boot)),
        ("0000:ae:04.6", emptied, None),
    ];
    let rows = worlds.map(|(bdf, rewrite, cover)| {
        let setup = Rc::new(recorded_attach(0, Live::Recorded, bdf));
        let changed: Rc<Setup> = Rc::clone(&setup);
        let admitted = setup.lock.mappings().unwrap();
        let mut other = admitted.clone();
        rewrite(&mut other);
        let written = other.clone();
        BETWEEN_RESTART_READS.set(Some(Box::new(move || {
            other.write(&changed.state.join("mappings")).unwrap();
            if let Some(table) = cover {
                changed.cover(&table);
            }
        })));
        let refused = restart_refusal(&setup);
        let left = BETWEEN_RESTART_READS.take();
        assert!(
            left.is_none(),
            "{bdf}: the restart ran the rewrite behind its admission and ahead of the connect's reread"
        );
        let read = setup.lock.mappings().unwrap();
        assert!(
            read == written && read.nvme != admitted.nvme,
            "{bdf}: the rewrite stands in the file the lock reads, with another device entry than the admitted"
        );
        (refused, calls(), attached().contains(bdf))
    });
    let refused = |refusal| (Some(refusal), Vec::<Call>::new(), false);
    let record = SpdkAttachError::Identity(IdentityPart::Record);
    assert_eq!(
        rows,
        [
            refused(SpdkAttachError::Stale),
            refused(SpdkAttachError::Stale),
            refused(record),
        ],
        "the refusal, the controller's native calls and whether the address is attached, for a changed entry \
         under the board asset tag's cover, then under the boot ID's, then for a file with no device entry on a \
         host that shows its pair"
    );
}

/// A namespace whose format carries metadata bytes refuses `Limits(Formatted)` behind the restart's connect, at
/// the namespace's facts. The Identify page's one format and the scripted facts carry the same eight bytes. The
/// refusal detaches the controller, frees its address and releases the device lock.
#[test]
fn a_restart_attach_over_a_namespace_formatted_with_metadata_refuses_limits_and_frees_the_lock() {
    let bdf = "0000:ae:02.2";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    SCRIPT.with_borrow_mut(|script| {
        let page = script.namespace_data.as_mut().unwrap();
        assert_eq!(
            (page.nlbaf, page.flbas.format()),
            (0, 0),
            "premise: the page lists one format, the one in use"
        );
        page.lbaf[0].set_ms(8);
        script.facts = Some(NamespaceFacts {
            metadata_size: 8,
            ..script.facts.unwrap()
        });
    });
    assert_eq!(
        restart_refusal(&setup),
        Some(SpdkAttachError::Limits(LimitsError::Formatted))
    );
    assert_eq!(
        calls(),
        [&[Call::ConnectOptions, Call::Connect][..], &EARLY_DETACH].concat()
    );
    assert!(!attached().contains(bdf));
    let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
    device_acquired_once_free(&locks, bdf).expect("the refused attach released the device lock");
}

#[test]
fn an_ebs_attach_issues_the_baseline_s_native_calls_in_their_order_with_the_persisted_host_id() {
    let bdf = "0000:ae:01.0";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = SpdkDisk::<Scripted>::attach_without_authority(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        own(),
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .unwrap();
    let host_id = SCRIPT.with_borrow(|script| script.connected.as_ref().map(|(id, _)| *id));
    assert_eq!(host_id, Some(own().exhid.bytes()));
    assert_eq!(calls(), EBS_ATTACH);
    assert!(disk.reservation_limits().is_some());
    SCRIPT.with_borrow_mut(|script| script.registers.push_back(super::disk_tests::ready_masks()));
    assert!(
        disk.single_reach().is_none(),
        "an ebs driver that holds its device lock and reads ready states no single reach"
    );
    assert_eq!(calls(), EBS_ATTACH, "the statement read no register");
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
    stop(disk, registration);
}

const EBS_ATTACH: [Call; 17] = [
    Call::ConnectOptions,
    Call::Connect,
    Call::ControllerData,
    Call::Pci,
    Call::ActiveNamespace,
    Call::Namespace,
    Call::NamespaceData,
    Call::NamespaceFacts,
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

/// A mappings file rewritten between a caller's session read and its attach, to another volume or another device
/// entry at the same address, refuses the mapped attach `Binding` at the admission with no native call; the plain
/// attach over the rewritten entry admits it and reaches the driver check.
#[test]
fn a_mapped_attach_refuses_an_entry_rewritten_after_the_session_before_any_native_call() {
    use crate::failover::admission::AdmissionError;
    let setup = crate::bind::authority_tests::Setup::new();
    let bdf = "0000:ab:1f.5";
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().bdf = bdf.into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let session = setup.lock.mappings().unwrap().nvme.unwrap();
    let host = setup.host().clone();
    bind_driver(&host, bdf, "nvme");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let mut attach = |mapped: Option<&NvmeBinding>| {
        SCRIPT.take();
        let refused = match mapped {
            Some(mapped) => SpdkDisk::<Scripted>::attach_mapped(
                &host,
                &setup.lock,
                &crate::bind::authority_tests::Placement,
                &mut registration,
                CONFIG,
                (Some(limits), mapped, None),
            ),
            None => SpdkDisk::<Scripted>::attach(
                &host,
                &setup.lock,
                &crate::bind::authority_tests::Placement,
                &mut registration,
                CONFIG,
                limits,
            ),
        };
        (refused.err(), calls(), attached().contains(bdf))
    };
    assert_eq!(
        attach(Some(&session)),
        (Some(SpdkAttachError::KernelBinding), vec![], false),
        "premise: the session's entry reaches the driver check"
    );
    let rewrites = [
        (
            "another volume",
            NvmeBinding {
                volume: "vol-0fedcba9876543210".into(),
                ..session.clone()
            },
            AdmissionError::Volume,
        ),
        (
            "another capacity",
            NvmeBinding {
                capacity: session.capacity * 2,
                ..session.clone()
            },
            AdmissionError::Binding,
        ),
    ];
    for (name, rewritten, admission) in rewrites {
        let mut file = setup.lock.mappings().unwrap();
        file.nvme = Some(rewritten);
        file.write(&setup.state.join("mappings")).unwrap();
        assert_eq!(
            attach(Some(&session)),
            (Some(SpdkAttachError::Authority(admission)), vec![], false),
            "{name}"
        );
        if name == "another capacity" {
            assert_eq!(
                attach(None),
                (Some(SpdkAttachError::KernelBinding), vec![], false),
                "control: the plain attach admits the rewritten entry"
            );
        }
    }
}

/// When the claim names the mapped entry in the host's lock directory, `attach_mapped` connects under the claim's
/// lock, and the driver holds that lock until its detach.
#[test]
fn a_mapped_attach_handed_the_held_claim_of_its_entry_attaches_and_holds_the_lock_until_detach() {
    use crate::storage::device::DeviceClaim;
    let bdf = "0000:ae:01.1";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    let pair = crate::failover::assignment_tests::record().pair();
    SCRIPT.with_borrow_mut(|script| script.feature_host_id = pair.exhid.bytes());
    let session = setup.lock.mappings().unwrap().nvme.unwrap();
    let host = setup.host().clone();
    let locks = host.under_root(Path::new(DEVICE_LOCKS));
    let second = || {
        DeviceLock::acquire(&locks, bdf)
            .map(drop)
            .map_err(|error| error.kind())
    };
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let claim = DeviceClaim::acquire(&host, &session).unwrap();
    assert_eq!(
        second(),
        Err(std::io::ErrorKind::WouldBlock),
        "premise: the claim holds the entry's lock"
    );
    let attach = SpdkDisk::<Scripted>::attach_mapped(
        &host,
        &setup.lock,
        &crate::bind::authority_tests::Placement,
        &mut registration,
        CONFIG,
        (Some(limits), &session, Some(claim)),
    );
    let disk = match attach {
        Ok(disk) => disk,
        Err(refused) => panic!("the claim of the mapped entry attaches: {refused:?}"),
    };
    assert_eq!(calls(), EBS_ATTACH, "the native calls of a plain attach");
    assert!(attached().contains(bdf));
    assert_eq!(
        second(),
        Err(std::io::ErrorKind::WouldBlock),
        "the running driver holds the claim's lock"
    );
    stop(disk, registration);
    let released = device_acquired_once_free(&locks, bdf);
    assert_eq!(
        released.map(drop).map_err(|error| error.kind()),
        Ok(()),
        "the detach released the lock"
    );
    assert!(!attached().contains(bdf));
}

/// When the record specifies an `InstanceMark`, `attach_mapped` requires a supplied `DeviceClaim` to carry that
/// mark before connecting.
#[test]
fn a_mapped_attach_holds_the_mark_of_a_handed_claim_to_the_record_s_mark_ahead_of_its_connect() {
    use super::withheld_tests::{MARK, record_mark, stamp_mark};
    use crate::bind::InstanceMark;
    use crate::failover::admission::AdmissionError;
    use crate::storage::device::DeviceClaim;
    let other = MARK + 1;
    let rows = [
        ("0000:af:0b.0", "no mark stated", true, other, None, true),
        (
            "0000:af:0b.1",
            "another mark stated",
            true,
            other,
            Some(other),
            true,
        ),
        (
            "0000:af:0b.2",
            "the recorded mark stated",
            true,
            MARK,
            Some(MARK),
            false,
        ),
        (
            "0000:af:0b.3",
            "a record of format 4",
            false,
            other,
            None,
            false,
        ),
        (
            "0000:af:0b.4",
            "no mark stated over the recorded function",
            true,
            MARK,
            None,
            true,
        ),
    ];
    for (bdf, what, marked, shown, stated, refused) in rows {
        let setup = recorded_serving_attach(bdf);
        if marked {
            record_mark(&setup.state, MARK);
        }
        let session = setup.lock.mappings().unwrap().nvme.unwrap();
        let host = setup.host().clone();
        stamp_mark(&host, bdf, shown);
        let locks = host.under_root(Path::new(DEVICE_LOCKS));
        let free = || DeviceLock::acquire(&locks, bdf).is_ok();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
        let stated = stated.map(InstanceMark::of);
        let claim = DeviceClaim::acquire_marked(&host, &session, stated).unwrap();
        let attach = SpdkDisk::<Scripted>::attach_mapped(
            &host,
            &setup.lock,
            &crate::bind::authority_tests::Placement,
            &mut registration,
            CONFIG,
            (Some(limits), &session, Some(claim)),
        );
        match attach {
            Err(error) => {
                let binding = SpdkAttachError::Authority(AdmissionError::Binding);
                assert_eq!((error, refused), (binding, true), "{what}");
                assert_eq!(calls(), Vec::<Call>::new(), "{what}: the native calls");
                assert!(!attached().contains(bdf), "{what}");
                assert!(
                    device_acquired_once_free(&locks, bdf).is_ok(),
                    "{what}: the refusal released the claim's lock"
                );
            }
            Ok(disk) => {
                assert!(!refused, "{what}: attached, {:?}", calls());
                assert_eq!(calls(), EBS_ATTACH, "{what}");
                assert!(!free(), "{what}: the driver holds the claim's lock");
                stop(disk, registration);
            }
        }
    }
}

/// The instance mark can change while a `DeviceClaim` holds the address's lock. When the record states a mark,
/// `attach_mapped` reads the mark again under that lock and returns `Identity(IdentityPart::Instance)` for
/// another mark or none before any native call.
#[test]
fn a_mapped_attach_refuses_a_function_whose_mark_changed_behind_its_handed_claim_ahead_of_its_connect()
 {
    use super::withheld_tests::{MARK, record_mark, stamp_mark};
    use crate::bind::{INSTANCE_MARK, InstanceMark};
    use crate::storage::device::DeviceClaim;
    let other = format!("{}\n", MARK + 1);
    let rows = [
        ("0000:af:0c.0", "another mark", &*other, true),
        ("0000:af:0c.1", "an unreadable mark", "none\n", true),
        (
            "0000:af:0c.2",
            "the recorded mark",
            &*format!("{MARK}\n"),
            false,
        ),
    ];
    for (bdf, what, behind, refused) in rows {
        let setup = recorded_serving_attach(bdf);
        record_mark(&setup.state, MARK);
        let session = setup.lock.mappings().unwrap().nvme.unwrap();
        let host = setup.host().clone();
        stamp_mark(&host, bdf, MARK);
        let pair = host.pci_id(bdf);
        let stated = Some(InstanceMark::of(MARK));
        let claim = DeviceClaim::acquire_marked(&host, &session, stated).unwrap();
        std::fs::write(host.pci(bdf).join(INSTANCE_MARK), behind).unwrap();
        assert_eq!(host.pci_id(bdf), pair, "{what}: the PCI pair stays");
        let locks = host.under_root(Path::new(DEVICE_LOCKS));
        let free = || DeviceLock::acquire(&locks, bdf).is_ok();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
        let attach = SpdkDisk::<Scripted>::attach_mapped(
            &host,
            &setup.lock,
            &crate::bind::authority_tests::Placement,
            &mut registration,
            CONFIG,
            (Some(limits), &session, Some(claim)),
        );
        match attach {
            Err(error) => {
                let instance = SpdkAttachError::Identity(IdentityPart::Instance);
                assert_eq!((error, refused), (instance, true), "{what}");
                assert_eq!(calls(), Vec::<Call>::new(), "{what}: the native calls");
                assert!(!attached().contains(bdf), "{what}");
                assert!(
                    device_acquired_once_free(&locks, bdf).is_ok(),
                    "{what}: the refusal released the claim's lock"
                );
            }
            Ok(disk) => {
                assert!(!refused, "{what}: attached, {:?}", calls());
                assert_eq!(calls(), EBS_ATTACH, "{what}");
                assert!(!free(), "{what}: the driver holds the claim's lock");
                stop(disk, registration);
            }
        }
    }
}

#[test]
fn a_restart_attach_holds_the_function_at_the_recorded_address_to_the_record_s_mark_ahead_of_its_connect()
 {
    use super::withheld_tests::{MARK, record_mark};
    let other = format!("{}\n", MARK + 1);
    let rows = [
        ("0000:af:0a.0", "another volume", true, &*other, true),
        ("0000:af:0a.1", "an unreadable mark", true, "none\n", true),
        (
            "0000:af:0a.2",
            "the recorded mark",
            true,
            &*format!("{MARK}\n"),
            false,
        ),
        (
            "0000:af:0a.3",
            "a record of format 4",
            false,
            &*other,
            false,
        ),
    ];
    for (bdf, what, marked, shown, refused) in rows {
        let setup = recorded_serving_attach(bdf);
        if marked {
            record_mark(&setup.state, MARK);
        }
        let function = setup.host().pci(bdf);
        std::fs::write(function.join(crate::bind::INSTANCE_MARK), shown).unwrap();
        let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
        let free = || DeviceLock::acquire(&locks, bdf).is_ok();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let attach = SpdkDisk::<Scripted>::attach_restart(
            setup.host(),
            &setup.lock,
            &mut registration,
            CONFIG,
            crate::failover::assignment_tests::record(),
            crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        );
        match attach {
            Err(error) => {
                let instance = SpdkAttachError::Identity(IdentityPart::Instance);
                assert_eq!((error, refused), (instance, true), "{what}");
                assert_eq!(calls(), Vec::<Call>::new(), "{what}: the native calls");
                assert!(!attached().contains(bdf), "{what}");
                assert!(
                    device_acquired_once_free(&locks, bdf).is_ok(),
                    "{what}: the refusal released the device lock"
                );
            }
            Ok(disk) => {
                assert!(!refused, "{what}: attached, {:?}", calls());
                assert_eq!(calls(), EBS_ATTACH, "{what}");
                assert!(!free(), "{what}: the driver holds the device lock");
                stop(disk, registration);
            }
        }
    }
}

#[test]
fn a_mapped_attach_of_a_reserving_kind_with_no_limits_refuses_before_any_native_call() {
    let bdf = "0000:ae:01.2";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    let pair = crate::failover::assignment_tests::record().pair();
    SCRIPT.with_borrow_mut(|script| script.feature_host_id = pair.exhid.bytes());
    let session = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(session.kind, DeviceKind::Ebs, "premise: a reserving kind");
    let host = setup.host().clone();
    let locks = host.under_root(Path::new(DEVICE_LOCKS));
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let refused = SpdkDisk::<Scripted>::attach_mapped(
        &host,
        &setup.lock,
        &crate::bind::authority_tests::Placement,
        &mut registration,
        CONFIG,
        (None, &session, None),
    );
    assert_eq!(
        (refused.err(), calls(), attached().contains(bdf)),
        (Some(SpdkAttachError::ReservationLimits), vec![], false)
    );
    assert!(
        DeviceLock::acquire(&locks, bdf).is_ok(),
        "the refusal left the device lock free"
    );
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let attach = SpdkDisk::<Scripted>::attach_mapped(
        &host,
        &setup.lock,
        &crate::bind::authority_tests::Placement,
        &mut registration,
        CONFIG,
        (Some(limits), &session, None),
    );
    let disk = match attach {
        Ok(disk) => disk,
        Err(refused) => panic!("control: the entry attaches with its limits: {refused:?}"),
    };
    assert_eq!(
        calls(),
        EBS_ATTACH,
        "control: the native calls of a plain attach"
    );
    stop(disk, registration);
}

/// The test holds the mapped entry's device lock across `attach_mapped`, so an attempt to acquire that lock before
/// claim validation returns `DeviceLock`.
#[test]
fn a_mapped_attach_handed_the_claim_of_another_address_refuses_binding_before_any_native_call() {
    use crate::failover::admission::AdmissionError;
    use crate::storage::device::DeviceClaim;
    let setup = crate::bind::authority_tests::Setup::new();
    let bdf = "0000:af:1f.5";
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().bdf = bdf.into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let session = setup.lock.mappings().unwrap().nvme.unwrap();
    let host = setup.host().clone();
    bind_driver(&host, bdf, crate::bind::VFIO);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let other = NvmeBinding {
        bdf: "0000:af:1f.6".into(),
        ..session.clone()
    };
    // The claim holds the pair the host shows at its address, so the other address shows a function too.
    bind_driver(&host, &other.bdf, crate::bind::VFIO);
    let claim = DeviceClaim::acquire(&host, &other).unwrap();
    let held = DeviceLock::acquire(&host.under_root(Path::new(DEVICE_LOCKS)), bdf).unwrap();
    SCRIPT.take();
    let refused = SpdkDisk::<Scripted>::attach_mapped(
        &host,
        &setup.lock,
        &crate::bind::authority_tests::Placement,
        &mut registration,
        CONFIG,
        (Some(limits), &session, Some(claim)),
    );
    assert_eq!(
        (refused.err(), calls(), attached().contains(bdf)),
        (
            Some(SpdkAttachError::Authority(AdmissionError::Binding)),
            vec![],
            false
        )
    );
    drop(held);
}

/// The test holds the mapped entry's device lock in the attach's lock directory across `attach_mapped`, so an attempt
/// to acquire that lock before claim validation returns `DeviceLock`.
#[test]
fn a_mapped_attach_handed_a_claim_of_another_lock_directory_refuses_binding_before_any_native_call()
{
    use crate::failover::admission::AdmissionError;
    use crate::storage::device::DeviceClaim;
    let setup = crate::bind::authority_tests::Setup::new();
    let elsewhere = crate::bind::authority_tests::Setup::new();
    let bdf = "0000:af:1f.4";
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().bdf = bdf.into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let session = setup.lock.mappings().unwrap().nvme.unwrap();
    let host = setup.host().clone();
    assert_ne!(
        elsewhere
            .host()
            .under_root(std::path::Path::new(crate::bind::DEVICE_LOCKS)),
        host.under_root(std::path::Path::new(crate::bind::DEVICE_LOCKS)),
        "premise: two lock directories"
    );
    bind_driver(&host, bdf, crate::bind::VFIO);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    // The claim holds the pair its own host shows at the address.
    bind_driver(elsewhere.host(), bdf, crate::bind::VFIO);
    let claim = DeviceClaim::acquire(elsewhere.host(), &session).unwrap();
    let held = DeviceLock::acquire(&host.under_root(Path::new(DEVICE_LOCKS)), bdf).unwrap();
    SCRIPT.take();
    let refused = SpdkDisk::<Scripted>::attach_mapped(
        &host,
        &setup.lock,
        &crate::bind::authority_tests::Placement,
        &mut registration,
        CONFIG,
        (Some(limits), &session, Some(claim)),
    );
    assert_eq!(
        (refused.err(), calls(), attached().contains(bdf)),
        (
            Some(SpdkAttachError::Authority(AdmissionError::Binding)),
            vec![],
            false
        )
    );
    drop(held);
}
