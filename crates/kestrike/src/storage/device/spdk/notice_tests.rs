//! Namespace change notices that an attach's admin polls serve, over the scripted native double.

use std::path::Path;
use std::ptr::NonNull;
use std::time::Duration;

use spdk_sys as sys;

use super::super::acceptance::DeviceAcceptance;
use super::super::disk::{CommandToken, Disk, DmaRange};
use super::super::geometry::DeviceRange;
use super::super::identify::AttachFacts;
use super::super::identify_tests::{SERIAL, padded};
use super::attach_tests::{CONFIG, bind_driver, on_detach, own, script_controller, stop};
use super::checks::{IdentityPart, ListVerdict};
use super::disk::{HostIdFailure, SpdkAttachError, SpdkConfig, SpdkDisk, attached};
use super::disk_tests::{
    Answer, Call, Notices, SCRIPT, Script, Scripted, advertise_notices, calls,
    notice_at_next_admin_poll, notice_of_at_next_admin_poll, serve_masked_change,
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
    let pair = mappings.nvme.as_ref().unwrap().pci;
    mappings.write(&setup.state.join("mappings")).unwrap();
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    super::attach_tests::stamp_pci(setup.host(), bdf, pair);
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

fn count(log: &[Call], wanted: Call) -> usize {
    log.iter().filter(|&&call| call == wanted).count()
}

fn admin_answers(log: &[Call], answers: &[(usize, Answer)]) -> Vec<Answer> {
    (answers.iter())
        .filter(|&&(at, _)| log[at] == Call::Admin)
        .map(|&(_, answer)| answer)
        .collect()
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
                assert_eq!(
                    (
                        count(&log, Call::GetFeature),
                        count(&log, Call::Admin),
                        count(&log, Call::ControllerData),
                        count(&log, Call::Namespace),
                        count(&log, Call::NamespaceFacts)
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
                assert_eq!(
                    (
                        count(&log, Call::GetFeature),
                        count(&log, Call::Admin),
                        count(&log, Call::ControllerData)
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
    let polled = admin_answers(&log, &answers);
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
            count(&log, Call::Detach) == 1,
            count(&log, Call::NamespaceFacts) == facts_reads,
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
        let polled = admin_answers(&log, &answers);
        let polls: Vec<Answer> = polls.iter().map(|&rc| Answer::Rc(rc)).collect();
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
            count(&log, Call::ControllerData),
            1 + usize::from(reread),
            "{name}: {log:?}"
        );
        assert_eq!(behind_last, reread, "{name}: {log:?}");
        assert!(!log.contains(&Call::AllocQpair), "{name}");
        assert_eq!(log.last(), Some(&Call::Detach), "{name}");
        assert_eq!(count(&log, Call::Detach), 1, "{name}: {log:?}");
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

/// A row of an attach's read of the Changed Namespace List: its name, what is scripted ahead of the attach, the
/// verdict the attach refuses with where it refuses, and the admin polls the attach then made.
type Listed = (&'static str, fn(), Option<ListVerdict>, usize);

/// An attach that can carry an authority resolves a namespace notice that its admin polls may have served, by the
/// driver's own read of the Changed Namespace List behind the confirming Get Features and ahead of the second
/// read of the cache and of the queue pair, with no statistics request made. The first row is the masked change:
/// the Host Identifier poll serves a notice that names another namespace, which changes nothing in SPDK's cache
/// and stands uncleared, and the attach's own namespace then changes. The controller raises no notice for that
/// change, the cache keeps the accepted sector size, and the second read would pass. The list names the namespace,
/// so the attach ends refused, with no second read, no queue pair and no reservation command, and its address
/// free. It ends the same way where the list names every namespace, where the controller fails the read and
/// where SPDK refuses it.
///
/// Behind a list that names another namespace alone, and behind an empty one, the attach goes on, and its native
/// calls are those of the same attach to a controller that advertises no notices with one submit of the list and
/// one admin poll behind the confirmation's poll: one admin round trip more. That quiet controller answers the
/// list's log page with Invalid Log Page and gets no read of it.
#[test]
fn an_attach_resolves_a_notice_of_its_admin_polls_by_the_changed_namespace_list_ahead_of_its_queue_pair()
 {
    const INVALID_FIELD: u16 = 0x0002 << 1;
    const INVALID_LOG_PAGE: u16 = 0x0009 << 1;
    let quiet = {
        let bdf = "0000:cb:01.0";
        let setup = recorded(DeviceKind::Ebs, bdf);
        SCRIPT.with_borrow_mut(|script| script.list_status.push_back(INVALID_LOG_PAGE));
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let disk = attach(&setup, &mut registration).unwrap();
        let log = calls();
        stop(disk, registration);
        assert!(free(&setup, bdf));
        log
    };
    assert_eq!(
        (count(&quiet, Call::ChangedList), count(&quiet, Call::Admin)),
        (0, 1),
        "a controller that advertises no notices gets no read of the list: {quiet:?}"
    );
    let rows: [Listed; 6] = [
        (
            "a notice of another namespace, then a masked change of the attach's own",
            || {
                SCRIPT.with_borrow_mut(|script| {
                    script.polling = Some(Box::new(|| serve_masked_change(&[2])));
                });
            },
            Some(ListVerdict::Named),
            2,
        ),
        (
            "a notice that names every namespace",
            || notice_of_at_next_admin_poll(&[u32::MAX], |_| {}),
            Some(ListVerdict::Every),
            2,
        ),
        (
            "a read the controller fails",
            || SCRIPT.with_borrow_mut(|script| script.list_status.push_back(INVALID_FIELD)),
            Some(ListVerdict::Unread),
            2,
        ),
        (
            "a read SPDK refuses",
            || SCRIPT.with_borrow_mut(|script| script.list_rc.push_back(-libc::ENOMEM)),
            Some(ListVerdict::Unread),
            1,
        ),
        (
            "a notice of another namespace alone",
            || notice_of_at_next_admin_poll(&[2], |_| {}),
            None,
            2,
        ),
        ("no notice", || {}, None, 2),
    ];
    for (index, (name, scripted, refusal, polls)) in rows.into_iter().enumerate() {
        let bdf = format!("0000:cb:02.{index}");
        let setup = recorded(DeviceKind::Ebs, &bdf);
        advertise_notices();
        scripted();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let attached = attach(&setup, &mut registration);
        let log = calls();
        let (sector, commands) = SCRIPT.with_borrow(|script| {
            let sector = script.facts.as_ref().map(|facts| facts.sector_size);
            (sector, script.reservation_calls.len())
        });
        assert_eq!(
            (count(&log, Call::ChangedList), count(&log, Call::Admin)),
            (1, polls),
            "{name}: one read of the list: {log:?}"
        );
        assert!(
            !log.contains(&Call::LogPage) && commands == 0,
            "{name}: no statistics request and no reservation command: {log:?}"
        );
        assert_eq!(sector, Some(512), "{name}: the cache shows no change");
        match (attached, refusal) {
            (Err(error), Some(verdict)) => {
                assert_eq!(error, SpdkAttachError::ChangedList(verdict), "{name}");
                assert!(
                    !log.contains(&Call::AllocQpair)
                        && count(&log, Call::ControllerData) == 1
                        && log.last() == Some(&Call::Detach)
                        && count(&log, Call::Detach) == 1,
                    "{name}: no second read and no queue pair, and the controller detached: {log:?}"
                );
            }
            (Ok(disk), None) => {
                let mut expected = quiet.clone();
                let confirmed = quiet.iter().position(|&call| call == Call::Admin).unwrap();
                expected.splice(
                    confirmed + 1..confirmed + 1,
                    [Call::ChangedList, Call::Admin],
                );
                assert_eq!(log, expected, "{name}: one admin round trip more");
                stop(disk, registration);
            }
            (attached, refusal) => panic!("{name}: {attached:?} where {refusal:?} stands"),
        }
        assert!(free(&setup, &bdf), "{name}");
    }
}

/// A list read that does not answer inside the phase's budget ends the attach refused at the deadline of the
/// phase's admin commands, with the request kept. The scripted controller holds the driver's read of the list.
/// The attach ends with the verdict of an open read, and its rollback runs as for the phase's other timeouts:
/// the read is still outstanding when the detach starts, a detach that returns zero completes it and frees the
/// address, and a detach SPDK refuses leaves the read outstanding and the address attached. No row allocates a
/// queue pair or issues a reservation command.
///
/// The last row holds the budget: the confirmation's poll outlasts the admin timeout, the Get Features
/// completes in it, and the list read, which waits inside the same timeout, is polled once and no more. A read
/// that took a timeout of its own would be polled until that timeout passed.
#[test]
fn an_attach_whose_list_read_stays_open_ends_refused_at_its_admin_deadline_with_the_request_kept() {
    const SPENT: Duration = Duration::from_millis(60);
    let rows: [(&str, i32, u64); 3] = [
        ("a detach that returns zero", 0, 1),
        ("a detach SPDK refuses", -libc::EBUSY, 1),
        ("a confirmation that spent the budget", 0, 50_000),
    ];
    for (index, (name, detach_rc, timeout_admin_us)) in rows.into_iter().enumerate() {
        let bdf = format!("0000:cb:03.{index}");
        let setup = recorded(DeviceKind::Ebs, &bdf);
        advertise_notices();
        let spends = timeout_admin_us > 1;
        SCRIPT.with_borrow_mut(|script| {
            script.driver_list_held = true;
            script.detach.push_back(detach_rc);
            if spends {
                script.polling = Some(Box::new(|| std::thread::sleep(SPENT)));
            }
        });
        let outstanding = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = std::rc::Rc::clone(&outstanding);
        on_detach(Box::new(move || {
            seen.set(Some(SCRIPT.with_borrow(|script| script.lists.len())));
        }));
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let config = SpdkConfig {
            timeout_admin_us,
            ..CONFIG
        };
        let refused = attach_with(&setup, &mut registration, config).err();
        let log = calls();
        assert_eq!(
            refused,
            Some(SpdkAttachError::ChangedList(ListVerdict::Open)),
            "{name}: {log:?}"
        );
        assert_eq!(
            outstanding.get(),
            Some(1),
            "{name}: the read is outstanding when the detach starts"
        );
        let (left, commands) =
            SCRIPT.with_borrow(|script| (script.lists.len(), script.reservation_calls.len()));
        assert_eq!(
            (left, attached().contains(&bdf)),
            (usize::from(detach_rc != 0), detach_rc != 0),
            "{name}: a refused detach leaves the read outstanding and the address attached"
        );
        assert!(
            !log.contains(&Call::AllocQpair)
                && !log.contains(&Call::LogPage)
                && commands == 0
                && count(&log, Call::ChangedList) == 1
                && log.last() == Some(&Call::Detach),
            "{name}: {log:?}"
        );
        if spends {
            assert_eq!(
                count(&log, Call::Admin),
                2,
                "{name}: the list read is polled once, inside the confirmation's timeout"
            );
        }
        attached().remove(&bdf);
    }
}

/// A controller that advertises Namespace Attribute Notices: the inspection's driver is never promoted, issues no
/// reservation command and takes no authority, so the inspection reads no Changed Namespace List, makes no admin
/// poll and reads its namespace once.
#[test]
fn an_inspection_connects_with_the_option_and_zero_identifier_fields_and_reads_its_namespace_once()
{
    let bdf = "0000:cd:06.0";
    let setup = recorded(DeviceKind::Ebs, bdf);
    advertise_notices();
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
#[should_panic(expected = "a notice is served on a recorded connect")]
fn the_double_refuses_a_notice_served_with_no_recorded_connect() {
    SCRIPT.take();
    script_controller(SERIAL, 9);
    notice_at_next_admin_poll(|_| {});
    // SAFETY: `Scripted::process_admin_completions` treats the dangling handle as opaque.
    unsafe { Scripted::process_admin_completions(NonNull::dangling().as_ptr()) };
}
