//! The wait of a named standby under [`Stating`], through the driver over the store double. The turns, the refusal
//! and the last read are the ones the owner program composes, so a case here holds what a start of that program
//! leaves in the records. The harness gives the wait no nomination, as the program does.

use super::*;
use crate::bind::authority_tests::{Placement, Setup};
use crate::failover::records::{Ancestry, Layout, Suffix, attachment_key};
use crate::failover::restart::LocalSource;
use crate::failover::restart::tests::volume_id;
use crate::failover::takeover::tests::{d_host, designate, fence_page_zero, marked};
use crate::host::config::Config;
use crate::host::cycle::CycleEnd;
use crate::host::incarnation::UNVETTED;
use crate::host::plan::tests::shared_by;
use crate::host::provision::tests::{init, laid};
use crate::host::standby_tests::{d_record, record_d};
use crate::host::stating::{Pair as Stands, TURNS};
use crate::host::wait_tests::keyed;
use crate::net::ownership::session_of;
use crate::soak::store::HOST;
use crate::storage::Readiness;
use crate::storage::device::BlockWrite;
use crate::storage::store::Refusal as Unwritten;
use crate::storage::warm_sim::storage_changed;

/// The seven members of a statement, in the order [`StatedLimits`] declares them.
type Seven = (u64, u64, u64, u32, BlockWrite, u32, bool);

/// What a pair of a process over [`standby_storage`] states, worked by hand from that storage's configuration.
const OWN: Seven = (64, 65, 3, 8_192, BlockWrite::Atomic, 2, true);
const UNADMITTED: Seven = (64, 65, 3, 8_192, BlockWrite::Atomic, 2, false);

/// The storage of a standby's process: 64 slots over 65 payload units with 3 in reserve, records of 8,192-byte
/// chunks, and a body of up to 5,000 bytes, which takes two units.
fn standby_storage() -> Storage<TestPlatform> {
    storage_changed(|config| {
        config.volume.reserve_units = 3;
        config.body_cap = 5_000;
    })
}

fn stated_by(world: &World, host: Host) -> Option<Seven> {
    let limits = volume_now(&world.store).stated(host)?;
    Some((
        limits.slots.get(),
        limits.payload_units.get(),
        limits.reserve_units.get(),
        limits.chunk_len.get(),
        limits.encoding,
        limits.largest_units.get(),
        limits.admitted,
    ))
}

/// Every version of the record under `key`, oldest first.
fn versions(world: &World, key: Key) -> Vec<Item> {
    world.store.0.borrow().versions(&key).to_vec()
}

fn volume_key() -> Key {
    Key::Volume(volume_id())
}

fn shard_key() -> Key {
    Key::Shard(shard())
}

/// C, a named standby whose pair states nothing, over a store that fences its owner's page zero.
fn unstated() -> World {
    let world = World::standby();
    fence_page_zero(&world.store);
    rewrite_volume(&world.store, |volume| {
        let pair = volume.pairs.iter_mut().find(|pair| pair.host == c_host());
        pair.expect("C's pair").limits = None;
    });
    world
}

/// The parts of a standby's process that a case sets.
struct Process {
    host: Host,
    vet: Vet,
    persist: Box<dyn FnMut(ReservationKey) -> Result<LocalRecord, AdmissionError>>,
    /// Runs in each view period with its count from one: period `n` stands ahead of turn `n`, and the one behind the
    /// last turn ends the wait, ahead of the read behind it.
    period: Box<dyn FnMut(usize)>,
    /// A relay holds the status cell from the first view period on, so the cell takes no status of the wait.
    relayed: bool,
}

/// C's process: a vetting step that passes, and C's local record under the key of its recorded pair.
fn process_c() -> Process {
    Process {
        host: c_host(),
        vet: Box::new(admitted),
        persist: Box::new(persist_c),
        period: Box::new(|_| {}),
        relayed: false,
    }
}

fn persist_c(key: ReservationKey) -> Result<LocalRecord, AdmissionError> {
    assert_eq!(key, c_pair().key, "the key of C's recorded pair");
    Ok(stored_c().0.expect("C's local record"))
}

/// What one start of a standby's process left.
struct Started {
    exit: Exit,
    /// The role and the statement that the read behind the wait found.
    role: Option<Role>,
    pair: Stands,
    /// The end of the store cycle that the client's tally names behind that read.
    cycle: Option<CycleEnd>,
    /// The wait's role reads, one for each call of `park` but the one that stopped the wait.
    turns: usize,
    /// The keys of the store writes, in order.
    writes: Vec<Key>,
    /// The attempts counted on the volume's recovery status, which each takeover adds to.
    attempts: Option<u32>,
    connected: bool,
    /// The phase of the last status, and its entry's readiness.
    standing: (Phase, Option<Readiness>),
}

/// One start of a standby's process over `world`.
fn started(world: &World, process: Process) -> Started {
    let volume = standby_storage();
    let limits = volume.stated_limits(BlockWrite::Atomic);
    let limits = limits.expect("a live storage states its limits");
    let (stating, link) = (Stating::default(), Link::default());
    let connected = Rc::new(Cell::new(false));
    let connecting = Rc::clone(&connected);
    let holder = Holder {
        host: process.host,
        instance: instance_of(process.host),
        ..*inputs().holder()
    };
    let (mut period, mut periods, mut held) = (process.period, 0, None);
    let mut park = || {
        periods += 1;
        period(periods);
        if process.relayed {
            held.get_or_insert_with(|| link.status.hold());
        }
    };
    let drive = Drive {
        holder,
        vet: process.vet,
        persist: process.persist,
        connecting: Box::new(move || connecting.set(true)),
        stating: Some((&stating, limits)),
        park: &mut park,
        ..Drive::plain()
    };
    let ran = incarnation_over(world, &link, drive, &volume);
    drop(held);
    let writes = keyed(&ran.recorder).into_iter();
    let writes = writes.filter_map(|(write, key)| write.then_some(key));
    let writes = writes.collect();
    let mut ending = ran.ending.expect("a standby's wait ends");
    assert_eq!(ending.stopped, Stopped::Nothing(()), "no custody was taken");
    let parks = ran.events.iter().filter(|event| **event == "park").count();
    let client = ending.client.as_mut().expect("the client came back");
    let (bounds, reservation) = (inputs().bounds(), inputs().limits());
    let own = Inputs::new(shard(), holder, bounds, reservation, 4).expect("the inputs");
    let (role, pair) = stating.found(Some(client), &own.stating(limits));
    let cycle = CycleEnd::of(&client.outcomes());
    let status = link.status.hold().expect("the last status stands");
    Started {
        role,
        pair,
        cycle,
        turns: parks - usize::from(ending.exit == Exit::Stopped),
        exit: ending.exit,
        writes,
        attempts: ran.status.recovery(0).attempts,
        connected: connected.get(),
        standing: (status.phase, status.entry.and_then(|entry| entry.readiness)),
    }
}

/// The first start writes the seven members and reads them in a second turn. The next start writes no volume
/// record, and the shard record once: each process owes that record one write-back, of the same bytes.
#[test]
fn a_standby_whose_pair_states_nothing_states_its_storage_s_limits_and_its_next_start_writes_no_volume_record()
 {
    let world = unstated();
    let first = started(&world, process_c());
    assert_eq!(stated_by(&world, c_host()), Some(OWN));
    assert_eq!((first.exit, first.pair), (Exit::Stopped, Stands::Stated));
    assert!(matches!(first.role, Some(Role::Standby { .. })));
    assert_eq!(first.writes, [volume_key(), shard_key()]);
    assert_eq!((first.turns, first.cycle), (2, None));
    assert_eq!((first.attempts, first.connected), (Some(0), false));
    assert_eq!(first.standing.0, Phase::Standby);

    let (volumes, shards) = (
        versions(&world, volume_key()),
        versions(&world, shard_key()),
    );
    let second = started(&world, process_c());
    assert_eq!((second.exit, second.pair), (Exit::Stopped, Stands::Stated));
    assert_eq!(second.turns, 1, "a turn that owes nothing is the last");
    assert_eq!(second.writes, [shard_key()]);
    assert_eq!(versions(&world, volume_key()), volumes);
    let behind = versions(&world, shard_key());
    let (last, earlier) = behind.split_last().expect("the write-back");
    assert_eq!(earlier, shards);
    assert_eq!(last.value, earlier.last().expect("a version").value);
}

/// A named standby whose live attach has no pair enrolls one in its first turn. Its last status does not read
/// detached, since the host holds the volume's attach.
#[test]
fn a_named_standby_attached_with_no_pair_enrolls_one_that_states_its_storage_s_limits() {
    let world = World {
        unenrolled: true,
        ..World::standby()
    };
    fence_page_zero(&world.store);
    record_d(&world.store);
    designate(&world.store, Some(d_host()));
    let process = Process {
        host: d_host(),
        persist: Box::new(|key| {
            assert_eq!(key, d_record().pair().key, "the key of D's live attach");
            Ok(d_record())
        }),
        ..process_c()
    };
    let enrolled = started(&world, process);
    let pair = volume_now(&world.store).enrolled(d_host());
    assert_eq!(pair, Some(d_record().pair()));
    assert_eq!(stated_by(&world, d_host()), Some(OWN));
    let end = (enrolled.exit, enrolled.pair);
    assert_eq!(end, (Exit::Stopped, Stands::Stated));
    assert_eq!((enrolled.turns, enrolled.connected), (2, false));
    assert_ne!(enrolled.standing.1, Some(Readiness::Detached));
}

/// The state directory of a lab host as the lab build's `init` leaves it behind a store that holds `record`: the host
/// key and the assignment that the host signs for itself, and no local record.
fn provisioned(record: VolumeRecord) -> Setup {
    let setup = Setup::new();
    for name in ["authority", "host.key", "assignment"] {
        std::fs::remove_file(setup.state.join(name)).expect("the fixture's file");
    }
    laid(&setup.lock, record);
    let files = setup.state.with_file_name("files");
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&files)
        .expect("the configuration's directory");
    let config = Config {
        state: setup.state.clone(),
        keys: files.join("principals.1"),
        ..shared_by(1)
    };
    init(&config, &files, setup.host(), &setup.lock);
    setup
}

/// KEY-PER-ATTACH through the owner lock's own persist step, in the state directory that `init` left for the store's
/// host 1. The host is attached ahead of the owner, as one that handed its shard over, or behind it, as a standby
/// that a zone adds. Each enrolls the pair of its own attach, whose key is worked by hand: epoch 1 above the
/// attach's number plus one. An `init` that signs one incarnation for every attach leaves the second host with no
/// pair at every start.
#[test]
fn a_standby_behind_init_states_its_limits_at_an_attach_of_number_0_and_at_one_of_number_1() {
    let here = Host::new(HOST).expect("the store's own host");
    for (number, key) in [(0, 0x1_0000_0001), (1, 0x1_0000_0002)] {
        let world = World {
            unenrolled: true,
            ..World::standby()
        };
        fence_page_zero(&world.store);
        designate(&world.store, Some(here));
        rewrite_volume(&world.store, |volume| {
            volume.pairs.retain(|pair| pair.host != c_host());
            for event in &mut volume.events {
                let standby = event.host == c_host();
                event.host = if standby { here } else { event.host };
                event.seq = if standby { number } else { 1 - number };
            }
            volume.events.sort_by_key(|event| event.seq);
            let [owner] = &mut volume.pairs[..] else {
                panic!("the owner's pair alone")
            };
            owner.attach = 1 - number;
            owner.pair.key = attachment_key(owner.attach).expect("the owner's key");
        });
        let recorded = volume_now(&world.store);
        assert_eq!(recorded.live(here), Some(number));
        let setup = Rc::new(provisioned(recorded));
        let persisting = Rc::clone(&setup);
        let process = Process {
            host: here,
            persist: Box::new(move |key| {
                let host = persisting.host();
                persisting.lock.persist_standby(host, &Placement, key)
            }),
            ..process_c()
        };
        let ended = started(&world, process);
        assert_eq!((ended.exit, ended.turns), (Exit::Stopped, 2), "{number}");
        assert_eq!(ended.writes, [volume_key(), shard_key()], "{number}");
        assert_eq!(ended.pair, Stands::Stated, "{number}");
        assert_eq!(stated_by(&world, here), Some(OWN), "{number}");
        let pair = volume_now(&world.store).enrolled(here).expect("the pair");
        assert_eq!(pair.key.encode(), key, "{number}");
        let local = setup.lock.local().expect("the local record");
        assert_eq!(local.pair(), pair, "{number}");
    }
}

/// The step holds the record's layout to another one, as a plan of another size does. The pair states the limits
/// with the admission byte clear, which holds no owner's set, and the wait ends on the step's own words.
#[test]
fn a_step_that_refuses_the_layout_leaves_the_limits_unadmitted_and_ends_the_wait_on_its_refusal() {
    let world = unstated();
    let recorded = volume_now(&world.store).layout;
    let planned = Layout {
        entries: recorded.entries + 1,
        ..recorded
    };
    let process = Process {
        vet: Box::new(move |_, _, volume, _| match volume.layout == planned {
            true => Ok(()),
            false => Err("another layout".to_owned()),
        }),
        ..process_c()
    };
    let ended = started(&world, process);
    let fault = Exit::Fault(format!("{UNVETTED}: another layout"));
    assert_eq!((ended.exit, ended.pair), (fault, Stands::Unstated));
    assert_eq!(stated_by(&world, c_host()), Some(UNADMITTED));
    assert_eq!((ended.turns, ended.cycle), (1, None));
    assert_eq!((ended.attempts, ended.connected), (Some(0), false));
}

/// The volume write of the first turn ends unknown, and its wait goes on by what the next role read shows. The
/// client's tally names the cycle's end in each row, also where a later write committed. The next start reads what
/// stands: a statement that is there is not written again, and one that is not is written then.
#[test]
fn a_volume_write_of_unknown_outcome_ends_the_cycle_and_the_next_start_reads_what_stands() {
    let lost = Arm::Timeout { commit: false };
    let kept = Arm::Timeout { commit: true };
    // A turn that renews reads the role's two records and the three of the enrollment's precondition. The first
    // turn follows the role read of `begin`, and a failed renewal's turn still owes the shard record's write-back.
    let (first, later, back) = ([Arm::Pass; 7], [Arm::Pass; 5], [Arm::Pass; 2]);
    let (v, s) = (volume_key(), shard_key());
    let rows = [
        (
            "committed",
            [&first[..], &[kept]].concat(),
            (2, vec![v, s], Stands::Stated),
            vec![s],
        ),
        (
            "lost, and written by the next turn",
            [&first[..], &[lost]].concat(),
            (3, vec![v, s, v, s], Stands::Stated),
            vec![s],
        ),
        (
            "lost in each turn",
            [&first[..], &[lost], &back, &later, &[lost], &later, &[lost]].concat(),
            (3, vec![v, s, v, v], Stands::Unstated),
            vec![v, s],
        ),
    ];
    for (row, arms, left, next) in rows {
        let world = unstated();
        arms.into_iter().for_each(|arm| world.store.schedule(arm));
        let ended = started(&world, process_c());
        assert_eq!(ended.cycle, Some(CycleEnd::Unknown), "{row}");
        assert_eq!((ended.turns, ended.writes, ended.pair), left, "{row}");
        assert_eq!(ended.exit, Exit::Stopped, "{row}");
        let behind = started(&world, process_c());
        assert_eq!((behind.writes, behind.cycle), (next, None), "{row}");
        assert_eq!(behind.pair, Stands::Stated, "{row}");
        assert_eq!(stated_by(&world, c_host()), Some(OWN), "{row}");
    }
}

/// MARK-REFUSED. A wait over a record that marks the shard's owner starts a takeover with no nomination: it would
/// write the shard record and then connect. While a relay holds the status cell the wait starts none, and its
/// renewal would answer the refusal by stating the limits as not admitted. The refusal stands ahead of each of
/// those writes, and the pair stays as it was.
#[test]
fn a_standby_at_the_mark_of_a_removed_owner_takes_nothing_over_and_leaves_its_pair() {
    for relayed in [false, true] {
        let world = unstated();
        rewrite_volume(&world.store, |volume| *volume = marked(volume.clone()));
        let stood = (
            versions(&world, volume_key()),
            versions(&world, shard_key()),
        );
        let process = Process {
            relayed,
            ..process_c()
        };
        let ended = started(&world, process);
        let fault = Exit::Fault(format!("{UNVETTED}: {}", Stands::Marked));
        assert_eq!(
            (ended.exit, ended.role, ended.pair),
            (fault, None, Stands::Marked)
        );
        assert_eq!((ended.attempts, ended.connected), (Some(0), false));
        let left = (ended.turns, ended.writes, ended.cycle);
        assert_eq!(left, (1, vec![], None), "{relayed}");
        let stands = (
            versions(&world, volume_key()),
            versions(&world, shard_key()),
        );
        assert_eq!(stands, stood, "{relayed}");
    }

    // A pair that states the limits already owes no renewal, so the wait calls the step ahead of a takeover alone.
    // While it can start none, the turn writes the shard record back with its own bytes, and that is all.
    for (relayed, pair, writes) in [
        (false, Stands::Marked, vec![]),
        (true, Stands::Stated, vec![shard_key()]),
    ] {
        let world = stating_already();
        rewrite_volume(&world.store, |volume| *volume = marked(volume.clone()));
        let stood = (versions(&world, volume_key()), shard_now(&world.store));
        let process = Process {
            relayed,
            ..process_c()
        };
        let ended = started(&world, process);
        assert_eq!((ended.pair, ended.writes), (pair, writes), "{relayed}");
        assert_eq!((ended.attempts, ended.connected), (Some(0), false));
        let stands = (versions(&world, volume_key()), shard_now(&world.store));
        assert_eq!(stands, stood, "{relayed}");
    }
}

/// A volume write that loses its version is made again by the next turn, the third one's among them, and a wait
/// whose every write loses it ends at its bound with the pair as it was.
#[test]
fn a_volume_write_that_loses_its_version_is_made_by_a_later_turn_and_no_turn_follows_the_third() {
    assert_eq!(TURNS, 3);
    let (v, s) = (volume_key(), shard_key());
    for (losses, writes, pair, stated) in [
        (1, vec![v, s, v, s], Stands::Stated, Some(OWN)),
        (2, vec![v, s, v, v, s], Stands::Stated, Some(OWN)),
        (u32::MAX, vec![v, s, v, v], Stands::Unstated, None),
    ] {
        let world = unstated();
        let (raced, mut left) = (world.store.clone(), losses);
        let process = Process {
            persist: Box::new(move |key| {
                if left > 0 {
                    left -= 1;
                    rewrite_volume(&raced, |_| {});
                }
                persist_c(key)
            }),
            ..process_c()
        };
        let ended = started(&world, process);
        assert_eq!((ended.turns, ended.writes), (3, writes), "{losses}");
        assert_eq!((ended.exit, ended.pair), (Exit::Stopped, pair), "{losses}");
        assert_eq!(ended.cycle, None, "a refused write ends no cycle: {losses}");
        assert_eq!(stated_by(&world, c_host()), stated, "{losses}");
    }
}

/// C, whose pair states its storage's limits already, so a start of its process makes one turn.
fn stating_already() -> World {
    let world = unstated();
    assert_eq!(started(&world, process_c()).pair, Stands::Stated);
    world
}

/// READ-LAST, the pair. Behind the last turn another writer leaves one member of the statement with another value, no
/// statement, or the same statement at an attach that binds another instance. None of them states the limits of this
/// process, a pair that would hold the same set with one unit to spare among them.
#[test]
fn a_pair_that_differs_behind_the_last_turn_in_one_member_or_in_its_instance_is_not_stated() {
    fn limits(volume: &mut VolumeRecord) -> &mut Option<StatedLimits> {
        let pair = volume.pairs.iter_mut().find(|pair| pair.host == c_host());
        &mut pair.expect("C's pair").limits
    }
    type Row = (&'static str, fn(&mut StatedLimits));
    let members: [Row; 7] = [
        ("slots", |of| of.slots = of.slots.saturating_add(1)),
        ("payload_units", |of| {
            of.payload_units = of.payload_units.saturating_add(1)
        }),
        ("reserve_units", |of| {
            of.reserve_units = of.reserve_units.saturating_add(1)
        }),
        ("chunk_len", |of| {
            of.chunk_len = of.chunk_len.saturating_mul(NonZeroU32::new(2).unwrap())
        }),
        ("encoding", |of| of.encoding = BlockWrite::Sealed),
        ("largest_units", |of| {
            of.largest_units = of.largest_units.saturating_add(1)
        }),
        ("admitted", |of| of.admitted = false),
    ];
    let differs = |row: &str, edit: Box<dyn Fn(&mut VolumeRecord)>| {
        let world = stating_already();
        let store = world.store.clone();
        let process = Process {
            period: Box::new(move |period| {
                if period == 2 {
                    rewrite_volume(&store, &edit);
                }
            }),
            ..process_c()
        };
        let ended = started(&world, process);
        assert_eq!((ended.exit, ended.turns), (Exit::Stopped, 1), "{row}");
        assert!(matches!(ended.role, Some(Role::Standby { .. })), "{row}");
        assert_eq!((ended.pair, ended.cycle), (Stands::Unstated, None), "{row}");
    };
    for (member, edit) in members {
        let of = move |volume: &mut VolumeRecord| edit(limits(volume).as_mut().expect("limits"));
        differs(member, Box::new(of));
    }
    differs("none", Box::new(|volume| *limits(volume) = None));
    let another = |volume: &mut VolumeRecord| {
        let live = volume.live(c_host()).expect("C's live attach");
        let mut events = volume.events.iter_mut();
        let event = events.find(|event| event.seq == live).expect("its entry");
        event.instance = Some(instance_of(d_host()));
    };
    differs("instance", Box::new(another));
}

/// READ-LAST, the role. The designation leaves the host behind the turn that states its limits, and the turn that
/// reads so owes nothing and calls no vetting step.
#[test]
fn a_host_whose_designation_moves_between_two_turns_is_found_in_no_role() {
    let world = unstated();
    let store = world.store.clone();
    let process = Process {
        period: Box::new(move |period| {
            if period == 2 {
                designate(&store, None);
            }
        }),
        ..process_c()
    };
    let moved = started(&world, process);
    assert_eq!((moved.exit, moved.turns), (Exit::Stopped, 2));
    let found = (moved.role, moved.pair);
    assert_eq!(found, (Some(Role::Unnamed), Stands::Stated));
}

/// READ-LAST, a failed read. The wait's own requests all succeed, and the one behind it alone fails. What the pair
/// states is not known then, and an unavailable read ends the store cycle as one of a turn does.
#[test]
fn a_read_behind_the_wait_that_fails_leaves_the_pair_unread_and_an_unavailable_one_ends_the_cycle()
{
    let unavailable: fn(&Shared) = |store| store.schedule(Arm::Unavailable);
    let undecodable: fn(&Shared) = |store| {
        let key = volume_key();
        let item = store.0.borrow().current(&key).cloned().expect("the record");
        let write = Write::Exact {
            expect: item.version,
            value: b"no record".to_vec(),
        };
        let written = Store::write(&mut store.clone(), &key, &write);
        assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    };
    for (row, fails, cycle) in [
        ("unavailable", unavailable, Some(CycleEnd::Unavailable)),
        ("undecodable", undecodable, None),
    ] {
        let world = stating_already();
        let store = world.store.clone();
        let process = Process {
            period: Box::new(move |period| {
                if period == 2 {
                    fails(&store);
                }
            }),
            ..process_c()
        };
        let ended = started(&world, process);
        assert_eq!((ended.exit, ended.turns), (Exit::Stopped, 1), "{row}");
        let found = (ended.role, ended.pair, ended.cycle);
        assert_eq!(found, (None, Stands::Unread, cycle), "{row}");
    }
}

/// `record` as its standing owner writes it behind the first certified block of its own tenure.
fn certified(record: &ShardRecord) -> ShardRecord {
    let mut suffixes = record.ancestry.as_slice().to_vec();
    let start = suffixes.last().expect("an earlier tenure's suffix").end;
    suffixes.push(Suffix {
        session: session_of(record.generation.get() as u32, 2 * record.attempts),
        start,
        certified: start + 1,
        end: start + 1,
    });
    ShardRecord {
        ancestry: Ancestry::new(&suffixes).expect("the chain"),
        ..*record
    }
}

/// The standby's write-back of the shard record and the standing owner's own write meet at one version, and each
/// order keeps both. Behind the write-back the owner's write is refused, and its next one commits over the same
/// value. Ahead of it the write-back is refused, and the one behind it carries what the owner wrote.
#[test]
fn the_owner_s_write_and_the_standby_s_write_back_of_one_version_lose_nothing_in_either_order() {
    let world = unstated();
    let mut owner = Client::open(world.store.clone(), MemLog::default()).expect("a client");
    let read = owner
        .read::<ShardRecord>(shard_key())
        .expect("the owner's read");
    let next = certified(read.value());
    let waited = started(&world, process_c());
    assert_eq!((waited.turns, waited.pair), (2, Stands::Stated));
    let refused = owner.replace(&read, next).expect_err("the earlier version");
    assert_eq!(refused, StoreError::Refused(Unwritten::Condition));
    let again = owner
        .read::<ShardRecord>(shard_key())
        .expect("the owner's read");
    assert_eq!(again.value(), read.value());
    owner.replace(&again, next).expect("the owner's write");
    assert_eq!(shard_now(&world.store), next);
    assert_eq!(stated_by(&world, c_host()), Some(OWN));

    let world = unstated();
    let mut owner = Client::open(world.store.clone(), MemLog::default()).expect("a client");
    let read = owner
        .read::<ShardRecord>(shard_key())
        .expect("the owner's read");
    let mut owed = Some(read);
    let process = Process {
        persist: Box::new(move |key| {
            if let Some(read) = owed.take() {
                let next = certified(read.value());
                owner.replace(&read, next).expect("the owner's write");
            }
            persist_c(key)
        }),
        ..process_c()
    };
    let waited = started(&world, process);
    assert_eq!((waited.turns, waited.pair), (2, Stands::Stated));
    assert_eq!(waited.writes, [volume_key(), shard_key(), shard_key()]);
    assert_eq!(shard_now(&world.store), next);
    assert_eq!(stated_by(&world, c_host()), Some(OWN));
}
