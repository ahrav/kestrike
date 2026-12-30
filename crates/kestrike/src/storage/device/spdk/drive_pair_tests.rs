use std::rc::Rc;

use super::*;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{Holding, Pair, Registrant};
use crate::failover::serving::{Machine, State as Authority};
use crate::storage::device::spdk::reservation_tests::{
    arena_with_len, ended_preempt, lineage_preempt, self_preempt, serving_over,
};
use crate::storage::gate_fixture::{encode_report, foreign, own, pend};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume::RawRead;
use crate::storage::volume_fixture::ServingTime;
use crate::storage::{
    AuthorityRefusal, Buffer, ExtentLocator, ReportError, ReservationCommand, ReservationLimits,
    ServingAuthority, Volume, parse_extended_report,
};

const VOLUME: &str = "vol-0123456789abcde21";
const INSTANCE: &str = "i-0123456789abcdef0";
const REPORT: ReservationCommand = ReservationCommand::Report { not_before: 0 };
const REPORT_LEN: usize = 320;
const CONFLICT: u16 = 0x83 << 1;
const INTERNAL: u16 = 0x06 << 1;

fn reservations() -> ReservationLimits {
    ReservationLimits::new(3, 2, 10, 20).unwrap()
}

fn bounds() -> Bounds {
    Bounds::new(3, 1, 100, 10, 10, 0).unwrap()
}

fn row(pair: Pair, holder: bool) -> Registrant {
    Registrant {
        cntlid: 1,
        holder,
        pair,
    }
}

fn shows(rows: &[Registrant]) {
    SCRIPT.with_borrow_mut(|script| script.report_bytes = encode_report(2, rows));
}

fn registered(case: &str) -> (SpdkDisk<'static, Scripted>, NvmeBinding) {
    let (mut disk, entry) = held(case, 2);
    disk.set_own(own());
    disk.set_reservation_limits(reservations());
    let entry = NvmeBinding {
        volume: VOLUME.to_owned(),
        kind: DeviceKind::Ebs,
        ..entry
    };
    (disk, entry)
}

fn shared(case: &str) -> Lender {
    let (disk, entry) = registered(case);
    let drive = over(disk, CONFIG, &entry, 2);
    sectored(drive.map_err(|(refusal, _)| refusal).unwrap())
}

fn record_of(pair: Pair, volume: &str, instance: &str) -> LocalRecord {
    let binding = Binding {
        instance: instance.to_owned(),
        volume: volume.to_owned(),
        attachment: "attachment".to_owned(),
    };
    LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes())).unwrap()
}

struct Reporter {
    disk: Driver,
    buffer: Buffer<'static>,
}

impl Reporter {
    fn new(drive: &mut Lender, range: usize) -> Self {
        let env = Box::leak(Box::new(Environment::detached()));
        let arena = &*Box::leak(Box::new(registration_tests::new_arena()));
        let registration = Box::leak(Box::new(registration_tests::ready(env, arena)));
        let seat = drive.lend(range).unwrap();
        let mut disk = Driver::seated(seat, registration, record_of(own(), VOLUME, INSTANCE));
        disk.enable_reservations(registration).unwrap();
        let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        buffer.bytes_mut().fill(UNREAD);
        Self { disk, buffer }
    }

    fn submit(&mut self, token: u64, command: ReservationCommand) -> Result<(), RefusalReason> {
        if !command.is_report() {
            command.encode(&mut self.buffer.bytes_mut()[..16]);
        }
        let place = self.buffer.range(4096).unwrap();
        let memory = DmaRange::new(place.addr(), place.offset(), command.len(reservations()));
        let token = CommandToken::from_raw(token);
        // SAFETY: `self.buffer` stays the command's until its terminal or a proven stop.
        let taken = unsafe { self.disk.submit_reservation(token, command, memory) };
        taken.map_err(|refusal| refusal.reason)
    }

    fn pick(&mut self) -> Vec<(u64, u16)> {
        picked(&mut self.disk, 4)
    }
}

fn read(owner: &Reporter) -> Result<(u32, Holding), ReportError> {
    let bytes = &owner.buffer.bytes()[..REPORT_LEN];
    owner.disk.check_reservation_report(bytes)?;
    let mut rows = [row(own(), false); 4];
    let limits = owner.disk.reservation_limits().unwrap();
    let report = parse_extended_report(bytes, limits, 0, &mut rows)?;
    Ok((report.regctl, report.holding(&bounds())))
}

#[test]
fn a_lent_driver_reports_on_its_range_s_own_pair_and_reads_the_holder_and_its_key() {
    let mut drive = shared("report");
    let mut owners = [0, 1].map(|range| Reporter::new(&mut drive, range));
    let rekeyed = Pair {
        key: foreign().key,
        ..own()
    };
    let answers: [(&[Registrant], _); 4] = [
        (&[row(own(), true)], Ok((1, Holding::One(own())))),
        (
            &[row(own(), false), row(foreign(), true)],
            Ok((2, Holding::One(foreign()))),
        ),
        (
            &[row(own(), true), row(own(), false)],
            Err(ReportError::DuplicateOwnHostId { records: 2 }),
        ),
        (&[row(rekeyed, true)], Err(ReportError::OwnHostIdKey)),
    ];
    for (range, owner) in owners.iter_mut().enumerate() {
        assert_eq!(owner.disk.pair(), Some(own()), "range {range}");
        for (token, (rows, answer)) in answers.iter().enumerate() {
            shows(rows);
            let (from, token) = (calls().len(), token as u64);
            assert_eq!(owner.submit(token, REPORT), Ok(()), "range {range}");
            assert_eq!(pairs_of(Call::Report, from), [range]);
            assert_eq!(owner.pick(), [(token, 0)], "range {range}");
            assert_eq!(read(owner), *answer, "range {range}, answer {token}");
        }
    }
    assert_eq!(controller_calls(), 0, "{:?}", calls());
}

#[test]
fn two_lent_drivers_report_in_one_period_and_neither_answer_reaches_the_other() {
    let mut drive = shared("two-reports");
    let [mut first, mut second] = [0, 1].map(|range| Reporter::new(&mut drive, range));
    stall();
    shows(&[row(own(), true)]);
    assert_eq!(first.submit(5, REPORT), Ok(()));
    shows(&[row(own(), false), row(foreign(), true)]);
    assert_eq!(second.submit(5, REPORT), Ok(()));
    assert_eq!((first.pick(), second.pick()), (vec![], vec![]), "premise");
    finish();
    assert_eq!(second.pick(), [(5, 0)]);
    assert_eq!(read(&second), Ok((2, Holding::One(foreign()))));
    assert!(
        first.buffer.bytes()[..REPORT_LEN]
            .iter()
            .all(|byte| *byte == UNREAD),
        "the second range's answer leaves the first range's bytes as they were"
    );
    assert_eq!(first.pick(), [(5, 0)], "the first range's own answer");
    assert_eq!(read(&first), Ok((1, Holding::One(own()))));
    assert_eq!(read(&second), Ok((2, Holding::One(foreign()))));
}

#[test]
fn a_lent_driver_refuses_each_command_that_changes_the_reservation_ahead_of_the_native_layer() {
    let mut drive = shared("controls");
    let mut owners = [0, 1].map(|range| Reporter::new(&mut drive, range));
    let (own, other) = (own(), foreign());
    let controls = [
        ReservationCommand::Register { new: own.key },
        ReservationCommand::Acquire { current: own.key },
        ReservationCommand::PreemptAndAbort(self_preempt(own)),
        ReservationCommand::PreemptLineage(lineage_preempt(own, other)),
        ReservationCommand::PreemptEnded(ended_preempt(own)),
        ReservationCommand::Register { new: other.key },
        ReservationCommand::PreemptAndAbort(self_preempt(other)),
    ];
    for owner in &mut owners {
        let before = calls().len();
        for control in controls {
            assert_eq!(
                owner.submit(0, control),
                Err(RefusalReason::HolderOnly),
                "{control:?}"
            );
        }
        assert_eq!(calls().len(), before, "a refusal makes no native call");
        shows(&[row(own, true)]);
        assert_eq!(owner.submit(0, REPORT), Ok(()), "the driver runs on");
        assert_eq!(owner.pick(), [(0, 0)]);
    }
}

#[test]
fn a_report_that_fails_is_no_failed_write_and_its_range_drains_and_is_lent_again() {
    for status in [INTERNAL, CONFLICT] {
        let mut drive = shared(&format!("failed-report-{status:x}"));
        let [mut failing, mut sibling] = [0, 1].map(|range| Reporter::new(&mut drive, range));
        SCRIPT.with_borrow_mut(|script| script.status.push_back(status));
        assert_eq!(failing.submit(1, REPORT), Ok(()));
        assert_eq!(failing.pick(), [(1, status)], "the status passes through");
        assert_eq!(failing.disk.quiesce(), QuiesceStatus::Stopped, "{status:x}");
        assert_eq!(drive.turn(0), Turn::Lending, "{status:x}");
        assert!(!sibling.disk.lost(), "{status:x}");
        shows(&[row(own(), true)]);
        assert_eq!(sibling.submit(1, REPORT), Ok(()), "the sibling serves on");
        assert_eq!(sibling.pick(), [(1, 0)]);
        assert!(drive.lend(0).is_ok(), "{status:x}: the range is lent again");
    }
}

type Tenure = Volume<'static, 'static, TestPlatform, Driver>;

fn serving(drive: &mut Lender, range: usize, time: &Rc<std::cell::Cell<u64>>) -> Tenure {
    let arena = &*Box::leak(Box::new(arena_with_len(16_384)));
    let mut storage = crate::storage::owner_fixture::hardware_storage_on(512 << 10, 3 * 16_384, 64);
    storage.read_commands = 4;
    let env = Box::leak(Box::new(Environment::detached()));
    let leased = &*Box::leak(Box::new(registration_tests::new_arena()));
    let registration = Box::leak(Box::new(registration_tests::ready(env, leased)));
    let seat = drive.lend(range).unwrap();
    let mut disk = Driver::seated(seat, registration, record_of(own(), VOLUME, INSTANCE));
    let backing = arena.backing();
    disk.reservation_registered = Some((backing.base().as_ptr().addr(), backing.extent()));
    let session = crate::storage::next_session();
    let machine = Machine::new(bounds(), &session);
    let clock = Box::new(ServingTime(Rc::clone(time)));
    let mut authority = ServingAuthority::new(bounds(), machine, clock, session);
    pend(&mut authority, own());
    let volume = serving_over(Box::leak(Box::new(storage)), arena, disk, authority);
    assert_eq!(volume.authority_report().state, Authority::Serving);
    volume
}

fn polled(volume: &mut Tenure) -> (Authority, Option<AuthorityRefusal>) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..2 {
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    let report = volume.authority_report();
    (report.state, report.refusal)
}

fn reads(volume: &mut Tenure) {
    let request = RawRead {
        locator: ExtentLocator::new(0, 1).unwrap(),
        key: [7; 32],
        allocation: 1,
        session: volume.session(),
        version: 0,
    };
    volume.read_raw(&request, u64::MAX).unwrap();
}

#[test]
fn a_preempt_by_another_host_ends_each_owner_by_its_own_report_or_its_own_command() {
    let deposed = Some(AuthorityRefusal::ForeignHigher);
    let refused = Some(AuthorityRefusal::Conflict);
    for (first, by_command) in [(0, true), (1, true), (0, false), (1, false)] {
        let case = format!("preempted-{first}-{by_command}");
        let mut drive = shared(&case);
        let times = [0, 1].map(|_| Rc::new(std::cell::Cell::new(0)));
        shows(&[row(own(), true)]);
        let mut owners = [0, 1].map(|range| serving(&mut drive, range, &times[range]));
        times.iter().for_each(|time| time.set(9));
        for owner in &mut owners {
            assert_eq!(polled(owner).0, Authority::Serving, "{case}: premise");
        }
        shows(&[row(foreign(), true)]);
        times[first].set(10);
        assert_eq!(polled(&mut owners[first]), (Authority::Withdrawn, deposed));
        let sibling = &mut owners[1 - first];
        assert_eq!(
            sibling.authority_report().state,
            Authority::Serving,
            "{case}: one owner's Report is no word to its sibling"
        );
        assert!(
            !sibling.is_lost(),
            "{case}: a deposed owner loses no device"
        );
        let ended = match by_command {
            true => {
                reads(sibling);
                SCRIPT.with_borrow_mut(|script| script.status.push_back(CONFLICT));
                refused
            }
            false => {
                times[1 - first].set(10);
                deposed
            }
        };
        assert_eq!(polled(sibling), (Authority::Withdrawn, ended), "{case}");
        assert_eq!(drive.turn(0), Turn::Lending, "{case}: no loss is recorded");
        for mut owner in owners {
            owner.close();
        }
    }
}

#[test]
fn a_drive_lends_under_a_pair_its_holder_passed_the_gate_with_and_refuses_each_other_holder() {
    type Edit = fn(&mut SpdkDisk<'static, Scripted>, &mut SpdkConfig);
    let rows: [(&str, u8, Edit, LendRefusal); 5] = [
        (
            "gate-shut",
            2,
            |disk, _| disk.medium_withheld = true,
            LendRefusal::Driver,
        ),
        (
            "no-limits",
            2,
            |disk, _| disk.reservation_limits = None,
            LendRefusal::Driver,
        ),
        ("no-pair", 2, |disk, _| disk.own = None, LendRefusal::Driver),
        (
            "no-room",
            2,
            |_, config| config.queue_depth = 2,
            LendRefusal::Config,
        ),
        (
            "four",
            4,
            |_, _| {},
            LendRefusal::Pairs {
                granted: 2,
                ranges: 4,
            },
        ),
    ];
    for (case, count, edit, refusal) in rows {
        let (mut disk, entry) = registered(case);
        let mut config = CONFIG;
        edit(&mut disk, &mut config);
        let before = calls().len();
        let refused = over(disk, config, &entry, count).err();
        assert_eq!(refused.map(|(refusal, _)| refusal), Some(refusal), "{case}");
        assert_eq!(calls().len(), before, "{case}: ahead of the native layer");
    }
}

#[test]
fn a_range_of_a_shared_volume_keeps_the_volume_s_name_and_takes_no_record_of_another_pair() {
    let setup = crate::bind::authority_tests::Setup::new();
    let sample = crate::failover::assignment_tests::record();
    let instance = sample.binding().instance.clone();
    let mut drive = shared("record");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut lent = |drive: &mut Lender, range: usize, record| {
        let seat = drive.lend(range).unwrap();
        assert_eq!(seat.entry().volume, VOLUME, "range {range}");
        assert_eq!(seat.slice().base, range as u64 * SLICE);
        let places = (setup.host(), &setup.lock);
        let disk = SpdkDisk::<'_, Scripted, Lent>::lent(seat, places, &mut registration, record);
        disk.map(|mut disk| {
            let held = (disk.own(), disk.medium_withheld());
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
            (registration.device_stopped(disk.stop_proof().unwrap())).unwrap();
            held
        })
    };
    let rekeyed = Pair {
        key: foreign().key,
        ..own()
    };
    let renamed = Pair {
        exhid: foreign().exhid,
        ..own()
    };
    for range in 0..2 {
        for other in [rekeyed, renamed] {
            let record = record_of(other, VOLUME, &instance);
            let refused = Err(SpdkAttachError::Authority(AdmissionError::Key));
            assert_eq!(lent(&mut drive, range, record), refused, "{other:?}");
            assert_eq!(drive.turn(0), Turn::Lending, "the seat's range is freed");
        }
        let record = record_of(own(), VOLUME, &instance);
        assert_eq!(lent(&mut drive, range, record), Ok((own(), true)));
        assert_eq!(drive.turn(0), Turn::Lending);
    }
}

#[test]
fn a_leased_range_of_a_shared_volume_installs_no_authority_of_another_pair() {
    let setup = crate::bind::authority_tests::Setup::new();
    let mut drive = shared("leased-pair");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let (rekeyed, renamed) = (
        Pair {
            key: foreign().key,
            ..own()
        },
        Pair {
            exhid: foreign().exhid,
            ..own()
        },
    );
    for (pair, installs) in [(rekeyed, false), (renamed, false), (own(), true)] {
        let leased = Leased::new(drive.lend(1).unwrap(), &setup.lock, &mut registration);
        let record = record_of(pair, VOLUME, INSTANCE);
        let authority = crate::bind::AttachAuthority::of(record, leased.entry().clone());
        let (held, mut disk) = match leased.installed(authority) {
            Ok(disk) => (disk.pair(), disk),
            Err(disk) => (disk.pair(), *disk),
        };
        assert_eq!(held, installs.then_some(pair), "{pair:?}");
        assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
        (registration.device_stopped(disk.stop_proof().unwrap())).unwrap();
        drop(disk);
        assert_eq!(drive.turn(0), Turn::Lending);
    }
}

#[test]
fn a_drive_with_no_pair_lends_drivers_that_answer_every_reservation_command_unsupported() {
    let mut drive = lender("no-pair-lent");
    assert!(!drive.leads(), "no range of a local drive follows another");
    let mut lent = owner(&mut drive, 0);
    assert_eq!(lent.disk.reservation_limits(), None);
    let own = lent.disk.own();
    let before = calls().len();
    for command in [REPORT, ReservationCommand::Register { new: own.key }] {
        let place = NonNull::from(&mut *lent.pages).cast();
        let memory = DmaRange::new(place, 0, 16);
        let token = CommandToken::from_raw(0);
        // SAFETY: `lent.pages` outlives the call. On refusal, the pointer to `lent.pages` is confined to the call.
        let refused = unsafe { lent.disk.submit_reservation(token, command, memory) };
        assert_eq!(refused.unwrap_err().reason, RefusalReason::Unsupported);
    }
    assert_eq!(calls().len(), before);
}

#[test]
fn a_led_volume_splits_and_each_range_opens_by_one_report_on_its_own_queue_pair() {
    use crate::failover::records::{Follow, ShardRecord};
    use crate::failover::restart::tests as restart_tests;
    use crate::host::fencer_tests::fencer_of;
    use crate::host::recover::Sources;
    use crate::host::recover::split::{Ranges, lead, opened};
    use crate::storage::device::connect::{ConnectError, connect_seat};
    use crate::storage::gate_fixture::Ticking;
    use crate::storage::store_tests::{client, seed_shard, shard};
    let _split = crate::host::plan::SplitVolumes::admitted();
    let (host, time) = (
        crate::host::HostGate::qualified(),
        crate::host::time_namespace::Source::INITIAL,
    );
    let (own, second) = (
        restart_tests::own(),
        crate::net::ownership::Shard::new(shard().get() + 1).unwrap(),
    );
    let ranged = |shard, index, attempts| ShardRecord {
        shard,
        standby: None,
        spare: None,
        follow: Some(Follow {
            leader: crate::storage::store_tests::shard(),
            range: Split::new(2, index).unwrap(),
            under: 0,
        }),
        ..restart_tests::shard_record(attempts)
    };
    let store = restart_tests::store(ranged(shard(), 0, 4), restart_tests::volume_record());
    seed_shard(&store, ranged(second, 1, 0));
    let (mut disk, entry) = held("led", 2);
    disk.set_own(own);
    disk.set_reservation_limits(crate::storage::gate_fixture::limits());
    let sectors = [0, DEPTH - 1].map(|at| disk.slots.as_ref().unwrap().context(at).addr());
    scripted_sector(sectors, 512);
    let entry = NvmeBinding {
        volume: crate::failover::assignment_tests::record()
            .binding()
            .volume
            .clone(),
        kind: DeviceKind::Ebs,
        ..entry
    };
    shows(&[row(own, true)]);
    let steps = Ticking::default();
    let (env, arena) = (
        Environment::detached(),
        crate::storage::gate_fixture::arena_with(16, 9),
    );
    let registration = registration_tests::ready(&env, &arena);
    (disk.registration, disk.ready) = (registration.id(), registration.readiness());
    disk.enable_reservations(&registration).unwrap();
    let inputs = crate::host::recover_tests::inputs();
    let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    let led = lead(
        (&host, &time),
        Ranges {
            count: 2,
            followers: &[second],
        },
        &inputs,
        |_, _, _, _| Ok(()),
        Sources {
            client: &mut client(&store),
            local: &mut crate::failover::fresh::tests::holding(
                &Default::default(),
                crate::failover::assignment_tests::record(),
            ),
            plane: &mut crate::failover::fresh::tests::plane(),
            refusals: &mut Default::default(),
        },
        fencer_of(disk, own, &arena, &steps),
        (&mut status, 0),
    );
    let led = led
        .unwrap_or_else(|ended| panic!("the holder ended {:?} by {:?}", ended.exit, ended.cause));
    let drive = over(led.disk, CONFIG, &entry, 2).map_err(|(refusal, _)| refusal);
    let mut drive = sectored(drive.unwrap());
    assert!(drive.leads(), "a registered pair makes range 0 lead");
    let setup = crate::bind::authority_tests::Setup::new();
    let record = crate::failover::assignment_tests::record();
    for (range, of) in [shard(), second].into_iter().enumerate() {
        let (env, arena) = (
            Environment::detached(),
            crate::storage::gate_fixture::arena_with(16, 9),
        );
        let mut registration = registration_tests::ready(&env, &arena);
        let seat = drive.lend(range).unwrap();
        let from = calls().len();
        let held = (setup.host(), &setup.lock);
        SCRIPT.with_borrow_mut(|script| script.registers.push_back((1, 1)));
        let (driver, pair) = connect_seat(held, &mut registration, seat, record.clone())
            .unwrap_or_else(|error| match error {
                ConnectError::Attach(why) => panic!("range {range}: {why:?}"),
                _ => panic!("range {range} has no ready driver"),
            });
        let tenure = opened(
            (&host, &time),
            led.parts.part(range).unwrap(),
            &inputs.of_shard(of),
            &mut client(&store),
            fencer_of(driver, pair, &arena, &steps),
            Box::new(Ticking::default()),
            (&mut status, 0),
        );
        let tenure = tenure
            .unwrap_or_else(|end| panic!("range {range} ended {:?} by {:?}", end.exit, end.cause));
        assert_eq!(pairs_of(Call::Report, from), [range], "range {range}");
        assert_eq!(tenure.target().attempts, [5, 1][range], "range {range}");
    }
}

fn owner_of(drive: &mut Lender, range: usize) -> Owner {
    let env = Box::leak(Box::new(Environment::detached()));
    let arena = Box::leak(Box::new(registration_tests::new_arena()));
    let registration = Box::leak(Box::new(registration_tests::ready(env, arena)));
    let seat = drive.lend(range).unwrap();
    let mut disk = Driver::seated(seat, registration, record_of(own(), VOLUME, INSTANCE));
    let facts = disk.facts.clone();
    disk.set_facts_as(DeviceKind::Ebs, facts);
    let mut pages = vec![0u8; drive.limits.depth as usize * PAGE].into_boxed_slice();
    let base = pages.as_mut_ptr().addr();
    disk.registered = Some((base, usize::MAX - base));
    disk.medium_withheld = false;
    Owner {
        disk,
        pages,
        registration,
    }
}

#[test]
fn a_follower_s_stop_drains_its_own_pair_and_sends_the_controller_and_the_reservation_nothing() {
    follower_stop(false);
}

#[test]
#[should_panic(expected = "a follower's stop sends no controller command")]
fn negative_control_a_follower_stopped_by_the_controller_s_disable_is_read() {
    follower_stop(true);
}

/// The owner of range 1 of a shared volume stops with a write out, and range 0 serves through it. The range is lent
/// again behind the write's answer alone. `disable` stops it as the owner of a whole volume stops.
fn follower_stop(disable: bool) {
    let mut drive = shared(&format!("follower-stop-{disable}"));
    let (mut leading, mut following) = (owner_of(&mut drive, 0), owner_of(&mut drive, 1));
    stall();
    assert_eq!(following.submit(true, 0, 0), Ok(()));
    assert_eq!(leading.submit(true, 0, 0), Ok(()));
    let (from, before) = (calls().len(), controller_calls());
    let reserved = [Call::Register, Call::Acquire, Call::Report].map(count);
    assert_eq!(following.disk.quiesce(), QuiesceStatus::Pending);
    for turn in 0..4 {
        assert_eq!(drive.turn(turn), Turn::Lending);
        assert_eq!(following.disk.quiesce(), QuiesceStatus::Pending);
        assert_eq!(drive.lend(1).err(), Some(LendRefusal::Taken));
        assert!(following.disk.stop_proof().is_none(), "its write is out");
    }
    finish();
    assert_eq!(leading.pick(4), [(0, 0)], "range 0 serves through the stop");
    assert_eq!(leading.submit(false, 1, 1), Ok(()));
    assert_eq!(following.disk.quiesce(), QuiesceStatus::Stopped);
    assert!(following.disk.stop_proof().is_some());
    if disable {
        let _ = drive.disk.quiesce();
    }
    assert_eq!(
        controller_calls(),
        before,
        "a follower's stop sends no controller command"
    );
    let reserves = [Call::Register, Call::Acquire, Call::Report].map(count);
    assert_eq!(
        reserves, reserved,
        "a follower's stop sends no reservation command"
    );
    assert!(
        pairs_of(Call::Poll, from).contains(&1),
        "it polls its own pair"
    );
    assert_eq!(drive.turn(9), Turn::Lending);
    assert!(drive.lend(1).is_ok(), "the range is lent again");
    assert_eq!(leading.pick(4), [(1, 0)]);
}
