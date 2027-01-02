use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use super::bound::{
    Begun, BoundConfig, SMOKE_BOUND, SPDK, arena_with, drive, guarded, soak_status,
};
use super::bound_tests::marked_tests::{HELD_ACT, Place};
use super::release::{Releasing, released};
use super::{AT_FLUSH, FillCause, SERVED, SMOKE, SoakFailure};
use crate::bind::{DeviceKind, HeldStart};
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::identity::{Exhid, Key};
use crate::failover::records::Reach;
use crate::native::{Environment, registration_tests};
use crate::storage::device::connect;
use crate::storage::device::{
    Call, ReservationLimits, Scripted, Stands, calls, refuse_submit_as_gone, scripted_after,
    scripted_answers, scripted_attached, scripted_freed, scripted_medium, scripted_pause,
    scripted_registers, scripted_registrants, scripted_reservations, scripted_reserving,
    scripted_silent_over,
};
use crate::storage::gate_fixture::encode_report;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::volume_fixture::facts_for;
use crate::storage::{AttachShape, BufferArena, PoolKind, Quiesced};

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
    /// The reservation type that the table reads once no holder is left.
    vacant: u8,
    statuses: &'static [u16],
    unanswered: Option<Call>,
    /// The call, its submissions that end in time, where its next one stands still and for how long.
    late: Option<(Call, usize, Stands, Duration)>,
    failure: Option<SoakFailure>,
    proof: Quiesced,
    /// How long the release waits for its table to quiesce.
    patience: Duration,
    files: Option<HeldStart>,
}

struct Ran {
    own: Pair,
    outcome: Result<Option<SoakFailure>, String>,
    sent: Vec<(Call, u32, u32, [u8; 16])>,
    rows: Vec<(Pair, bool)>,
    rtype: u8,
    device: Vec<Call>,
    /// At the qpair's free: the commands it aborted and the reservation buffers free, of two.
    freed: Option<(usize, u32)>,
    /// Whether the controller was attached as the release returned, ahead of the stop.
    held: bool,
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
    let arena = arena_with(
        TestPlatform::heap(4096),
        Some(pool),
        EBS.maintenance_pool(DeviceKind::Ebs),
        &EBS,
        case.files.as_ref(),
    )
    .unwrap();
    let arena: &'static BufferArena<TestPlatform> = Box::leak(Box::new(arena));
    let env = Environment::detached();
    let mut registration = registration_tests::registered(&env, arena);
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
    let host = (own.exhid.bytes(), case.vacant);
    let host = table.device_applies_commands.then_some(host);
    scripted_registrants(host, encode_report(table.rtype, &table.rows));
    scripted_answers(
        case.statuses,
        case.unanswered.map(|call| (call, usize::MAX)),
    );
    if let Some((call, ahead, stands, pause)) = case.late {
        scripted_pause(call, ahead, stands, pause);
    }
    let freed = Rc::new(Cell::new(None));
    let seen = Rc::clone(&freed);
    scripted_freed(Box::new(move |aborted| {
        seen.set(Some((aborted, arena.report(PoolKind::Reservation).free)));
    }));
    let ahead = calls().len();
    let (outcome, disk) = released(
        case.failure,
        case.proof,
        disk,
        arena,
        EBS.table_depth,
        case.patience,
    );
    let held = scripted_attached(case.address);
    let (sent, report) = scripted_reservations();
    connect::stop(disk, registration, PATIENCE).expect("the stop behind the release");
    Ran {
        own,
        outcome,
        sent,
        rows: rows_of(&report),
        rtype: report[4],
        device: calls().split_off(ahead),
        freed: freed.get(),
        held,
        detached: !scripted_attached(case.address),
    }
}

fn clean(address: &'static str) -> Case {
    Case {
        address,
        limits: patient(),
        table: held,
        vacant: 0,
        statuses: &[],
        unanswered: None,
        late: None,
        failure: None,
        proof: Quiesced::AllReturned,
        patience: PATIENCE,
        files: None,
    }
}

fn line(own: Pair, head: &str, why: &str) -> String {
    let host: String = (own.exhid.bytes().iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(
        "release: {head}: {why}. The run registered as host ID {host} under key {:#018x}; RB-bind-volume, \"What the run leaves on the volume\", states the steps",
        own.key.encode()
    )
}

const UNSENT: &str = "the run sent no unregister";
const STOPPED: &str = "the run's close stopped the controller with a command outstanding";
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
    assert_eq!(ran.freed, Some((0, 2)));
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
        ran.own,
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
        ran.own,
        UNSHOWN,
        "the unregister had no answer within 30000 us",
    );
    assert_eq!(ran.outcome, Err(unanswered));
    assert_eq!(ran.sent, [REPORT, unregister(ran.own)]);
    assert_eq!(ran.freed, Some((1, 0)), "the abort finds its buffer held");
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
        ran.own,
        UNSENT,
        "the Report ahead of the unregister had no answer within 30000 us",
    );
    assert_eq!(ran.outcome, Err(unread));
    assert_eq!(ran.sent, [REPORT]);
    assert_eq!(ran.freed, Some((1, 0)), "the abort finds its buffer held");
    assert_eq!(ran.rows, [(ran.own, true)]);
    assert!(ran.detached);
}

/// The release's first poll stands for twice the Report's deadline and then takes an answer that shows this run as the
/// holder. A wait that asks its deadline of an unanswered Report alone sends the unregister.
#[test]
fn a_report_answered_behind_its_deadline_ahead_of_the_unregister_sends_none() {
    let ran = ran(Case {
        limits: Some(limits(30_000, 20_000_000)),
        late: Some((Call::Report, 0, Stands::Poll, Duration::from_millis(60))),
        ..clean("scripted:soak-release-late")
    });
    let unread = line(
        ran.own,
        UNSENT,
        "the Report ahead of the unregister had no answer within 30000 us",
    );
    assert_eq!(ran.outcome, Err(unread));
    assert_eq!(ran.sent, [REPORT]);
    assert_eq!(ran.rows, [(ran.own, true)]);
    assert!(ran.detached);
}

/// Each row's command ends with success and is first seen past its bound, which begins ahead of the submit: once
/// the poll that takes the end returns late, and once the submit itself does, with the end ready at the first
/// poll behind it. The release counts such an end as no answer, as the volume's own deadline pass does: it sends
/// nothing behind it and returns unconfirmed with the controller still attached.
#[test]
fn a_good_end_first_seen_past_its_bound_is_no_answer_at_each_of_the_release_s_three_commands() {
    const BOUND_US: u64 = 400_000;
    let pause = Duration::from_micros(BOUND_US + 100_000);
    type Sent = fn(Pair) -> Vec<(Call, u32, u32, [u8; 16])>;
    /// The address, the call and its ends in time, the release's head, the command's name and what was sent.
    type Late = (
        &'static str,
        (Call, usize),
        &'static str,
        &'static str,
        Sent,
    );
    let rows: [Late; 3] = [
        (
            "scripted:soak-release-late-ahead",
            (Call::Report, 0),
            UNSENT,
            "the Report ahead of the unregister",
            |_| vec![REPORT],
        ),
        (
            "scripted:soak-release-late-unregister",
            (Call::Register, 0),
            UNSHOWN,
            "the unregister",
            |own| vec![REPORT, unregister(own)],
        ),
        (
            "scripted:soak-release-late-behind",
            (Call::Report, 1),
            UNSHOWN,
            "the Report behind the unregister",
            |own| vec![REPORT, unregister(own), REPORT],
        ),
    ];
    let stood = [Stands::Poll, Stands::Submit].map(|stands| rows.map(|row| (stands, row)));
    for (stands, (address, (call, ahead), head, named, sent)) in stood.into_iter().flatten() {
        let ran = ran(Case {
            limits: Some(limits(BOUND_US, BOUND_US)),
            late: Some((call, ahead, stands, pause)),
            ..clean(address)
        });
        let why = format!("{named} had no answer within {BOUND_US} us");
        let row = format!("{address}, late in its {stands:?}");
        assert_eq!(ran.outcome, Err(line(ran.own, head, &why)), "{row}");
        assert_eq!(ran.sent, sent(ran.own), "{row}");
        assert!(
            ran.held && ran.detached,
            "{row}: the release returns with the controller attached, and the stop behind it detaches"
        );
    }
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
    let tables: [Shows; 4] = [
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
        (
            "scripted:soak-release-holders",
            |own| {
                let holder = Pair {
                    exhid: other_host(),
                    key: Key::decode((7 << 32) | 7).unwrap(),
                };
                Table {
                    rows: vec![row(own, true), row(holder, true)],
                    ..held(own)
                }
            },
            "reservation type 2 and this registration holding the reservation, with 2 rows marked as holders",
        ),
    ];
    for (address, table, shown) in tables {
        let before = table(ran_pair()).rows.len();
        let ran = ran(Case {
            table,
            ..clean(address)
        });
        let why = format!("the Report ahead of the unregister shows {shown}");
        assert_eq!(ran.outcome, Err(line(ran.own, UNSENT, &why)), "{address}");
        assert_eq!(ran.sent, [REPORT], "{address}");
        assert_eq!(ran.rows.len(), before, "{address}");
    }
}

#[test]
fn a_report_behind_the_unregister_of_a_type_that_nvme_reserves_shows_nothing() {
    let why = "the Report behind the unregister did not read as an Extended Report";
    for (address, vacant, named) in [
        ("scripted:soak-release-vacant-6", 6, true),
        ("scripted:soak-release-vacant-7", 7, false),
        ("scripted:soak-release-vacant-255", 255, false),
    ] {
        let ran = ran(Case {
            vacant,
            ..clean(address)
        });
        let expected = match named {
            true => Ok(None),
            false => Err(line(ran.own, UNSHOWN, why)),
        };
        assert_eq!(ran.outcome, expected, "{address}");
        assert_eq!(ran.sent, [REPORT, unregister(ran.own), REPORT], "{address}");
        assert_eq!((ran.rows.len(), ran.rtype), (0, vacant), "{address}");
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
    assert_eq!(ran.outcome, Err(line(ran.own, UNSENT, STOPPED)));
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

const PARK_ACT: &str = "kestrike-soak: remedy: this process is parked and still holds the device's commands: send it no signal, start no run, release, bind or zeroing on this host, keep the receipt as it stands, and escalate with these lines and the receipt";

struct Parked {
    why: String,
    /// The registrant table at the park.
    rows: Vec<(Pair, bool)>,
    printed: String,
}

/// Runs `run` on a thread of its own until it parks, with standard error in a file from ahead of the run to the park.
fn parked(name: &str, run: impl FnOnce() + Send + 'static) -> Parked {
    use std::os::fd::{AsFd, AsRawFd};
    let dir = super::store::tests::state(name);
    let log = dir.join("standard-error");
    let file = std::fs::File::create(&log).unwrap();
    let saved = std::io::stderr().as_fd().try_clone_to_owned().unwrap();
    // SAFETY: `file` keeps the source descriptor open during `dup2`; the redirection affects descriptor 2 in the
    // child process.
    assert_eq!(unsafe { libc::dup2(file.as_raw_fd(), 2) }, 2);
    let (parked, park) = std::sync::mpsc::channel();
    let run = std::thread::spawn(move || {
        connect::HELD.set(Some(Box::new(move |why: &str| {
            let _ = parked.send((why.to_owned(), rows_of(&scripted_reservations().1)));
        })));
        run();
    });
    let held = park.recv_timeout(Duration::from_secs(60));
    // SAFETY: `saved` is a live descriptor this function owns, and `dup2` repoints descriptor 2 at it.
    assert_eq!(unsafe { libc::dup2(saved.as_raw_fd(), 2) }, 2);
    let (why, rows) = held.expect("premise: the run parks");
    assert!(!run.is_finished(), "premise: the run parked");
    let printed = std::fs::read_to_string(&log).unwrap();
    super::store::tests::remove(&dir);
    Parked { why, rows, printed }
}

#[test]
fn a_release_whose_table_stays_unquiesced_parks_behind_its_own_line_and_the_park_s_act() {
    in_a_child(
        "a_release_whose_table_stays_unquiesced_parks_behind_its_own_line_and_the_park_s_act",
        || {
            let silent = |address, patience| Case {
                limits: Some(limits(20_000_000, 30_000)),
                unanswered: Some(Call::Register),
                patience,
                ..clean(address)
            };
            let returned = ran(silent("scripted:soak-release-park-premise", PATIENCE));
            let kept = line(
                ran_pair(),
                UNSHOWN,
                "the unregister had no answer within 30000 us",
            );
            assert_eq!(
                returned.outcome,
                Err(kept.clone()),
                "premise: the same release, given its patience, returns this line"
            );
            assert_eq!(
                connect::ahead_of_a_park(None),
                Some(format!("kestrike-soak: {kept}\n{PARK_ACT}")),
                "premise: the release that returned left the lines of a later park, and the parked one starts with \
                 none"
            );
            let place = Place::new();
            for (address, filed, act) in [
                ("scripted:soak-release-park", false, PARK_ACT),
                ("scripted:soak-release-park-files", true, HELD_ACT),
            ] {
                let files = filed.then(|| place.files());
                let Parked { why, printed, .. } = parked("release-park-lines", move || {
                    let _ = ran(Case {
                        files,
                        ..silent(address, Duration::from_nanos(1))
                    });
                });
                assert_eq!(
                    why, "the release's table stayed unquiesced",
                    "premise: the release parks where its table stays unquiesced"
                );
                assert_eq!(
                    printed,
                    format!(
                        "kestrike-soak: {kept}\n\
                     {act}\n\
                     kestrike: the release's table stayed unquiesced; custody stays held until the host is contained\n\
                     kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n"
                    ),
                    "{address}: the release's line and the park's act, then the park's notice"
                );
            }
        },
    );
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
fn the_unregister_word_stands_in_one_driver_method_whose_token_the_soak_s_release_alone_makes() {
    let word = concat!("RESERVE_UNREGISTER", "_KEY");
    let call = concat!("reservation_register", "(");
    let token = concat!("Own", "Unregister(");
    let method = concat!("unregister", "_own(");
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
    assert_eq!(holding(word), [DRIVER], "the files that name the word");
    assert_eq!(
        holding(call),
        [
            DRIVER,
            "kestrike/src/storage/device/spdk/disk_tests.rs",
            "kestrike/src/storage/device/spdk/hardware_tests/pair/non_holder_tests.rs",
            "kestrike/src/storage/device/spdk/hardware_tests/pair/seam.rs",
            "kestrike/src/storage/device/spdk/native.rs",
        ],
        "the files that name the library's Register"
    );
    let driver = flat(text(DRIVER));
    let sent = |payload: &str, action: &str| {
        let call = format!("N::{call}ns,qpair,{payload}.cast(),{action},PTPL_UNCHANGED,");
        driver.matches(&call).count()
    };
    assert_eq!(sent("payload", "REGISTER_KEY"), 1);
    assert_eq!(sent("memory.addr().as_ptr()", "UNREGISTER_KEY"), 1);
    assert_eq!(
        driver.matches(call).count(),
        2,
        "the driver's two Registers"
    );
    let source = text(DRIVER);
    let body = &source[source.find(&format!("unsafe fn {method}")).unwrap()..];
    let body = flat(&body[..body.find("\n    }\n").unwrap()]);
    assert_eq!(
        (
            body.matches("UNREGISTER_KEY").count(),
            driver.matches("UNREGISTER_KEY").count()
        ),
        (1, 3),
        "the word's import under its short name and its one use, in the method"
    );
    assert!(
        body.contains(concat!("_:Own", "Unregister,)")),
        "the method takes the token by value: {body}"
    );
    assert_eq!(holding(token), [RELEASE], "the files that make the token");
    let release = flat(text(RELEASE));
    let private = format!("pub(crate)struct{token}());");
    assert_eq!(
        (
            release.matches(&private).count(),
            release.matches(token).count()
        ),
        (1, 2),
        "the token's one private field and its one making"
    );
    assert_eq!(holding(method), [RELEASE, DRIVER]);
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

const REPORT_US: u64 = 1_000_000;
const PERIOD: Duration = Duration::from_millis(100);
const LATE_POLLS: usize = 500;
/// The count of polls of a Report that the device never answers.
const NEVER: usize = usize::MAX;

struct Soaked {
    address: &'static str,
    device_applies_commands: bool,
    /// The completion polls that each Report waits from the first flush of the close's cut on.
    late: Option<usize>,
    /// The time that each Report stays out from the first flush of the close's cut on.
    slow: Option<Duration>,
    refuses_stop: bool,
    /// The platform refuses the first unmap of the storage's drain.
    refuses_unmap: bool,
    /// Whether the controller's stop outlasts its patience, which then ends at the disconnect. The run keeps its own.
    outlasted: bool,
}

struct Ended {
    own: Pair,
    status: u8,
    line: Option<String>,
    receipt: Vec<String>,
    /// The Reports sent from the first flush of the close's cut on.
    reports: usize,
    sent: Vec<(Call, u32, u32, [u8; 16])>,
    rows: Vec<(Pair, bool)>,
    detached: bool,
}

fn undrained_storage() -> crate::storage::Storage<TestPlatform> {
    let platform = TestPlatform::heap(4096);
    platform.fail_at(super::bound_tests::REFUSED_UNMAP);
    super::bound_tests::soak_storage(&SMOKE, platform)
}

fn soaked(soak: &Soaked) -> Ended {
    // The deadline of a Report passes in the one case whose device never answers it.
    let report_us = match soak.late {
        Some(NEVER) => REPORT_US,
        _ => 20_000_000,
    };
    let bounds = limits(report_us, 20_000_000);
    let env = Environment::detached();
    let arena = arena_with(
        TestPlatform::heap(4096),
        Some(bounds),
        EBS.maintenance_pool(DeviceKind::Ebs),
        &EBS,
        None,
    )
    .unwrap();
    let mut storage = match soak.refuses_unmap {
        true => undrained_storage(),
        false => super::bound_tests::smoke_storage(),
    };
    let mut registration = registration_tests::registered(&env, &arena);
    let grant = (SPDK.queue_depth, 256, EBS.buffer_bytes);
    let mut disk = scripted_silent_over(soak.address, &mut registration, 0, grant);
    disk.set_reservation_limits(bounds);
    disk.set_facts(facts_for(1 << 30, EBS.buffer_bytes));
    let _second = (soak.refuses_stop).then(|| registration.device_attached());
    scripted_registers(false);
    scripted_medium();
    if soak.outlasted {
        Scripted::on_disconnect(Box::new(|| connect::STOP_EXPIRED.set(true)));
    }
    let own = disk.own();
    let host = soak.device_applies_commands;
    let host = host.then(|| (own.exhid.bytes(), 0));
    scripted_registrants(host, encode_report(2, &[row(own, true)]));
    let (mut begun, mut late, mut slow) = (false, soak.late, soak.slow);
    let cut = Rc::new(Cell::new(None));
    let reports = Rc::clone(&cut);
    SERVED.set(false);
    AT_FLUSH.set(Some(Box::new(move || {
        // The run's first line waits in its receipt until a poll has seen the volume serve.
        if !SERVED.get() {
            return true;
        }
        // One flush lets the first line go. The next is the first of the close's cut, since the loop's one step
        // cuts no window.
        if !std::mem::replace(&mut begun, true) {
            return false;
        }
        reports.set(reports.get().or_else(|| Some(calls().len())));
        if let Some(polls) = late.take() {
            // The next poll finds the period past and sends a Report.
            std::thread::sleep(PERIOD);
            scripted_answers(&[], Some((Call::Report, polls)));
            return true;
        }
        if let Some(time) = slow.take() {
            std::thread::sleep(PERIOD);
            scripted_after(Call::Report, time);
            return true;
        }
        false
    })));
    let period = u64::try_from(PERIOD.as_micros()).unwrap();
    let serving = Bounds::new(3, 1, 100_000_000, report_us, period, 0).unwrap();
    let bound = BoundConfig {
        run: Duration::ZERO,
        clock_wait: Duration::ZERO,
        ..SMOKE_BOUND
    };
    let mut written = Vec::new();
    let begun = Begun {
        receipt: &mut written,
        begun: false,
    };
    let outcome = guarded(begun, PATIENCE, |_, receipt| {
        let driven = drive(
            &mut storage,
            &arena,
            registration,
            disk,
            SMOKE,
            (serving, crate::storage::next_session()),
            &bound,
            receipt,
        );
        driven.and_then(|(outcome, _watchdog)| outcome)
    });
    AT_FLUSH.take();
    let behind = calls().split_off(cut.get().unwrap_or_default());
    let (sent, report) = scripted_reservations();
    let outcome = outcome.map(|failure| failure.map(|failure| (failure, Reach::Shared)));
    let (status, line) = soak_status(outcome, std::path::Path::new("receipt"));
    let written = String::from_utf8(written).unwrap();
    Ended {
        own,
        status,
        line,
        receipt: written.lines().map(str::to_owned).collect(),
        reports: positions(&behind, Call::Report).len(),
        sent,
        rows: rows_of(&report),
        detached: !scripted_attached(soak.address),
    }
}

const CLEAN: Soaked = Soaked {
    address: "scripted:soak-run-clean",
    device_applies_commands: true,
    late: None,
    slow: None,
    refuses_stop: false,
    refuses_unmap: false,
    outlasted: false,
};
const HEAD: &str =
    "{\"envelope\": {\"version\": 1, \"section\": \"soak\"}, \"soak\": {\"concluded\": ";

/// The run reads the process-wide close request and parks where a stop stays unproven, so each case that runs one
/// runs in a child process.
fn in_a_child(case: &str, body: impl FnOnce()) {
    let id = format!("soak::release_tests::{case}");
    crate::exact_child::run(&id, Duration::from_secs(120), body);
}

#[test]
fn a_run_whose_pair_is_gone_at_its_clean_end_exits_0_and_its_receipt_ends_passed() {
    in_a_child(
        "a_run_whose_pair_is_gone_at_its_clean_end_exits_0_and_its_receipt_ends_passed",
        || {
            let ended = soaked(&CLEAN);
            assert_eq!((ended.status, ended.line), (0, None));
            let [.., lifecycle, last] = &ended.receipt[..] else {
                panic!("a lifecycle line and a last line: {:?}", ended.receipt);
            };
            assert!(
                lifecycle.contains("\"lifecycle\": \"drained\"")
                    && lifecycle.contains("\"failure\": \"None\"")
                    && lifecycle.contains("served: true"),
                "{lifecycle}"
            );
            assert_eq!(*last, format!("{HEAD}\"passed\"}}}}"));
            let [register, acquire, report, .., ahead, unregistered, behind] = ended.sent[..]
            else {
                panic!(
                    "the gate's three commands and the release's: {:?}",
                    ended.sent
                );
            };
            assert_eq!(
                [register.0, acquire.0, report.0],
                [Call::Register, Call::Acquire, Call::Report]
            );
            assert_eq!(
                [ahead, unregistered, behind],
                [REPORT, unregister(ended.own), REPORT]
            );
            assert_eq!(ended.rows, []);
            assert!(ended.detached);
        },
    );
}

#[test]
fn a_run_whose_row_is_still_listed_at_its_clean_end_exits_2_and_its_receipt_ends_in_the_line() {
    in_a_child(
        "a_run_whose_row_is_still_listed_at_its_clean_end_exits_2_and_its_receipt_ends_in_the_line",
        || {
            let ended = soaked(&Soaked {
                address: "scripted:soak-run-kept",
                device_applies_commands: false,
                ..CLEAN
            });
            let kept = line(
                ended.own,
                UNSHOWN,
                "the Report behind the unregister shows reservation type 2 and this registration holding the reservation",
            );
            assert_eq!(ended.status, 2);
            assert_eq!(ended.line, Some(format!("kestrike-soak: {kept}")));
            let quoted = kept.replace('"', "\\\"");
            assert_eq!(
                ended.receipt.last(),
                Some(&format!("{HEAD}\"error\", \"error\": \"{quoted}\"}}}}"))
            );
            assert_eq!(ended.rows, [(ended.own, true)]);
            assert!(ended.detached);
        },
    );
}

#[test]
fn a_clean_end_waits_for_a_renewal_report_that_the_device_answers_late() {
    in_a_child(
        "a_clean_end_waits_for_a_renewal_report_that_the_device_answers_late",
        || {
            let ended = soaked(&Soaked {
                address: "scripted:soak-run-late",
                late: Some(LATE_POLLS),
                ..CLEAN
            });
            assert_eq!((ended.status, ended.line), (0, None));
            assert_eq!(ended.rows, []);
        },
    );
}

/// Each Report of the close ends behind the Report period and ahead of its own deadline, so a volume that kept
/// its period would send the next one in the turn that takes the last one's end, and its table would never
/// empty. The close's wait for its commands sends none: the one Report that the cut's poll sent comes home, and
/// the release's own three commands follow it. A host that holds the close between the cut and that wait for
/// longer than the Report stays out adds one.
#[test]
fn a_clean_end_over_reports_that_each_outlast_their_period_waits_for_the_last_and_sends_no_further_one()
 {
    in_a_child(
        "a_clean_end_over_reports_that_each_outlast_their_period_waits_for_the_last_and_sends_no_further_one",
        || {
            let time = PERIOD * 3 / 2;
            assert!(
                PERIOD < time && time < Duration::from_micros(REPORT_US),
                "premise: later than the period and ahead of the shorter deadline of the two"
            );
            let ended = soaked(&Soaked {
                address: "scripted:soak-run-slow",
                slow: Some(time),
                ..CLEAN
            });
            assert_eq!((ended.status, ended.line), (0, None));
            let [.., ahead, unregistered, behind] = ended.sent[..] else {
                panic!("the release's three commands: {:?}", ended.sent);
            };
            assert_eq!(
                [ahead, unregistered, behind],
                [REPORT, unregister(ended.own), REPORT]
            );
            assert!(
                (3..=4).contains(&ended.reports),
                "behind the cut the close sends one Report, or two on a host that holds it, and the release \
                 two: {}",
                ended.reports
            );
            assert_eq!(ended.rows, []);
            assert!(ended.detached);
        },
    );
}

#[test]
fn a_clean_end_whose_renewal_report_has_no_answer_stops_the_controller_and_exits_2() {
    in_a_child(
        "a_clean_end_whose_renewal_report_has_no_answer_stops_the_controller_and_exits_2",
        || {
            let ended = soaked(&Soaked {
                address: "scripted:soak-run-silent",
                late: Some(NEVER),
                ..CLEAN
            });
            let stopped = line(ended.own, UNSENT, STOPPED);
            assert_eq!(ended.status, 2);
            assert_eq!(ended.line, Some(format!("kestrike-soak: {stopped}")));
            assert!(!ended.sent.contains(&unregister(ended.own)));
            assert_eq!(ended.rows, [(ended.own, true)]);
            assert!(ended.detached);
        },
    );
}

#[test]
fn a_stop_refused_behind_the_release_exits_2_and_says_that_the_registration_is_removed() {
    in_a_child(
        "a_stop_refused_behind_the_release_exits_2_and_says_that_the_registration_is_removed",
        || {
            let ended = soaked(&Soaked {
                address: "scripted:soak-run-refused",
                refuses_stop: true,
                ..CLEAN
            });
            let line = ended.line.expect("the stop's error");
            assert_eq!(ended.status, 2, "{line}");
            assert!(line.starts_with("kestrike-soak: unregister: "), "{line}");
            let said = "; ahead of this stop a Report showed the run's registration removed";
            assert!(line.ends_with(said), "{line}");
            assert_eq!(ended.rows, []);
            assert!(!ended.detached, "the refused stop keeps the controller");
        },
    );
}

/// The environment's teardown behind the drain runs under the watchdog, whose park prints these lines.
#[test]
fn a_park_behind_a_refused_drain_names_the_drain_s_error_and_the_removed_registration() {
    in_a_child(
        "a_park_behind_a_refused_drain_names_the_drain_s_error_and_the_removed_registration",
        || {
            let error = super::bound::drain(&mut undrained_storage())
                .expect_err("premise: the platform refuses the drain's first unmap");
            let ended = soaked(&Soaked {
                address: "scripted:soak-run-undrained",
                refuses_unmap: true,
                ..CLEAN
            });
            assert!(ended.detached, "premise: the stop was proven");
            assert_eq!(ended.rows, [], "premise: the release removed the row");
            let line = format!(
                "kestrike-soak: {error}; ahead of this drain a Report showed the run's registration removed"
            );
            assert_eq!(
                connect::ahead_of_a_park(None),
                Some(format!("{line}\n{PARK_ACT}"))
            );
            assert_eq!((ended.status, ended.line), (2, Some(line)));
        },
    );
}

#[test]
fn a_park_of_the_stop_behind_a_completed_release_says_that_a_report_showed_the_registration_removed()
 {
    in_a_child(
        "a_park_of_the_stop_behind_a_completed_release_says_that_a_report_showed_the_registration_removed",
        || {
            let Parked { why, rows, printed } = parked("stop-park-lines", || {
                let _ = soaked(&Soaked {
                    address: "scripted:soak-run-parked",
                    outlasted: true,
                    ..CLEAN
                });
            });
            assert_eq!(
                (why.as_str(), rows),
                ("the controller's stop stayed unproven", vec![]),
                "premise: the park of the stop, behind a release that ended the run's row"
            );
            assert_eq!(
                printed,
                format!(
                    "kestrike-soak: the soak recorded no failure ahead of this park, and a Report showed the run's registration removed\n\
                     {PARK_ACT}\n\
                     kestrike: the controller's stop stayed unproven; custody stays held until the host is contained\n\
                     kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n"
                ),
                "what the run recorded and what its release showed, the park's act, then the park's notice"
            );
        },
    );
}
