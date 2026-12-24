use super::tests::{
    Card, Fault, holder, host, own, restart, sample, shard_now, shard_record, standby_host,
    standby_pair, store as seeded, volume_id, volume_record, writes,
};
use super::*;
use crate::failover::attachments::InstanceId;
use crate::failover::records::{AttachmentEvent, ERA, EventKind, Host, Namespace, RecordedPair};
use crate::failover::takeover::tests as takeover_tests;
use crate::failover::takeover::{Next, Takeover};
use crate::storage::store::sim::{Arm, MemLog, Recorder, Request, Shared};
use crate::storage::store::{Item, Outcome, Unavailable, Write};
use crate::storage::store_tests::{client, shard};

const TAKEN: u32 = 5;
const TO_REPORT: [&str; 4] = ["start", "ready", "host", "report"];
const EXIT: [&str; 7] = [
    "start", "ready", "host", "report", "register", "acquire", "report",
];

fn carrier(attempts: u32) -> Committed {
    Committed::planted(shard(), volume_id(), Target::of(&shard_record(attempts)))
}

fn fenced() -> VolumeRecord {
    let former = (standby_host(), standby_pair());
    let attached = takeover_tests::lineage_on(volume_id(), former, &[(host(), own())]);
    takeover_tests::marked_for(attached, standby_host())
}

fn row(pair: Pair, cntlid: u16) -> Registrant {
    Registrant {
        holder: false,
        ..holder(pair, cntlid)
    }
}

struct World {
    volume: VolumeRecord,
    behind: Option<Committed>,
    card: Card,
}

impl World {
    fn open() -> Self {
        let mut card = Card::new();
        (card.entries, card.rtype) = (Vec::new(), 0);
        Self {
            volume: fenced(),
            behind: Some(carrier(TAKEN)),
            card,
        }
    }

    fn store(&self) -> Shared {
        seeded(shard_record(TAKEN), self.volume.clone())
    }

    fn restart(&self) -> Restart<'static> {
        Restart {
            behind: self.behind,
            ..restart()
        }
    }
}

fn former(volume: &mut VolumeRecord) -> &mut AttachmentEvent {
    let entry = |event: &&mut AttachmentEvent| {
        event.host == standby_host() && event.kind != EventKind::Detach
    };
    volume.events.iter_mut().find(entry).unwrap()
}

fn gone(volume: &mut VolumeRecord, instance: InstanceId) -> u32 {
    let seq = volume.next;
    volume.next += 1;
    volume.events.push(AttachmentEvent {
        seq,
        kind: EventKind::Gone,
        host: Host::new(host().get() + 7).unwrap(),
        era: ERA,
        instance: Some(instance),
    });
    seq
}

fn spare_instance() -> InstanceId {
    InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap()
}

fn numbered(at: u8, seq: u32) -> Pair {
    Pair {
        exhid: Exhid::new([0x70 + at; 16]).unwrap(),
        key: crate::failover::records::attachment_key(seq).unwrap(),
    }
}

fn controllers(rows: u32) -> Vec<Registrant> {
    (1..=u16::try_from(rows).unwrap())
        .map(|cntlid| row(standby_pair(), cntlid))
        .collect()
}

fn n_reg() -> u32 {
    restart().bounds.registrant_max()
}

type Edit = fn(&mut World);

const CLOSED: [(&str, Edit); 18] = [
    ("no carrier", |world| world.behind = None),
    ("a carrier of an earlier target", |world| {
        world.behind = Some(carrier(TAKEN - 1));
    }),
    ("a carrier of an earlier generation", |world| {
        let target = Target::of(&shard_record(TAKEN));
        let generation = target.generation.get() + 1;
        let target = Target {
            generation: crate::net::ownership::ShardGeneration::new(generation).unwrap(),
            ..target
        };
        world.behind = Some(Committed::planted(shard(), volume_id(), target));
    }),
    ("a carrier of another volume", |world| {
        let another = crate::failover::records::VolumeId::new("vol-0c").unwrap();
        let target = Target::of(&shard_record(TAKEN));
        world.behind = Some(Committed::planted(shard(), another, target));
    }),
    ("a carrier of another shard", |world| {
        let another = Shard::new(shard().get() + 1).unwrap();
        let target = Target::of(&shard_record(TAKEN));
        world.behind = Some(Committed::planted(another, volume_id(), target));
    }),
    ("type 2 with no row", |world| world.card.rtype = 2),
    ("type 2 with rows that hold nothing", |world| {
        world.card.rtype = 2;
        world.card.entries = vec![row(standby_pair(), 1), row(own(), 2)];
    }),
    ("a registrant whose entry records no pair", |world| {
        let seq = gone(&mut world.volume, spare_instance());
        world.card.entries = vec![row(numbered(0, seq), 1)];
    }),
    ("an ended entry with no mark", |world| {
        world.volume.events.pop();
        world.volume.next -= 1;
    }),
    ("a live attach of the former owner", |world| {
        let former = (standby_host(), standby_pair());
        world.volume = takeover_tests::lineage_on(volume_id(), former, &[(host(), own())]);
        self::former(&mut world.volume).instance = Some(spare_instance());
    }),
    ("a live attach of a third host", |world| {
        world.volume = takeover_tests::with_b(world.volume.clone());
    }),
    ("a detached host in the older format", |world| {
        let former = (standby_host(), standby_pair());
        world.volume = takeover_tests::lineage_on(volume_id(), former, &[(host(), own())]);
        (world.volume.push(EventKind::Detach, standby_host(), ERA)).unwrap();
    }),
    ("the older format with no other host", |world| {
        world.volume = volume_record();
    }),
    ("a marked entry on this instance", |world| {
        former(&mut world.volume).instance = Some(restart().holder.instance);
    }),
    ("a gone entry on this instance", |world| {
        gone(&mut world.volume, restart().holder.instance);
    }),
    ("a full table", |world| {
        world.card.entries = controllers(n_reg())
    }),
    ("the own row beside a full table", |world| {
        world.card.entries = controllers(n_reg());
        world.card.entries.push(row(own(), 90));
    }),
    ("a full table with one more row", |world| {
        world.card.entries = controllers(n_reg() + 1);
    }),
];

#[test]
fn each_closed_condition_of_the_exit_keeps_the_unheld_refusal_with_no_write_and_no_command() {
    for (name, close) in CLOSED {
        let mut world = World::open();
        close(&mut world);
        let store = world.store();
        let before = writes(&store);
        let refused = world
            .restart()
            .run(&mut client(&store), &sample(), &mut world.card)
            .expect_err(name);
        let read = Target::of(&shard_record(TAKEN));
        let unheld = Refused {
            check: Check::Unheld,
            flip: None,
            recovery: Some(read),
        };
        assert_eq!(refused, unheld, "{name}");
        assert_eq!(world.card.log, TO_REPORT, "{name}");
        assert_eq!(writes(&store), before, "{name}: no write");
    }
}

fn listed_at_n_reg(world: &mut World) {
    world.card.entries = controllers(n_reg() - 1);
    world.card.entries.push(row(own(), 90));
}

#[test]
fn the_exit_registers_where_report_1_lists_no_own_row_and_acquires_over_every_open_table() {
    let rows: [(&str, Edit, bool); 6] = [
        ("no row", |_| {}, true),
        (
            "room for one row",
            |world| world.card.entries = controllers(n_reg() - 1),
            true,
        ),
        (
            "the former owner's row",
            |world| world.card.entries = vec![row(standby_pair(), 1)],
            true,
        ),
        (
            "the own row",
            |world| world.card.entries = vec![row(own(), 1), row(standby_pair(), 2)],
            false,
        ),
        ("the own row in a full table", listed_at_n_reg, false),
        (
            "a gone host of another instance",
            |world| {
                gone(&mut world.volume, spare_instance());
            },
            true,
        ),
    ];
    for (name, edit, registers) in rows {
        let mut world = World::open();
        edit(&mut world);
        let store = world.store();
        let restarted = world
            .restart()
            .run(&mut client(&store), &sample(), &mut world.card)
            .unwrap_or_else(|refused| panic!("{name}: {refused:?}"));
        let commands: Vec<&str> = (EXIT.into_iter())
            .filter(|command| registers || *command != "register")
            .collect();
        assert_eq!(world.card.log, commands, "{name}");
        assert_eq!(shard_now(&store), shard_record(TAKEN + 1), "{name}");
        let session = restarted.session();
        let bumped = Target::of(&shard_record(TAKEN + 1));
        assert_eq!(session.target(), bumped, "{name}");
        assert_eq!(restarted.fenced().own(), own(), "{name}");
        assert!(!restarted.lineage(), "{name}");
        let holders: Vec<Pair> = (world.card.entries.iter())
            .filter(|entry| entry.holder)
            .map(|entry| entry.pair)
            .collect();
        assert_eq!(holders, [own()], "{name}");
        for page in 0..shard_record(TAKEN).pages.get() {
            let page = Key::Page(shard(), page);
            let read = client(&store).read::<crate::failover::records::CoveragePage>(page);
            let fence = read.unwrap().value().fence;
            assert_eq!(fence, session.get(), "{name}: {page:?}");
        }
    }
}

#[test]
fn a_former_owner_s_holding_row_takes_the_lineage_arm_behind_a_carrier() {
    let holding = |edit: Edit| {
        let mut world = World::open();
        world.card.rtype = 2;
        world.card.entries = vec![holder(standby_pair(), 1)];
        edit(&mut world);
        let store = world.store();
        let restart = world.restart();
        let run = restart.run(&mut client(&store), &sample(), &mut world.card);
        (run, world.card)
    };
    let (run, card) = holding(|_| {});
    let restarted = run.expect("the mark admits the preempt");
    assert!(restarted.lineage());
    assert_eq!(card.preempted, [standby_pair().key]);
    assert!(!card.log.contains(&"acquire"), "{:?}", card.log);

    let (run, card) = holding(|world| {
        world.volume.events.pop();
        world.volume.next -= 1;
    });
    let refused = run.expect_err("an entry with no mark");
    let read = Some(Target::of(&shard_record(TAKEN)));
    let expected = (Check::Unfenced, None, read);
    assert_eq!((refused.check, refused.flip, refused.recovery), expected);
    assert_eq!(card.log, TO_REPORT);
}

#[test]
fn an_unknown_registrant_and_another_shard_s_name_refuse_ahead_of_the_exit() {
    let read = Target::of(&shard_record(TAKEN));
    let mut world = World::open();
    let unknown = numbered(0, world.volume.next);
    world.card.entries = vec![row(unknown, 1)];
    let store = world.store();
    let before = writes(&store);
    let refused = (world.restart())
        .run(&mut client(&store), &sample(), &mut world.card)
        .unwrap_err();
    let judged = Check::NotHolding(NotSole::ReservationType);
    assert_eq!((refused.check, refused.flip), (judged, Some(read)));
    assert_eq!(world.card.log, TO_REPORT);
    assert_eq!(writes(&store), before);

    for (at, commands) in [(0, &TO_REPORT[..0]), (2, &TO_REPORT[..])] {
        let mut world = World::open();
        let store = world.store();
        let mut requests = parked(&store, at, names_another_shard);
        let refused = (world.restart())
            .run(&mut requests, &sample(), &mut world.card)
            .unwrap_err();
        let judged = Check::Volume(Trigger::VolumeState);
        assert_eq!((refused.check, refused.flip), (judged, Some(read)), "{at}");
        assert_eq!(world.card.log, commands, "{at}");
        assert_eq!(shard_now(&store), shard_record(TAKEN), "{at}: no bump");
    }
}

type Step = fn(&Shared);

struct Parked {
    inner: Shared,
    ahead: usize,
    step: Option<Step>,
}

impl Parked {
    fn arrive(&mut self) {
        match self.ahead.checked_sub(1) {
            Some(ahead) => self.ahead = ahead,
            None => {
                if let Some(step) = self.step.take() {
                    step(&self.inner);
                }
            }
        }
    }
}

impl Store for Parked {
    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.arrive();
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.arrive();
        self.inner.write(key, write)
    }
}

fn parked(store: &Shared, ahead: usize, step: Step) -> Client<Parked, MemLog> {
    let requests = Parked {
        inner: store.clone(),
        ahead,
        step: Some(step),
    };
    Client::open(requests, MemLog::default()).unwrap()
}

fn names_another_shard(store: &Shared) {
    let another = Shard::new(shard().get() + 1);
    takeover_tests::rewrite_volume(store, |volume| volume.shard = another);
}

fn attaches_a_third_host(store: &Shared) {
    takeover_tests::attach_b(store);
}

fn binds_the_former_owner_to_this_instance(store: &Shared) {
    takeover_tests::rewrite_volume(store, |volume| {
        former(volume).instance = Some(restart().holder.instance);
    });
}

fn ends_the_own_attach(store: &Shared) {
    takeover_tests::rewrite_volume(store, |volume| {
        *volume = takeover_tests::marked_for(volume.clone(), host());
    });
}

fn bumps_the_shard_record(store: &Shared) {
    let mut writer = client(store);
    let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    writer.bump(&read).unwrap();
}

fn takes_the_shard_over(store: &Shared) {
    let mut writer = client(store);
    let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let target = Target::of(read.value());
    let named = writer.designate(&read, target, standby_host()).unwrap();
    writer.take_over(&named, target, standby_host()).unwrap();
}

fn fails_the_next_read(store: &Shared) {
    store.schedule(Arm::Unavailable);
}

const VOLUME_REREAD: usize = 4;
const SHARD_REREAD: usize = 5;
const LAST_SHARD_READ: usize = 7;

fn confirmed(check: Check) -> Check {
    Check::UnheldExit(Lineage::Confirm(Box::new(check)))
}

#[test]
fn a_record_that_moves_behind_the_exit_s_bump_holds_with_no_later_command_and_no_flip() {
    let superseded = || Check::UnheldExit(Lineage::Superseded);
    let unread = || Check::UnheldExit(Lineage::Reread(StoreError::Unavailable));
    let named = || confirmed(Check::Volume(Trigger::VolumeState));
    let ended = || Check::Local(Local::Ended);
    let unheld = || confirmed(Check::Unheld);
    type Row = (usize, Step, fn() -> Check, usize);
    let rows: [Row; 11] = [
        (VOLUME_REREAD, attaches_a_third_host, unheld, 4),
        (
            VOLUME_REREAD,
            binds_the_former_owner_to_this_instance,
            unheld,
            4,
        ),
        (VOLUME_REREAD, names_another_shard, named, 4),
        (VOLUME_REREAD, ends_the_own_attach, ended, 4),
        (VOLUME_REREAD, fails_the_next_read, unread, 4),
        (SHARD_REREAD, bumps_the_shard_record, superseded, 4),
        (SHARD_REREAD, takes_the_shard_over, superseded, 4),
        (SHARD_REREAD, fails_the_next_read, unread, 4),
        (LAST_SHARD_READ, bumps_the_shard_record, superseded, 7),
        (LAST_SHARD_READ, takes_the_shard_over, superseded, 7),
        (LAST_SHARD_READ, fails_the_next_read, unread, 7),
    ];
    for (at, (ahead, step, check, commands)) in rows.into_iter().enumerate() {
        let mut world = World::open();
        let store = world.store();
        let refused = (world.restart())
            .run(&mut parked(&store, ahead, step), &sample(), &mut world.card)
            .unwrap_err();
        assert_eq!((&refused.check, refused.flip), (&check(), None), "{at}");
        let bumped = Target::of(&shard_record(TAKEN + 1));
        let recovery = (refused.check != ended()).then_some(bumped);
        assert_eq!(refused.recovery, recovery, "{at}");
        assert_eq!(world.card.log, EXIT[..commands], "{at}");
        assert!(shard_now(&store).attempts > TAKEN, "{at}: the bump stands");
    }
}

#[test]
fn a_failed_device_step_of_the_exit_holds_and_the_next_start_parks_or_finds_its_own_holding() {
    let conflict = Failed(Some(DeviceStatus::Nvme(0x83 << 1)));
    let step = Check::UnheldExit;
    let rows = [
        (Fault::Register(0x83), step(Lineage::Register(conflict)), 5),
        (
            Fault::ReportStatus(2, 0x83),
            confirmed(Check::SecondReport(conflict)),
            7,
        ),
    ];
    for (fault, check, commands) in rows {
        let mut world = World::open();
        world.card.fault = Some(fault);
        let store = world.store();
        let refused = (world.restart())
            .run(&mut client(&store), &sample(), &mut world.card)
            .unwrap_err();
        let bumped = Target::of(&shard_record(TAKEN + 1));
        let expected = Refused {
            check,
            flip: None,
            recovery: Some(bumped),
        };
        assert_eq!(refused, expected, "{fault:?}");
        assert_eq!(world.card.log, EXIT[..commands], "{fault:?}");

        let before = writes(&store);
        world.card.fault = None;
        world.card.log.clear();
        let next = restart().run(&mut client(&store), &sample(), &mut world.card);
        if commands < 6 {
            let refused = next.expect_err("a start behind no takeover");
            assert_eq!(
                (refused.check, refused.recovery),
                (Check::Unheld, Some(bumped))
            );
            assert_eq!(world.card.log, TO_REPORT);
            assert_eq!(writes(&store), before);
        } else {
            let restarted = next.expect("the own pair holds behind its Acquire");
            assert_eq!(restarted.session().target().attempts, TAKEN + 2);
        }
    }
}

type Table = std::rc::Rc<std::cell::RefCell<takeover_tests::Reservation>>;

fn refused_over_an_unheld_table(
    store: &Shared,
    table: &Table,
    (host, own): (Host, Pair),
    local: &impl LocalSource,
) -> Restart<'static> {
    let path: Takeover<'static> = takeover_tests::takeover_of(store, host);
    let mut card = takeover_tests::Card::new(own, table);
    let refused = (path.run(&mut client(store), local, &mut card)).unwrap_err();
    let unresolved = crate::storage::HolderRefusal::Unresolved;
    let holder = crate::failover::takeover::Check::Holder(unresolved);
    assert_eq!(refused.check, holder);
    assert_eq!(card.log, TO_REPORT);
    match path.next(&refused) {
        Next::Restart(restart) => restart,
        Next::Stop => panic!("the write committed"),
    }
}

fn successor() -> (Shared, Table, Restart<'static>) {
    let volume = takeover_tests::with_c();
    let store = seeded(takeover_tests::shard_record(), volume);
    takeover_tests::fence_page_zero(&store);
    takeover_tests::fence_owner(&store);
    let table = Table::default();
    let c = (takeover_tests::c_host(), takeover_tests::c_pair());
    let local = takeover_tests::stored_c();
    let restart = refused_over_an_unheld_table(&store, &table, c, &local);
    (store, table, restart)
}

fn step(request: &Request) -> String {
    match request {
        Request::Read(Key::Volume(_)) => "read volume".into(),
        Request::Read(Key::Shard(_)) => "read shard".into(),
        Request::Write(Key::Shard(_), _) => "write shard".into(),
        Request::Read(Key::Page(_, page)) => format!("read page {page}"),
        Request::Write(Key::Page(_, page), _) => format!("write page {page}"),
        Request::Device(command) => (*command).into(),
        other => format!("{other:?}"),
    }
}

#[test]
fn the_successor_of_a_refused_takeover_bumps_once_rereads_registers_and_acquires_in_order() {
    let (store, table, restart) = successor();
    let recorder = Recorder::new(&store);
    let mut card = takeover_tests::Card::new(takeover_tests::c_pair(), &table);
    card.trace = Some(recorder.clone());
    let mut requests = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let restarted = restart
        .run(&mut requests, &takeover_tests::stored_c(), &mut card)
        .unwrap();
    let order: Vec<String> = recorder.take().iter().map(step).collect();
    let expected = [
        "read volume",
        "read shard",
        "start",
        "ready",
        "host",
        "report",
        "read volume",
        "write shard",
        "read volume",
        "read shard",
        "register",
        "acquire",
        "report",
        "read volume",
        "read shard",
        "read page 0",
        "read page 1",
        "write page 0",
        "write page 1",
    ];
    assert_eq!(order, expected);
    let record = shard_now(&store);
    let taken = takeover_tests::shard_record().attempts + 1;
    let served = (record.owner, record.attempts, record.standby);
    assert_eq!(served, (takeover_tests::c_host(), taken + 1, None));
    assert_eq!(restarted.session().target(), Target::of(&record));
    assert_eq!(restarted.fenced().own(), takeover_tests::c_pair());
}

#[test]
fn a_second_successor_that_acquires_ahead_of_the_exit_leaves_it_a_conflict_and_no_tenure() {
    let (store, table, restart) = successor();
    let (c, d) = (takeover_tests::c_pair(), takeover_tests::d_host());
    let mut card = takeover_tests::Card::new(c, &table);
    let (racing, shared) = (store.clone(), table.clone());
    let served = std::rc::Rc::new(std::cell::Cell::new(None));
    let serves = served.clone();
    card.on_register = Some(Box::new(move || {
        let record = takeover_tests::designate_fresh_host(&racing);
        takeover_tests::fence_owner(&racing);
        let (own, local) = (record.pair(), super::tests::Stored(Ok(record)));
        let second = refused_over_an_unheld_table(&racing, &shared, (d, own), &local);
        let mut card = takeover_tests::Card::new(own, &shared);
        let restarted = second.run(&mut client(&racing), &local, &mut card);
        serves.set(Some(restarted.unwrap().session().target()));
    }));
    let refused = restart
        .run(&mut client(&store), &takeover_tests::stored_c(), &mut card)
        .unwrap_err();
    let conflict = Failed(Some(DeviceStatus::Nvme(0x83 << 1)));
    let taken = takeover_tests::shard_record().attempts + 1;
    let bumped = Target {
        owner: takeover_tests::c_host(),
        attempts: taken + 1,
        ..Target::of(&takeover_tests::shard_record())
    };
    let expected = Refused {
        check: Check::UnheldExit(Lineage::Acquire(conflict)),
        flip: None,
        recovery: Some(bumped),
    };
    assert_eq!(refused, expected);
    assert_eq!(card.log, EXIT[..6]);
    let record = shard_now(&store);
    assert_eq!((record.owner, record.attempts), (d, taken + 3));
    assert_eq!(served.get(), Some(Target::of(&record)));
    let holders = (table.borrow().entries.iter())
        .filter(|entry| entry.holder && entry.pair != c)
        .count();
    assert_eq!(holders, 1, "the second successor holds alone");
}

#[test]
fn the_checks_of_the_first_two_steps_refuse_ahead_of_the_exit_s_writes_and_commands() {
    use super::tests::{Stored, below_the_empty_page, bound, named_at_the_slot_count};
    use crate::failover::assignment_tests::record as local_record;
    use crate::failover::record::Binding;
    let taken = shard_record(TAKEN);
    let read = Some(Target::of(&taken));
    let narrow = ShardRecord {
        page_cap: below_the_empty_page(),
        ..taken
    };
    let slot = ShardRecord {
        attempts: TAKEN,
        ..named_at_the_slot_count()
    };
    let elsewhere = bound(Binding {
        instance: spare_instance().as_str().to_owned(),
        ..local_record().binding().clone()
    });
    let sampled = || sample().0;
    let cap = FenceRefused::Fencing(crate::storage::page_coverage::FencingRefusal::PageCap);
    let rows = [
        (narrow, sampled(), Check::Coverage(cap), None, read),
        (slot, sampled(), Check::Named, None, None),
        (
            taken,
            Ok(elsewhere),
            Check::Local(Local::Binding),
            None,
            None,
        ),
        (
            taken,
            Err(Local::Absent),
            Check::Local(Local::Absent),
            None,
            None,
        ),
        (
            taken,
            Err(Local::Retained),
            Check::Local(Local::Retained),
            read,
            None,
        ),
    ];
    for (shard, local, check, flip, recovery) in rows {
        let mut world = World::open();
        let store = seeded(shard, world.volume.clone());
        let before = writes(&store);
        let refused = (world.restart())
            .run(&mut client(&store), &Stored(local), &mut world.card)
            .unwrap_err();
        let expected = Refused {
            check,
            flip,
            recovery,
        };
        assert_eq!(refused, expected);
        assert!(world.card.log.is_empty(), "{:?}", refused.check);
        assert_eq!(writes(&store), before, "{:?}", refused.check);
    }
}

#[test]
fn a_record_of_single_reach_refuses_its_reach_behind_a_carrier_with_no_write_and_no_command() {
    use crate::failover::single_reach::tests::{restart_store, single};
    for reach in [Reach::Instance, Reach::Attached] {
        let mut world = World::open();
        let store = restart_store(single(shard_record(TAKEN), reach));
        let before = writes(&store);
        let refused = (world.restart())
            .run(&mut client(&store), &sample(), &mut world.card)
            .unwrap_err();
        let expected = (Check::Reach(reach), None, None);
        assert_eq!((refused.check, refused.flip, refused.recovery), expected);
        assert!(world.card.log.is_empty(), "{:?}", world.card.log);
        assert_eq!(writes(&store), before, "{reach:?}");
    }
}

#[test]
fn a_change_between_the_shard_reread_and_the_acquire_leaves_no_tenure_behind_the_acquire() {
    let bumped = Some(Target::of(&shard_record(TAKEN + 1)));
    let superseded = Check::UnheldExit(Lineage::Superseded);
    let named = confirmed(Check::Volume(Trigger::VolumeState));
    let ended = confirmed(Check::Local(Local::Ended));
    let rows: [(Step, Check); 4] = [
        (bumps_the_shard_record, superseded.clone()),
        (takes_the_shard_over, superseded),
        (names_another_shard, named),
        (ends_the_own_attach, ended),
    ];
    for (at, (step, check)) in rows.into_iter().enumerate() {
        let mut world = World::open();
        let store = world.store();
        let moved = store.clone();
        world.card.after_register = Some(Box::new(move |_| step(&moved)));
        let refused = (world.restart())
            .run(&mut client(&store), &sample(), &mut world.card)
            .unwrap_err();
        let expected = Refused {
            check,
            flip: None,
            recovery: bumped,
        };
        assert_eq!(refused, expected, "{at}");
        assert_eq!(world.card.log, EXIT, "{at}");
    }
}
