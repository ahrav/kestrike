use super::super::cause::Cause;
use super::super::recover::Recovery;
use super::super::recover_tests::{class_of, tenure};
use super::*;
use crate::failover::fresh::Check;
use crate::failover::record::LocalRecord;
use crate::failover::records::CoveragePage;
use crate::failover::report::{RecoveryCheck, RecoveryNext};
use crate::failover::restart::Local;
use crate::storage::store::sim::{Arm, MemLog, Point, hooked};
use crate::storage::store::{Client, Item, StoreError};

const AHEAD_OF_THE_BUMP: usize = 5;
const UNDISTURBED: u64 = 11;

fn awaiting() -> Volume {
    Volume {
        setup: owner_setup(),
        store: fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record()),
        registry: shared_table(Vec::new()),
        media: media(MEDIA),
        activation: [0; RECORD_LEN],
    }
}

fn read_first(volume: &Volume, arms: &[Arm]) {
    for _ in 0..AHEAD_OF_THE_BUMP {
        volume.store.schedule(Arm::Pass);
    }
    for &arm in arms {
        volume.store.schedule(arm);
    }
    let read = role(&mut client(&volume.store), shard(), &fresh_tests::holder());
    assert_eq!(read, Ok(Role::Fresh));
}

fn served_behind(arms: &[Arm]) -> (u64, Served, Volume) {
    let volume = awaiting();
    let before = volume.store.0.borrow().asked();
    read_first(&volume, arms);
    let (store, setup) = (volume.store.clone(), &volume.setup);
    let asked = Rc::new(Cell::new(0));
    let sent = Rc::clone(&asked);
    let served = staged_reading_by(
        (volume.registry.clone(), fresh_tests::own(), true),
        (volume.store.clone(), Rc::clone(&volume.media)),
        (|| storage(1), 0, TRUSTED),
        move |disk, arena, fencing_clock, serving| {
            let recovery = recover(
                (&HostGate::qualified(), &Source::INITIAL),
                (Role::Fresh, reached_over(&store)),
                (&inputs(), &[]),
                Sources {
                    client: &mut client(&store),
                    local: &mut owner_records(setup),
                    plane: &mut fresh_tests::plane(),
                    refusals: &mut Refusals::default(),
                },
                fencer_of(disk, fresh_tests::own(), arena, fencing_clock),
                serving,
                (&mut RecoveryStatus::NO_ATTEMPT.clone(), 0),
            );
            sent.set(store.0.borrow().asked() - before);
            let tenure = tenure(recovery);
            let (generation, epoch) = tenure.session();
            assert_eq!(epoch.get(), 2, "the session of the first attempt");
            assert_eq!(
                Opening::accepted(&tenure, Role::Fresh),
                Opening::Fresh(generation, epoch)
            );
            tenure
        },
        |staged| {
            let stage = staged.unwrap_or_else(|short| panic!("{short:?}"));
            serve_one_fill(stage, None)
        },
    );
    (asked.get(), served, volume)
}

fn whole() -> Served {
    Served {
        exit: Exit::Stopped,
        fill: (Ok(()), 0),
        filled: Some(Fetched::Complete),
        bytes: content(1, 0x5c),
        unfilled: Some(Fetched::Missing),
    }
}

#[test]
fn a_first_start_whose_bump_never_committed_behind_a_lost_reply_opens_and_serves() {
    let (undisturbed, served, _) = served_behind(&[]);
    assert_eq!((undisturbed, served), (UNDISTURBED, whole()));
    let lost = Arm::Timeout { commit: false };
    let (asked, served, volume) = served_behind(&[lost]);
    assert_eq!(served, whole());
    assert_eq!(
        asked,
        UNDISTURBED + 3,
        "the two settling reads and the bump sent anew stand beside the requests of an undisturbed start"
    );
    let record = fresh_tests::shard_now(&volume.store);
    assert_eq!(
        (record.attempts, record.owner),
        (1, fresh_tests::holder().host)
    );
    let session = (record.generation.get() << 32) | 2;
    for page in 0..record.pages.get() {
        let read = client(&volume.store).read::<CoveragePage>(Key::Page(shard(), page));
        assert_eq!(read.unwrap().value().fence, session, "page {page}");
    }
    let kept = fresh_tests::local_record();
    assert!(!marker_path(&volume.setup, &kept).exists());
}

#[derive(Debug, PartialEq, Eq)]
struct Left {
    shard: Option<Item>,
    volume: Option<Item>,
    marker: bool,
    local: Result<LocalRecord, Local>,
    commands: Vec<&'static str>,
    asked: u64,
}

fn refused_behind(first: Arm, twin: bool) -> Left {
    let volume = awaiting();
    let before = volume.store.0.borrow().asked();
    read_first(&volume, &[first]);
    let paused = volume.store.clone();
    let own_requests = Rc::new(Cell::new(0));
    let twins = Rc::clone(&own_requests);
    let store = hooked(
        &volume.store,
        Key::Shard(shard()),
        Point::AfterWrite,
        move || {
            if twin {
                let from = paused.0.borrow().asked();
                let mut other = client(&paused);
                let read = other.read(Key::Shard(shard())).unwrap();
                other.bump(&read).unwrap();
                twins.set(paused.0.borrow().asked() - from);
            }
        },
    );
    let own = fresh_tests::own();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, []);
    let recovery = recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (Role::Fresh, reached_over(&volume.store)),
        (&inputs(), &[]),
        Sources {
            client: &mut Client::open(store, MemLog::default()).unwrap(),
            local: &mut owner_records(&volume.setup),
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer_of(disk, own, &arena, &clock),
        Box::new(ZeroClock),
        (&mut RecoveryStatus::NO_ATTEMPT.clone(), 0),
    );
    let Recovery::Ended(ended) = recovery else {
        panic!("{first:?}, twin {twin}: the start took a session");
    };
    let read = Target::of(&fresh_tests::shard_record(0));
    let unknown = Check::Bump(StoreError::Unknown);
    assert_eq!(
        (ended.exit, ended.cause, class_of(ended.refusal)),
        (
            Exit::Retire(read),
            Some(Cause::Fresh(unknown)),
            Some((RecoveryCheck::Bump, RecoveryNext::Flip)),
        ),
        "{first:?}, twin {twin}"
    );
    assert!(matches!(ended.device, Release::Unconnected));
    let kept = fresh_tests::local_record();
    let store = volume.store.0.borrow();
    Left {
        shard: store.current(&Key::Shard(shard())).cloned(),
        volume: (store.current(&Key::Volume(fresh_tests::holder().volume))).cloned(),
        marker: marker_path(&volume.setup, &kept).exists(),
        local: owner_records(&volume.setup).local(),
        commands: commands(&volume.registry),
        asked: store.asked() - before - own_requests.get(),
    }
}

/// A paused incarnation of the same host leaves the same records, local record and marker as this start's own
/// committed bump, so a settling read at `E = 1` is consistent with either writer and the refusal stands.
#[test]
fn a_first_bump_that_committed_behind_a_lost_reply_keeps_its_refusal_as_a_paused_twin_leaves_the_same_records()
 {
    let own = refused_behind(Arm::Timeout { commit: true }, false);
    let twins = refused_behind(Arm::Timeout { commit: false }, true);
    assert_eq!(own, twins);
    assert_eq!(
        (own.marker, own.local, own.commands, own.asked),
        (
            true,
            Err(Local::Retained),
            Vec::new(),
            AHEAD_OF_THE_BUMP as u64 + 3
        )
    );
}
