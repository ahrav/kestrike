use std::time::Duration;

use super::bound::{SPDK, arena_with, soak_status};
use super::release::{Releasing, released};
use super::{FillCause, SoakFailure};
use crate::bind::DeviceKind;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::identity::{Exhid, Key};
use crate::native::{Environment, registration_tests};
use crate::storage::device::connect;
use crate::storage::device::{
    Call, ReservationLimits, Scripted, calls, refuse_submit_as_gone, scripted_answers,
    scripted_attached, scripted_registers, scripted_registrants, scripted_reservations,
    scripted_reserving, scripted_silent_over,
};
use crate::storage::gate_fixture::encode_report;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::volume_fixture::facts_for;
use crate::storage::{AttachShape, Quiesced};

const EBS: AttachShape = AttachShape::expected(DeviceKind::Ebs, 8192);
const PATIENCE: Duration = Duration::from_secs(20);
const CONFLICT: u16 = 0x83 << 1;

fn limits(report_us: u64, register_us: u64) -> ReservationLimits {
    ReservationLimits::new(3, 2, report_us, register_us).unwrap()
}

fn patient() -> Option<ReservationLimits> {
    Some(limits(20_000_000, 20_000_000))
}

struct Table {
    device_applies_commands: bool,
    rtype: u8,
    rows: Vec<Registrant>,
}

struct Case {
    address: &'static str,
    limits: Option<ReservationLimits>,
    table: fn(Pair) -> Table,
    statuses: &'static [u16],
    unanswered: Option<Call>,
    failure: Option<SoakFailure>,
    proof: Quiesced,
}

struct Ran {
    own: Pair,
    outcome: Result<Option<SoakFailure>, String>,
    sent: Vec<(Call, u32, u32, [u8; 16])>,
    rows: Vec<(Pair, bool)>,
    rtype: u8,
    device: Vec<Call>,
    detached: bool,
}

fn other_host() -> Exhid {
    Exhid::new([0x5a; 16]).unwrap()
}

fn row(pair: Pair, holder: bool) -> Registrant {
    Registrant {
        cntlid: 1,
        pair,
        holder,
    }
}

fn held(own: Pair) -> Table {
    Table {
        device_applies_commands: true,
        rtype: 2,
        rows: vec![row(own, true)],
    }
}

fn rows_of(report: &[u8]) -> Vec<(Pair, bool)> {
    let (rows, _) = report[64..].as_chunks::<64>();
    (rows.iter())
        .map(|row| {
            let pair = Pair {
                exhid: Exhid::new(row[16..32].try_into().unwrap()).unwrap(),
                key: Key::decode(u64::from_le_bytes(row[8..16].try_into().unwrap())).unwrap(),
            };
            (pair, row[2] & 1 != 0)
        })
        .collect()
}

fn unregister(own: Pair) -> (Call, u32, u32, [u8; 16]) {
    let mut keys = [0; 16];
    keys[..8].copy_from_slice(&own.key.encode().to_le_bytes());
    (Call::Register, 1, 0, keys)
}

const REPORT: (Call, u32, u32, [u8; 16]) = (Call::Report, 0, 0, [0; 16]);

fn ran(case: Case) -> Ran {
    let pool = limits(20_000_000, 20_000_000);
    let arena = arena_with(TestPlatform::heap(4096), Some(pool), &EBS).unwrap();
    let env = Environment::detached();
    let mut registration = registration_tests::registered(&env, &arena);
    let grant = (SPDK.queue_depth, 256, EBS.buffer_bytes);
    let mut disk = scripted_silent_over(case.address, &mut registration, 0, grant);
    if let Some(limits) = case.limits {
        disk.set_reservation_limits(limits);
    }
    disk.set_facts(facts_for(1 << 30, EBS.buffer_bytes));
    scripted_registers(false);
    assert!(disk.reach_ready(), "premise: the controller reads ready");
    connect::ready(&mut registration, &mut disk).unwrap();
    let own = disk.own();
    let table = (case.table)(own);
    let host = table.device_applies_commands.then(|| own.exhid.bytes());
    scripted_registrants(host, encode_report(table.rtype, &table.rows));
    scripted_answers(case.statuses, case.unanswered);
    let ahead = calls().len();
    let (outcome, disk) = released(
        case.failure,
        case.proof,
        disk,
        &arena,
        EBS.table_depth,
        PATIENCE,
    );
    let (sent, report) = scripted_reservations();
    connect::stop(disk, registration, PATIENCE).expect("the stop behind the release");
    Ran {
        own,
        outcome,
        sent,
        rows: rows_of(&report),
        rtype: report[4],
        device: calls().split_off(ahead),
        detached: !scripted_attached(case.address),
    }
}

fn clean(address: &'static str) -> Case {
    Case {
        address,
        limits: patient(),
        table: held,
        statuses: &[],
        unanswered: None,
        failure: None,
        proof: Quiesced::AllReturned,
    }
}

fn line(ran: &Ran, head: &str, why: &str) -> String {
    let host: String = (ran.own.exhid.bytes().iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(
        "release: {head}: {why}. The run registered as host ID {host} under key {:#018x}; RB-bind-volume, \"What the run leaves on the volume\", states the steps",
        ran.own.key.encode()
    )
}

const UNSENT: &str = "the run sent no unregister, and the volume's registrants stand as they stood";
const UNSHOWN: &str = "the run sent its unregister, and no Report shows its registration removed";

#[test]
fn the_release_s_driver_forwards_its_scripted_driver_s_loss_and_word() {
    use crate::storage::Disk;
    use crate::storage::device::loss_pairing::{Subject, reports};
    let mut made = 0;
    reports::<Releasing<'_, Scripted>>(|| {
        made += 1;
        let address = format!("scripted:soak-release-loss-{made}");
        Subject::new(
            Releasing(scripted_reserving(&address, 4, limits(1, 1))),
            |disk| refuse_submit_as_gone(&mut disk.0),
            |disk| disk.quiesce(),
        )
    });
}

fn positions(device: &[Call], call: Call) -> Vec<usize> {
    (device.iter().enumerate())
        .filter_map(|(at, seen)| (*seen == call).then_some(at))
        .collect()
}

#[test]
fn a_clean_end_sends_a_report_the_unregister_and_a_report_that_lacks_the_pair_ahead_of_the_detach()
{
    let ran = ran(clean("scripted:soak-release-clean"));
    assert_eq!(ran.outcome, Ok(None));
    assert_eq!(ran.sent, [REPORT, unregister(ran.own), REPORT]);
    assert_eq!((ran.rows.as_slice(), ran.rtype), (&[][..], 0));
    let (reports, registers, detaches) = (
        positions(&ran.device, Call::Report),
        positions(&ran.device, Call::Register),
        positions(&ran.device, Call::Detach),
    );
    let (&[ahead, behind], &[register], &[detach]) = (&reports[..], &registers[..], &detaches[..])
    else {
        panic!("two Reports, one Register and one detach: {:?}", ran.device);
    };
    assert!(ahead < register && register < behind && behind < detach);
    assert!(ran.detached);
}

#[test]
fn a_report_that_still_lists_the_pair_behind_the_unregister_ends_at_status_2_with_one_line_behind_the_stop()
 {
    let ran = ran(Case {
        table: |own| Table {
            device_applies_commands: false,
            ..held(own)
        },
        ..clean("scripted:soak-release-kept")
    });
    let kept = line(
        &ran,
        UNSHOWN,
        "the Report behind the unregister shows reservation type 2 and this registration holding the reservation",
    );
    assert_eq!(ran.outcome, Err(kept.clone()));
    assert_eq!(ran.sent, [REPORT, unregister(ran.own), REPORT]);
    assert_eq!(
        (ran.rows.as_slice(), ran.rtype),
        (&[(ran.own, true)][..], 2)
    );
    assert!(ran.detached, "the stop of every end still detaches");
    assert!(!kept.contains('\n'), "one line");
    assert_eq!(
        soak_status(Err(kept.clone()), std::path::Path::new("receipt")),
        (2, Some(format!("kestrike-soak: {kept}")))
    );
}

#[test]
fn an_unregister_the_controller_refuses_keeps_the_registration_and_ends_the_release() {
    let ran = ran(Case {
        statuses: &[0, CONFLICT],
        ..clean("scripted:soak-release-refused")
    });
    let error = ran.outcome.expect_err("a refused unregister");
    let head = format!("release: {UNSHOWN}: the unregister ended with status Some(Nvme(262))");
    assert!(error.starts_with(&head), "{error}");
    assert_eq!(ran.sent, [REPORT, unregister(ran.own)]);
    assert_eq!(ran.rows, [(ran.own, true)]);
    assert!(ran.detached);
}

#[test]
fn an_unregister_with_no_answer_ends_the_release_at_its_deadline_and_the_stop_still_detaches() {
    let ran = ran(Case {
        limits: Some(limits(20_000_000, 30_000)),
        unanswered: Some(Call::Register),
        ..clean("scripted:soak-release-silent")
    });
    let unanswered = line(
        &ran,
        UNSHOWN,
        "the unregister had no answer within 30000 us",
    );
    assert_eq!(ran.outcome, Err(unanswered));
    assert_eq!(ran.sent, [REPORT, unregister(ran.own)]);
    assert!(ran.detached);
}

#[test]
fn a_report_with_no_answer_ahead_of_the_unregister_sends_none() {
    let ran = ran(Case {
        limits: Some(limits(30_000, 20_000_000)),
        unanswered: Some(Call::Report),
        ..clean("scripted:soak-release-unread")
    });
    let unread = line(
        &ran,
        UNSENT,
        "the Report ahead of the unregister had no answer within 30000 us",
    );
    assert_eq!(ran.outcome, Err(unread));
    assert_eq!(ran.sent, [REPORT]);
    assert_eq!(ran.rows, [(ran.own, true)]);
    assert!(ran.detached);
}

#[test]
fn a_registrant_of_another_host_under_the_same_key_stands_behind_a_clean_end() {
    let ran = ran(Case {
        table: |own| {
            let beside = Pair {
                exhid: other_host(),
                key: own.key,
            };
            Table {
                rows: vec![row(own, true), row(beside, false)],
                ..held(own)
            }
        },
        ..clean("scripted:soak-release-beside")
    });
    let beside = Pair {
        exhid: other_host(),
        key: ran.own.key,
    };
    assert_eq!(ran.outcome, Ok(None));
    assert_eq!(ran.sent, [REPORT, unregister(ran.own), REPORT]);
    assert_eq!(ran.rows, [(beside, false)]);
}

#[test]
fn a_registration_of_this_host_under_another_key_takes_no_unregister() {
    let ran = ran(Case {
        table: |own| {
            let earlier = Pair {
                exhid: own.exhid,
                key: Key::decode((7 << 32) | 7).unwrap(),
            };
            Table {
                rows: vec![row(earlier, true)],
                ..held(own)
            }
        },
        ..clean("scripted:soak-release-other-key")
    });
    let earlier = Pair {
        exhid: ran.own.exhid,
        key: Key::decode((7 << 32) | 7).unwrap(),
    };
    let error = ran
        .outcome
        .expect_err("the driver's check refuses the Report");
    let head = format!("release: {UNSENT}: the Report ahead of the unregister ended with status");
    assert!(error.starts_with(&head), "{error}");
    assert!(error.contains("OwnHostIdKey"), "{error}");
    assert_eq!(ran.sent, [REPORT]);
    assert_eq!(ran.rows, [(earlier, true)]);
}

#[test]
fn a_report_ahead_that_shows_another_type_or_another_holder_takes_no_unregister() {
    type Shows = (&'static str, fn(Pair) -> Table, &'static str);
    let tables: [Shows; 3] = [
        (
            "scripted:soak-release-type",
            |own| Table {
                rtype: 1,
                ..held(own)
            },
            "reservation type 1 and this registration holding the reservation",
        ),
        (
            "scripted:soak-release-holder",
            |own| {
                let holder = Pair {
                    exhid: other_host(),
                    key: Key::decode((7 << 32) | 7).unwrap(),
                };
                Table {
                    rows: vec![row(own, false), row(holder, true)],
                    ..held(own)
                }
            },
            "reservation type 2 and this registration without the reservation",
        ),
        (
            "scripted:soak-release-absent",
            |own| Table {
                rtype: 0,
                rows: Vec::new(),
                ..held(own)
            },
            "reservation type 0 and no registration of this host ID",
        ),
    ];
    for (address, table, shown) in tables {
        let before = table(ran_pair()).rows.len();
        let ran = ran(Case {
            table,
            ..clean(address)
        });
        let why = format!("the Report ahead of the unregister shows {shown}");
        assert_eq!(ran.outcome, Err(line(&ran, UNSENT, &why)), "{address}");
        assert_eq!(ran.sent, [REPORT], "{address}");
        assert_eq!(ran.rows.len(), before, "{address}");
    }
}

fn ran_pair() -> Pair {
    Pair {
        exhid: Exhid::new([1; 16]).unwrap(),
        key: Key::decode((1 << 32) | 1).unwrap(),
    }
}

#[test]
fn a_run_that_failed_was_signalled_or_lost_its_last_write_sends_no_command() {
    let unwritten = SoakFailure::Fill {
        key: 3,
        cause: FillCause::Write,
    };
    let ends = [
        (
            "scripted:soak-release-fault",
            SoakFailure::NeverServing,
            Quiesced::AllReturned,
        ),
        (
            "scripted:soak-release-signal",
            SoakFailure::Interrupted,
            Quiesced::AllReturned,
        ),
        (
            "scripted:soak-release-write",
            unwritten,
            Quiesced::DeviceStopped,
        ),
    ];
    for (address, failure, proof) in ends {
        let ran = ran(Case {
            failure: Some(failure),
            proof,
            ..clean(address)
        });
        assert_eq!(ran.outcome, Ok(Some(failure)), "{address}");
        assert_eq!(ran.sent, [], "{address}");
        assert_eq!(ran.rows, [(ran.own, true)], "{address}");
        assert!(ran.detached, "{address}");
    }
}

#[test]
fn a_close_that_stopped_the_controller_takes_no_unregister_and_ends_at_one_line() {
    let ran = ran(Case {
        proof: Quiesced::DeviceStopped,
        ..clean("scripted:soak-release-stopped")
    });
    let stopped = "the run's close stopped the controller with a command outstanding";
    assert_eq!(ran.outcome, Err(line(&ran, UNSENT, stopped)));
    assert_eq!(ran.sent, []);
    assert_eq!(ran.rows, [(ran.own, true)]);
}

#[test]
fn a_volume_of_single_reach_takes_no_command() {
    let ran = ran(Case {
        limits: None,
        ..clean("scripted:soak-release-single")
    });
    assert_eq!(ran.outcome, Ok(None));
    assert_eq!(ran.sent, []);
    let commands = [Call::Report, Call::Register, Call::Acquire, Call::Submit];
    assert!(
        !ran.device.iter().any(|call| commands.contains(call)),
        "{:?}",
        ran.device
    );
    assert!(ran.detached);
}

fn sources(root: &std::path::Path, base: &std::path::Path, into: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, base, into);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let file = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            into.push((file, std::fs::read_to_string(&path).unwrap()));
        }
    }
}

fn flat(source: &str) -> String {
    crate::oracle::guard_tests::tokens(source).concat()
}

#[test]
fn the_unregister_word_reaches_the_library_from_the_soak_s_release_alone() {
    let word = concat!("RESERVE_UNREGISTER", "_KEY");
    let call = concat!("reservation_register", "(");
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut read = Vec::new();
    for root in ["kestrike/src", "kestrike-aws/src"] {
        sources(&crates.join(root), &crates, &mut read);
    }
    read.sort();
    let text = |file: &str| {
        let found = read.iter().find(|(name, _)| name == file);
        &found.unwrap_or_else(|| panic!("the scan read {file}")).1
    };
    let holding = |needle: &str| -> Vec<&str> {
        (read.iter())
            .filter(|(_, text)| text.contains(needle))
            .map(|(file, _)| file.as_str())
            .collect()
    };
    const RELEASE: &str = "kestrike/src/soak/release.rs";
    const DRIVER: &str = "kestrike/src/storage/device/spdk/disk.rs";
    for place in [
        "kestrike/src/host/fencer.rs",
        "kestrike/src/storage/volume/fence.rs",
        "kestrike/src/storage/volume/authority.rs",
        "kestrike/src/storage/device/spdk/withheld.rs",
        "kestrike-aws/src/bin/kestrike-owner/main.rs",
        "kestrike-aws/src/bin/kestrike-owner/lab.rs",
        "kestrike-aws/src/bin/kestrike-owner/run/stage.rs",
    ] {
        assert!(!text(place).is_empty(), "{place}");
    }
    assert_eq!(holding(word), [RELEASE], "the files that name the word");
    assert_eq!(
        holding(call),
        [
            RELEASE,
            DRIVER,
            "kestrike/src/storage/device/spdk/disk_tests.rs",
            "kestrike/src/storage/device/spdk/hardware_tests/pair/non_holder_tests.rs",
            "kestrike/src/storage/device/spdk/hardware_tests/pair/seam.rs",
            "kestrike/src/storage/device/spdk/native.rs",
        ],
        "the files that name the library's Register"
    );
    let handed = format!(
        "N::{call}call.ns,call.qpair,call.payload,UNREGISTER_KEY,PTPL_UNCHANGED,call.callback,call.arg,)"
    );
    let release = flat(text(RELEASE));
    assert_eq!(release.matches(&handed).count(), 1, "{release}");
    assert_eq!(
        release.matches("UNREGISTER_KEY").count(),
        3,
        "the word's import under its short name and its one use"
    );
    let driver = flat(text(DRIVER));
    let registers = format!("N::{call}ns,qpair,payload.cast(),REGISTER_KEY,PTPL_UNCHANGED,");
    assert_eq!(driver.matches(&registers).count(), 1);
    assert_eq!(driver.matches(call).count(), 1);
    assert_eq!(holding(concat!("submit_own", "_key(")), [RELEASE, DRIVER]);
    let module = flat(text("kestrike/src/soak/mod.rs"));
    assert!(
        module.contains(";modrelease;"),
        "the release is private to the soak"
    );
    assert_eq!(
        holding(concat!("release::", "released(")),
        ["kestrike/src/soak/bound.rs"]
    );
}

#[test]
fn the_owner_lock_is_taken_ahead_of_the_attach_and_held_until_the_run_returns_behind_the_release() {
    let bound = include_str!("bound.rs");
    let body = |head: &str| {
        let text = &bound[bound.find(head).unwrap()..];
        flat(&text[..text.find("\n}\n").unwrap()])
    };
    let run = body("\npub fn soak_bound(");
    let taken = run
        .find("letmutlock=owner_lock(mappings)?;")
        .expect("the lock's place");
    let lent = run
        .find("bound_run(&lock,")
        .expect("the run borrows the lock");
    assert!(taken < lent, "{run}");
    assert!(
        !run.contains("drop(lock)"),
        "the lock ends where the function returns: {run}"
    );
    assert!(
        body("fn bound_run<")
            .contains("Shipped::<crate::storage::device::Spdk>{host:Host::system(),lock,")
    );
    let shipped =
        body("\nimpl<'l, N: Native> Attaching<'l, LinuxPlatform, N> for Shipped<'l, '_, N> {");
    assert!(
        shipped.contains("self.lock,"),
        "the attach takes the lock's borrow: {shipped}"
    );
    let driver = flat(include_str!("../storage/device/spdk/disk.rs"));
    assert!(driver.contains("_lock:PhantomData<&'lOwnerLock>,"));
    let release = flat(include_str!("release.rs"));
    assert!(release.contains("disk:SpdkDisk<'l,N>,arena:&BufferArena<P>,depth:u16,patience:Duration,)->(Result<Option<SoakFailure>,String>,SpdkDisk<'l,N>)"));
    let ended = body("\nfn run<");
    let released = ended
        .find("volume.release_driver()")
        .expect("the volume's release");
    let unregistered = ended
        .find(concat!("super::release::", "released("))
        .expect("the release");
    assert!(released < unregistered, "{ended}");
    let driven = body("\nfn drive_under<");
    let ran = driven.find("run(storage,arena,disk,").expect("the run");
    let stopped = driven
        .find("stop(disk,registration,config.patience)")
        .expect("the stop");
    assert!(ran < stopped, "{driven}");
}
