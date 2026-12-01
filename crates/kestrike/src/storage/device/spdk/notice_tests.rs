//! Namespace change notices that an attach's admin polls serve, over the scripted native double.

use std::collections::HashSet;
use std::path::Path;
use std::ptr::NonNull;

use spdk_sys as sys;

use super::super::acceptance::DeviceAcceptance;
use super::super::disk::{CommandToken, Disk, DmaRange};
use super::super::geometry::DeviceRange;
use super::super::identify::AttachFacts;
use super::super::identify_tests::{SERIAL, padded};
use super::attach_tests::{CONFIG, bind_driver, own, script_controller, stop};
use super::checks::IdentityPart;
use super::disk::{HostIdFailure, SpdkAttachError, SpdkConfig, SpdkDisk, attached};
use super::disk_tests::{
    Answer, Call, Notices, SCRIPT, Script, Scripted, calls, notice_at_next_admin_poll,
};
use super::limits::NamespaceFacts;
use super::native::{Native, Spdk};
use crate::bind::authority_tests::Setup;
use crate::bind::{DEVICE_LOCKS, DeviceKind, DeviceLock};
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::{Provenance, ReservationLimits};

/// The serial an operator states for an instance storage device.
const STATED: &str = "AWS1F2E3D4C5B6A7980";

type Change = (&'static str, fn(&mut Script));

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
    attach_with(setup, registration, CONFIG)
}

fn attach_with<'l>(
    setup: &'l Setup,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    SpdkDisk::<Scripted>::attach_without_authority(
        setup.host(),
        &setup.lock,
        registration,
        config,
        own(),
        ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
}

fn free(setup: &Setup, bdf: &str) -> bool {
    let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
    !attached().contains(bdf) && DeviceLock::acquire(&locks, bdf).is_ok()
}

const READS: [Call; 4] = [
    Call::ControllerData,
    Call::ActiveNamespace,
    Call::Namespace,
    Call::NamespaceFacts,
];

fn names_the_connected_controller(wanted: &[Call]) -> bool {
    let log = calls();
    SCRIPT.with_borrow(|script| {
        let connected = script.connected_ctrlr;
        let mut named =
            (log.iter().zip(&script.handles)).filter(|&(call, _)| wanted.contains(call));
        connected.is_some() && named.all(|(_, &handle)| Some(handle) == connected)
    })
}

#[test]
fn the_connect_of_an_attach_of_each_kind_carries_the_changed_namespace_list_option() {
    let kinds = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];
    let entries = ["qualification", "fresh", "restart"];
    let each = |kind| entries.iter().map(move |&entry| (kind, entry));
    for (index, (kind, entry)) in kinds.into_iter().flat_map(each).enumerate() {
        let bdf = format!("0000:cf:{:02x}.{}", index / 8, index % 8);
        let setup = recorded(kind, &bdf);
        let record = crate::failover::assignment_tests::record();
        if entry != "qualification" {
            SCRIPT.with_borrow_mut(|script| script.feature_host_id = record.pair().exhid.bytes());
        }
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
        let attached = match entry {
            "fresh" => SpdkDisk::<Scripted>::attach(
                setup.host(),
                &setup.lock,
                &crate::bind::authority_tests::Placement,
                &mut registration,
                CONFIG,
                limits,
            ),
            "restart" => SpdkDisk::<Scripted>::attach_restart(
                setup.host(),
                &setup.lock,
                &mut registration,
                CONFIG,
                record,
                limits,
            ),
            _ => attach(&setup, &mut registration),
        };
        assert_eq!(
            calls()[..2],
            [Call::ConnectOptions, Call::Connect],
            "{kind} {entry}"
        );
        assert_eq!(
            SCRIPT.with_borrow(|script| script.connected_list_option),
            Some(1),
            "{kind} {entry}"
        );
        match (kind, attached) {
            (DeviceKind::Ebs, Ok(disk)) => {
                let log = calls();
                let count = |wanted| log.iter().filter(|&&call| call == wanted).count();
                assert_eq!(
                    (
                        count(Call::GetFeature),
                        count(Call::Admin),
                        count(Call::ControllerData),
                        count(Call::Namespace),
                        count(Call::NamespaceFacts)
                    ),
                    (1, 1, 2, 2, 2),
                    "{kind} {entry}: {log:?}"
                );
                let admin = log.iter().position(|&call| call == Call::Admin).unwrap();
                assert_eq!(
                    log[admin + 1..admin + 6],
                    [
                        Call::ControllerData,
                        Call::ActiveNamespace,
                        Call::Namespace,
                        Call::NamespaceData,
                        Call::NamespaceFacts
                    ],
                    "{kind} {entry}: {log:?}"
                );
                stop(disk, registration);
            }
            (DeviceKind::Nvme | DeviceKind::Hdd, Err(SpdkAttachError::Unsupplied(_))) => {
                let log = calls();
                let count = |wanted| log.iter().filter(|&&call| call == wanted).count();
                assert_eq!(
                    (
                        count(Call::GetFeature),
                        count(Call::Admin),
                        count(Call::ControllerData)
                    ),
                    (0, 0, 1),
                    "{kind} {entry}: {log:?}"
                );
            }
            (kind, other) => panic!("{kind} {entry}: {other:?}"),
        }
        assert!(free(&setup, &bdf), "{kind} {entry}");
    }
}

/// When `disable_read_changed_ns_list_log_page` is 0 at connect, `Scripted` counts a list read. It counts a write to
/// the freed list only when [`Script::list_held`] is set.
#[test]
fn a_connect_with_the_option_clear_reads_the_list_and_a_held_read_writes_into_the_freed_list() {
    for held in [true, false] {
        SCRIPT.take();
        script_controller(SERIAL, 9);
        SCRIPT.with_borrow_mut(|script| script.list_held = held);
        let mut opts = sys::spdk_nvme_ctrlr_opts {
            disable_read_changed_ns_list_log_page: 1,
            ..Default::default()
        };
        let trid = sys::spdk_nvme_transport_id::default();
        notice_at_next_admin_poll(|_| {});
        // SAFETY: `opts` and `trid` are valid, sized structures, and `Scripted::process_admin_completions` receives the
        // opaque handle returned by `Scripted::connect`.
        let polled = unsafe {
            Scripted::connect_options(&mut opts, Some(*b"persisted-exhid!"));
            let ctrlr = Scripted::connect(&trid, &opts);
            Scripted::process_admin_completions(ctrlr)
        };
        assert_eq!(polled, 1, "held {held}");
        assert_eq!(opts.disable_read_changed_ns_list_log_page, 0, "held {held}");
        assert_eq!(
            SCRIPT.with_borrow(|script| (script.connected_list_option, script.notices)),
            (
                Some(0),
                Notices {
                    served: 1,
                    list_reads: 1,
                    freed_writes: u32::from(held),
                }
            ),
            "held {held}"
        );
    }
}

/// The `io_queue_requests` default a notice sets, distinct from the 4096 the noticed attaches start with.
const NOTICED_REQUESTS: u32 = 8192;
const START_REQUESTS: u32 = 4096;

/// With `Some(change)`, the script holds list reads. At the next admin poll, the notice applies `change` before
/// setting `default_requests` to [`NOTICED_REQUESTS`].
fn accepted_ebs(bdf: &str, change: Option<fn(&mut Script)>, prepare: fn(&mut Script)) -> Accepted {
    let setup = recorded(DeviceKind::Ebs, bdf);
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().nsid = 2;
    mappings.write(&setup.state.join("mappings")).unwrap();
    SCRIPT.with_borrow_mut(|script| {
        script.list_namespaces(&[2], 2);
        prepare(script);
    });
    if let Some(change) = change {
        SCRIPT.with_borrow_mut(|script| script.list_held = true);
        notice_at_next_admin_poll(move |script| {
            change(script);
            script.default_requests = NOTICED_REQUESTS;
        });
    }
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    let mut disk = attach(&setup, &mut registration).unwrap();
    assert!(names_the_connected_controller(&READS));
    assert!(names_the_connected_controller(&[Call::AllocQpair]));
    let facts = disk.attach_facts().unwrap().clone();
    let record = disk.acceptance().clone();
    let (log, handles, notices, option, allocated, lookups, answers) =
        SCRIPT.with_borrow(|script| {
            (
                calls(),
                script.handles.clone(),
                script.notices,
                script.connected_list_option,
                script.allocated,
                script.lookups.clone(),
                script.answers.clone(),
            )
        });
    disk.mark_verified(memory);
    let device = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: `Scripted` records the payload address and never touches `memory`.
    unsafe { disk.submit_read(CommandToken::from_raw(0), device, memory) }.unwrap();
    let submitted = SCRIPT.with_borrow(|script| script.submits[0].ns);
    stop(disk, registration);
    assert!(free(&setup, bdf));
    let read: Vec<usize> = (log.iter().zip(&handles))
        .filter(|&(&call, _)| call == Call::NamespaceData)
        .map(|(_, &handle)| handle)
        .collect();
    let polled = (answers.iter())
        .filter(|&&(at, _)| log[at] == Call::Admin)
        .map(|&(_, answer)| answer)
        .collect();
    Accepted {
        facts,
        record,
        notices,
        option,
        allocated,
        lookups,
        polled,
        kept_second: read.len() == 2 && submitted == read[1] && read[0] != read[1],
        log,
    }
}

struct Accepted {
    facts: AttachFacts,
    record: DeviceAcceptance,
    log: Vec<Call>,
    notices: Notices,
    option: Option<u8>,
    allocated: Option<(u32, u32, bool)>,
    lookups: Vec<u32>,
    polled: Vec<Answer>,
    kept_second: bool,
}

#[test]
fn an_ebs_attach_under_a_notice_that_keeps_its_namespace_ends_with_the_record_of_the_attach_without_it()
 {
    let bdf = "0000:cd:02.0";
    let quiet = accepted_ebs(bdf, None, |_| {});
    assert_eq!(quiet.notices, Notices::default());
    assert_eq!(quiet.allocated, Some((256, 8, true)));
    assert_eq!(quiet.lookups, [2, 2]);
    assert_eq!(quiet.polled, [Answer::Rc(1)]);
    assert!(quiet.kept_second);
    let started = accepted_ebs(bdf, None, |script| {
        script.default_requests = START_REQUESTS;
    });
    assert_eq!(started.allocated, Some((256, START_REQUESTS, true)));
    let split = accepted_ebs(bdf, None, |script| {
        script.default_requests = 16;
        script.facts.as_mut().unwrap().boundary = 256;
    });
    assert_eq!(split.allocated, Some((256, 24, true)));
    let second_read = |walk: usize| {
        let mut calls = vec![Call::GetFeature, Call::Admin, Call::ControllerData];
        calls.extend(std::iter::repeat_n(Call::ActiveNamespace, walk));
        calls.extend([
            Call::Namespace,
            Call::NamespaceData,
            Call::NamespaceFacts,
            Call::AllocQpair,
            Call::RegisterTimeout,
        ]);
        calls
    };
    assert!(quiet.log.ends_with(&second_read(1)), "{:?}", quiet.log);
    let changes: [(Change, usize); 2] = [
        (("alone", |_| {}), 1),
        (
            (
                "with another ID added ahead of the recorded one",
                |script| {
                    script.list_namespaces(&[1, 2], 2);
                },
            ),
            2,
        ),
    ];
    for ((name, change), walk) in changes {
        let noticed = accepted_ebs(bdf, Some(change), |script| {
            script.default_requests = START_REQUESTS;
        });
        assert_eq!(noticed.option, Some(1), "{name}");
        assert_eq!(
            noticed.notices,
            Notices {
                served: 1,
                list_reads: 0,
                freed_writes: 0,
            },
            "{name}"
        );
        assert_eq!(noticed.facts, quiet.facts, "{name}");
        assert_eq!(noticed.record, quiet.record, "{name}");
        assert_eq!(
            noticed.allocated,
            Some((256, NOTICED_REQUESTS, true)),
            "{name}"
        );
        assert_eq!(noticed.lookups, [2, 2], "{name}");
        assert_eq!(noticed.polled, [Answer::Rc(2)], "{name}");
        assert!(noticed.kept_second, "{name}");
        let first = quiet.log.len() - second_read(1).len();
        assert_eq!(noticed.log[..first], quiet.log[..first], "{name}");
        assert_eq!(noticed.log[first..], second_read(walk), "{name}");
    }
}

type Refusal = (&'static str, usize, fn(&mut Script));

#[test]
fn an_ebs_attach_refuses_a_namespace_a_notice_changed_and_detaches_before_the_qpair() {
    let changes: [Refusal; 17] = [
        ("the ID leaves the active list", 1, |script| {
            script.list_namespaces(&[2], 2);
        }),
        ("the namespace departs as SPDK leaves it", 1, |script| {
            script.list_namespaces(&[], 2);
            **script.namespace_data.as_mut().unwrap() = sys::spdk_nvme_ns_data::default();
            script.facts.as_mut().unwrap().active = false;
        }),
        ("the lookup answers null", 1, |script| {
            script.no_namespace = true
        }),
        ("the sector count changes", 1, |script| {
            let facts = script.facts.as_mut().unwrap();
            facts.sectors *= 2;
            let data = script.namespace_data.as_mut().unwrap();
            data.nsze *= 2;
            data.ncap *= 2;
        }),
        (
            "one Identify byte changes at the same geometry",
            1,
            |script| {
                script.namespace_data.as_mut().unwrap().nguid[0] ^= 1;
            },
        ),
        ("the facts read zero", 2, |script| {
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
        ("the Native contract's null controller data", 1, |script| {
            script.controller = None
        }),
        ("the Native contract's null namespace data", 1, |script| {
            script.namespace_data = None;
        }),
        ("the maximum transfer alone halves", 2, |script| {
            script.facts.as_mut().unwrap().max_transfer /= 2;
        }),
        ("the boundary alone changes", 2, |script| {
            script.facts.as_mut().unwrap().boundary = 256;
        }),
        ("the active flag alone clears", 2, |script| {
            script.facts.as_mut().unwrap().active = false;
        }),
        ("the sector size alone changes", 2, |script| {
            script.facts.as_mut().unwrap().sector_size = 4096;
        }),
        ("the facts' sector count alone changes", 2, |script| {
            script.facts.as_mut().unwrap().sectors += 1;
        }),
        ("the metadata size alone changes", 2, |script| {
            script.facts.as_mut().unwrap().metadata_size = 8;
        }),
        ("the protection type alone changes", 2, |script| {
            script.facts.as_mut().unwrap().protection_type = 1;
        }),
        ("the queue size alone changes", 2, |script| {
            script.facts.as_mut().unwrap().max_queue_size = 128;
        }),
        ("one controller Identify byte alone changes", 1, |script| {
            script.controller.as_mut().unwrap().fr[0] ^= 1;
        }),
    ];
    let mut wrong = Vec::new();
    for (index, (name, facts_reads, change)) in changes.into_iter().enumerate() {
        let bdf = format!("0000:ce:{:02x}.{}", index / 8, index % 8);
        let setup = recorded(DeviceKind::Ebs, &bdf);
        SCRIPT.with_borrow_mut(|script| {
            script.list_namespaces(&[1], 2);
            script.list_held = true;
        });
        notice_at_next_admin_poll(change);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let refused = attach(&setup, &mut registration).err();
        let (log, notices) = SCRIPT.with_borrow(|script| (calls(), script.notices));
        let admin = log.iter().position(|&call| call == Call::Admin);
        let held = [
            refused == Some(SpdkAttachError::Identity(IdentityPart::Namespace)),
            names_the_connected_controller(&READS),
            names_the_connected_controller(&[Call::Detach]),
            admin.map(|at| log[at + 1]) == Some(Call::ControllerData),
            log.last() == Some(&Call::Detach),
            log.iter().filter(|&&call| call == Call::Detach).count() == 1,
            log.iter()
                .filter(|&&call| call == Call::NamespaceFacts)
                .count()
                == facts_reads,
            !log.contains(&Call::AllocQpair),
            notices.served == 1 && notices.list_reads == 0,
            free(&setup, &bdf),
        ];
        if held.contains(&false) {
            let checks = [
                "refused as Namespace",
                "reads name the connected controller",
                "the detach names the connected controller",
                "second read behind the poll",
                "detach last",
                "one detach",
                "facts reads",
                "no qpair",
                "one notice, no list read",
                "address free",
            ];
            let failed: Vec<_> = (checks.iter().zip(held))
                .filter(|&(_, held)| !held)
                .map(|(check, _)| *check)
                .collect();
            wrong.push(format!(
                "{name}: {failed:?} {refused:?} {log:?} {notices:?}"
            ));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

type Arm = (
    &'static str,
    fn(fn(&mut Script)),
    (SpdkAttachError, &'static [i32], usize, bool),
);

#[test]
fn an_ebs_attach_reads_the_namespace_again_behind_the_last_poll_of_a_two_poll_wait() {
    let changed: fn(&mut Script) = |script| {
        script.namespace_data.as_mut().unwrap().nguid[0] ^= 1;
    };
    let config = SpdkConfig {
        timeout_admin_us: 3_600_000_000,
        ..CONFIG
    };
    let arms: [Arm; 8] = [
        (
            "one poll completes the reply, serves the change and answers zero",
            |change| {
                SCRIPT.with_borrow_mut(|script| script.admin_rc.extend([0, -libc::EIO]));
                notice_at_next_admin_poll(change);
            },
            (
                SpdkAttachError::Identity(IdentityPart::Namespace),
                &[0],
                1,
                true,
            ),
        ),
        (
            "the first poll reaps the notice alone and the second completes",
            |change| {
                SCRIPT.with_borrow_mut(|script| {
                    script.feature_held = true;
                    script.admin_rc.extend([1, 1, -libc::EIO]);
                });
                notice_at_next_admin_poll(move |script| {
                    change(script);
                    script.feature_held = false;
                });
            },
            (
                SpdkAttachError::Identity(IdentityPart::Namespace),
                &[1, 1],
                1,
                true,
            ),
        ),
        (
            "the second poll completes the reply and answers zero",
            |change| {
                SCRIPT.with_borrow_mut(|script| {
                    script.feature_held = true;
                    script.admin_rc.extend([0, 0, -libc::EIO]);
                });
                notice_at_next_admin_poll(move |script| {
                    change(script);
                    script.feature_held = false;
                });
            },
            (
                SpdkAttachError::Identity(IdentityPart::Namespace),
                &[0, 0],
                1,
                true,
            ),
        ),
        (
            "the first poll serves the change and the second completes",
            |change| {
                SCRIPT.with_borrow_mut(|script| {
                    script.feature_held = true;
                    script.admin_rc.extend([0, 1, -libc::EIO]);
                });
                notice_at_next_admin_poll(move |script| {
                    change(script);
                    script.feature_held = false;
                });
            },
            (
                SpdkAttachError::Identity(IdentityPart::Namespace),
                &[0, 1],
                1,
                true,
            ),
        ),
        (
            "the completing second poll serves the change",
            |change| {
                SCRIPT.with_borrow_mut(|script| {
                    script.feature_held = true;
                    script.admin_rc.extend([0, 1, -libc::EIO]);
                    script.polling = Some(Box::new(move || {
                        SCRIPT.with_borrow_mut(|script| script.feature_held = false);
                        notice_at_next_admin_poll(change);
                    }));
                });
            },
            (
                SpdkAttachError::Identity(IdentityPart::Namespace),
                &[0, 1],
                2,
                true,
            ),
        ),
        (
            "a failed poll serves the change",
            |change| {
                SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
                notice_at_next_admin_poll(change);
            },
            (
                SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Poll(-libc::ENXIO)),
                &[-libc::ENXIO],
                1,
                false,
            ),
        ),
        (
            "the poll that completes an error status serves the change",
            |change| {
                SCRIPT.with_borrow_mut(|script| script.feature_status = 4);
                notice_at_next_admin_poll(change);
            },
            (
                SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Status(4)),
                &[2],
                1,
                false,
            ),
        ),
        (
            "the poll that completes another host ID serves the change",
            |change| {
                SCRIPT.with_borrow_mut(|script| script.feature_host_id = *b"another-host-id!");
                notice_at_next_admin_poll(change);
            },
            (SpdkAttachError::HostIdMismatch, &[2], 1, false),
        ),
    ];
    for (index, (name, arm, (expected, polls, served_in, reread))) in arms.into_iter().enumerate() {
        let bdf = format!("0000:cd:05.{index}");
        let setup = recorded(DeviceKind::Ebs, &bdf);
        SCRIPT.with_borrow_mut(|script| script.list_held = true);
        arm(changed);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let refused = attach_with(&setup, &mut registration, config).err();
        let (log, notices, answers) =
            SCRIPT.with_borrow(|script| (calls(), script.notices, script.answers.clone()));
        let polled: Vec<Answer> = (answers.iter())
            .filter(|&&(at, _)| log[at] == Call::Admin)
            .map(|&(_, answer)| answer)
            .collect();
        let polls: Vec<Answer> = polls.iter().map(|&rc| Answer::Rc(rc)).collect();
        let count = |wanted| log.iter().filter(|&&call| call == wanted).count();
        let last_admin = log.iter().rposition(|&call| call == Call::Admin);
        let behind_last = last_admin.map(|at| log[at + 1]) == Some(Call::ControllerData);
        let second_read: &[Call] = if reread {
            &[
                Call::ControllerData,
                Call::ActiveNamespace,
                Call::Namespace,
                Call::NamespaceData,
                Call::Detach,
            ]
        } else {
            &[Call::Detach]
        };
        let tail = last_admin.map(|at| &log[at + 1..]);
        assert_eq!(tail, Some(second_read), "{name}: {log:?}");
        assert_eq!(refused, Some(expected), "{name}: {log:?}");
        assert_eq!(polled, polls, "{name}: {log:?}");
        assert_eq!(
            count(Call::ControllerData),
            1 + usize::from(reread),
            "{name}: {log:?}"
        );
        assert_eq!(behind_last, reread, "{name}: {log:?}");
        assert!(!log.contains(&Call::AllocQpair), "{name}");
        assert_eq!(log.last(), Some(&Call::Detach), "{name}");
        assert_eq!(count(Call::Detach), 1, "{name}: {log:?}");
        assert!(names_the_connected_controller(&[Call::Detach]), "{name}");
        assert_eq!(
            SCRIPT.with_borrow(|script| script.noticed_in.clone()),
            [served_in],
            "{name}"
        );
        assert_eq!(
            notices,
            Notices {
                served: 1,
                list_reads: 0,
                freed_writes: 0,
            },
            "{name}"
        );
        assert!(free(&setup, &bdf), "{name}");
    }
}

#[test]
fn an_inspection_connects_with_the_option_and_zero_identifier_fields_and_reads_its_namespace_once()
{
    let bdf = "0000:cd:06.0";
    let setup = recorded(DeviceKind::Ebs, bdf);
    SCRIPT.with_borrow_mut(|script| {
        script.list_held = true;
        script.default_requests = START_REQUESTS;
    });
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
        ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .unwrap();
    assert_eq!(
        calls(),
        [
            Call::ConnectOptions,
            Call::Connect,
            Call::ControllerData,
            Call::Pci,
            Call::ActiveNamespace,
            Call::Namespace,
            Call::NamespaceData,
            Call::NamespaceFacts,
            Call::AllocQpair,
            Call::RegisterTimeout,
        ]
    );
    let connected = SCRIPT.with_borrow(|script| {
        let extended = script.connected.as_ref().map(|(extended, _)| *extended);
        (
            script.connected_list_option,
            script.connected_host_id,
            extended,
            script.lookups.clone(),
        )
    });
    assert_eq!(connected, (Some(1), Some([0; 8]), Some([0; 16]), vec![1]));
    assert_eq!(
        SCRIPT.with_borrow(|script| script.allocated),
        Some((256, START_REQUESTS, true))
    );
    notice_at_next_admin_poll(|_| {});
    stop(inspected.into_disk(), registration);
    assert_eq!(
        SCRIPT.with_borrow(|script| script.notices),
        Notices {
            served: 1,
            list_reads: 0,
            freed_writes: 0,
        }
    );
    assert!(free(&setup, bdf));
}

#[test]
fn the_spdk_connect_options_with_no_host_identifier_zero_both_identifier_fields() {
    super::connect_tests::isolated(
        "storage::device::spdk::notice_tests::the_spdk_connect_options_with_no_host_identifier_zero_both_identifier_fields",
        || {
            let mut opts = sys::spdk_nvme_ctrlr_opts {
                host_id: [0xa5; 8],
                extended_host_id: [0xa5; 16],
                ..Default::default()
            };
            // SAFETY: the options structure is writable and fully sized.
            unsafe { Spdk::connect_options(&mut opts, None) };
            assert_eq!((opts.host_id, opts.extended_host_id), ([0; 8], [0; 16]));
            assert_eq!(opts.opts_size, size_of_val(&opts));
        },
    );
}

#[test]
fn the_double_answers_a_distinct_handle_for_every_namespace_id_and_lookup_position() {
    SCRIPT.take();
    script_controller(SERIAL, 9);
    SCRIPT.with_borrow_mut(|script| script.list_namespaces(&[1, 2], 2));
    let ctrlr = NonNull::<sys::spdk_nvme_ctrlr>::dangling().as_ptr();
    // SAFETY: `Scripted::namespace` treats the dangling controller handle as opaque.
    let lookup = |nsid| unsafe { Scripted::namespace(ctrlr, nsid) }.addr();
    let mut handles: Vec<usize> = (0..4097).map(|_| lookup(1)).collect();
    handles.push(lookup(2));
    let distinct: HashSet<usize> = handles.iter().copied().collect();
    assert_eq!(distinct.len(), handles.len());
    assert!(!distinct.contains(&0));
}

#[test]
#[should_panic(
    expected = "`namespace_facts` takes the controller of the last successful namespace lookup"
)]
fn the_double_refuses_a_facts_read_on_another_controller_than_the_lookup_named() {
    SCRIPT.take();
    script_controller(SERIAL, 9);
    let opts = sys::spdk_nvme_ctrlr_opts::default();
    let trid = sys::spdk_nvme_transport_id::default();
    let mut defaults = sys::spdk_nvme_io_qpair_opts::default();
    // SAFETY: `opts` and `trid` are valid, sized structures, and `Scripted` treats each handle as opaque.
    unsafe {
        let ctrlr = Scripted::connect(&trid, &opts);
        let other = Scripted::connect(&trid, &opts);
        assert!(!ctrlr.is_null() && !other.is_null() && ctrlr != other);
        let ns = Scripted::namespace(ctrlr, 1);
        Scripted::namespace_facts(other, ns, &mut defaults);
    }
}

#[test]
#[should_panic(expected = "a notice is served on a recorded connect")]
fn the_double_refuses_a_notice_served_with_no_recorded_connect() {
    SCRIPT.take();
    script_controller(SERIAL, 9);
    notice_at_next_admin_poll(|_| {});
    // SAFETY: `Scripted::process_admin_completions` treats the dangling handle as opaque.
    unsafe { Scripted::process_admin_completions(NonNull::dangling().as_ptr()) };
}
