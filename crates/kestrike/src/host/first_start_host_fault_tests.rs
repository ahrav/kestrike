//! A host fault during a fresh start's local-record step triggers a rerun with zero flip requests.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::exit::Rerun;
use super::fencer::Fencer;
use super::fencer_tests::{Driving, commands};
use super::link::{Incarnation, Status};
use super::recover::{Recovery, Role, Sources, fresh_rerun_status, recover};
use super::recover_tests::{inputs, reached_over};
use super::serve::tests::host_over;
use super::supervise::{Core, Event, Output, Unpublished};
use super::time_namespace::Source;
use super::{Exit, HostGate};
use crate::bind::authority_tests::{Placement, Setup, marker_path, owner_records, owner_setup};
use crate::bind::record_step::{Reached, RecordStep, Scripted, scripted_run};
use crate::bind::{Answered, FreshRecords, Metadata};
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::record::LocalRecord;
use crate::failover::records::{RecordedPair, VolumeRecord, attachment_key};
use crate::failover::report::{
    Ended, RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome, RecoveryStatus,
};
use crate::failover::retire::Target;
use crate::storage::device::sim::{Media, media};
use crate::storage::gate_fixture::{
    Control, ZeroClock, arena_with, limits, registry, reserving_as,
};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::MEDIA;

fn elsewhere() -> LocalRecord {
    let own = fresh_tests::local_record();
    let mut binding = own.binding().clone();
    binding.attachment = "attach-0".to_owned();
    LocalRecord::fresh(binding, own.pair().key, || Some([4; 16])).unwrap()
}

/// `Prior` identifies which attachment, if any, the `authority` record names at startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prior {
    Absent,
    Own,
    Elsewhere,
}

struct Idle {
    setup: Setup,
    store: Shared,
    volume: VolumeRecord,
    seeded: u64,
    registry: Control,
    media: Media,
}

#[derive(Debug)]
struct Refused {
    exit: Exit,
    cause: String,
    attempts: RecoveryStatus,
    flips: u64,
}

impl Idle {
    fn over(prior: Prior, volume: VolumeRecord) -> Self {
        let setup = owner_setup();
        let path = setup.state.join("authority");
        match prior {
            Prior::Absent => fs::remove_file(path).unwrap(),
            Prior::Own => {}
            Prior::Elsewhere => fs::write(path, elsewhere().encode().unwrap()).unwrap(),
        }
        let store = fresh_tests::store(fresh_tests::shard_record(0), volume.clone());
        let seeded = store.0.borrow().received();
        Self {
            setup,
            store,
            volume,
            seeded,
            registry: registry(),
            media: media(MEDIA),
        }
    }

    fn new(prior: Prior) -> Self {
        Self::over(prior, fresh_tests::volume_record())
    }

    fn authority(&self) -> PathBuf {
        self.setup.state.join("authority")
    }

    fn stored(&self) -> LocalRecord {
        LocalRecord::decode(&fs::read(self.authority()).unwrap()).unwrap()
    }

    fn volume_now(&self) -> VolumeRecord {
        let read = client(&self.store).read::<VolumeRecord>(Key::Volume(self.volume.volume));
        read.unwrap().into_value()
    }

    fn entries(&self) -> Vec<(String, Vec<u8>)> {
        let mut entries: Vec<_> = fs::read_dir(&self.setup.state)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name().into_string().unwrap();
                (name, fs::read(entry.path()).unwrap())
            })
            .collect();
        entries.sort();
        entries
    }

    /// `connect` reads the `authority` pair at connection time so the reservation uses any replacement written
    /// during startup.
    fn start(
        &self,
        metadata: &dyn Metadata,
        faults: &[(RecordStep, Scripted)],
    ) -> (Result<(), Refused>, Reached) {
        self.start_beside(metadata, faults, |_| {})
    }

    fn start_beside(
        &self,
        metadata: &dyn Metadata,
        faults: &[(RecordStep, Scripted)],
        beside: impl FnMut(RecordStep) + 'static,
    ) -> (Result<(), Refused>, Reached) {
        let (disk, control) = host_over(&self.registry, &self.media, fresh_tests::own());
        let arena = arena_with(16, 9);
        let clock = Driving::new(&control, []);
        let gate = HostGate::qualified();
        let connect = || {
            let own = self.stored().pair();
            let disk = disk.into_disk();
            Ok((reserving_as(disk, &self.registry, own, 1), own))
        };
        let mut attempts = RecoveryStatus::NO_ATTEMPT;
        let mut refusals = Refusals::default();
        let started = || {
            let recovery = recover(
                (&gate, &Source::INITIAL),
                (Role::Fresh, reached_over(&self.store)),
                (&inputs(), &[]),
                Sources {
                    client: &mut client(&self.store),
                    local: &mut FreshRecords {
                        metadata,
                        ..owner_records(&self.setup)
                    },
                    plane: &mut fresh_tests::plane(),
                    refusals: &mut refusals,
                },
                Fencer::new(&gate, connect, limits(), &arena, &clock),
                Box::new(ZeroClock),
                (&mut attempts, 0),
            );
            match recovery {
                Recovery::Tenure(_) => Ok(()),
                Recovery::Waits => panic!("a fresh role waits"),
                Recovery::Ended(ended) => {
                    Err((ended.exit, ended.cause.expect("a cause").to_string()))
                }
            }
        };
        let (ended, reached) = scripted_run(faults, beside, started);
        let refused = ended.map_err(|(exit, cause)| Refused {
            exit,
            cause,
            attempts,
            flips: refusals.flip_requests,
        });
        (refused, reached)
    }

    fn untouched(&self, named: &str) {
        assert_eq!(
            (fresh_tests::shard_now(&self.store), self.volume_now()),
            (fresh_tests::shard_record(0), self.volume.clone()),
            "{named}: the records"
        );
        assert_eq!(
            (
                self.store.0.borrow().received(),
                commands(&self.registry),
                self.registry.borrow().medium,
            ),
            (self.seeded, vec![], 0),
            "{named}: (store writes received, reservation commands, medium commands)"
        );
        assert!(self.media.borrow().iter().all(|byte| *byte == 0), "{named}");
    }

    fn opens(&self, named: &str) {
        let (opened, _) = self.start(&Placement, &[]);
        assert!(opened.is_ok(), "{named}: {opened:?}");
        let pairs = self.volume_now().pairs;
        let enrolled: Vec<_> = pairs.iter().map(|recorded| recorded.pair).collect();
        assert_eq!(
            (fresh_tests::shard_now(&self.store).attempts, enrolled),
            (1, vec![self.stored().pair()]),
            "{named}: (E, the enrolled pairs)"
        );
        assert_eq!(
            commands(&self.registry),
            ["register", "acquire", "report"],
            "{named}"
        );
    }
}

type Row = (Exit, bool, RecoveryNext, u64);

fn runs_again() -> Row {
    let exit = Exit::Rerun(Rerun::Unactivated);
    (exit, false, RecoveryNext::Stop, 0)
}

fn asks_for_the_flip() -> Row {
    let exit = Exit::Retire(Target::of(&fresh_tests::shard_record(0)));
    (exit, true, RecoveryNext::Flip, 1)
}

fn row(refused: &Refused) -> Row {
    let part = refused.attempts.recovery(0);
    assert_eq!(
        (part.kind, part.outcome, part.check),
        (
            Some(RecoveryKind::Fresh),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Persist)
        ),
        "{refused:?}"
    );
    let exit = refused.exit.clone();
    let parks = exit.parks();
    (exit, parks, part.next.unwrap(), refused.flips)
}

/// `true` means failure at that step leaves the renamed record in place.
const BOUNDARIES: [(RecordStep, &str, bool); 7] = [
    (RecordStep::Create, "write", false),
    (RecordStep::Write, "write", false),
    (RecordStep::FileSync, "sync", false),
    (RecordStep::Link, "write", false),
    (RecordStep::Rename, "rename", false),
    (RecordStep::DirectoryOpen, "sync", true),
    (RecordStep::DirectorySync, "sync", true),
];

const FULL: Scripted = Scripted::Errno(libc::ENOSPC);

fn full_at(step: &str) -> String {
    format!(
        "fresh::Check::Persist error=DurableWrite(authority: {step}: No space left on device (os error 28))"
    )
}

/// A write that failed before its rename leaves every entry of the state directory unchanged. A write that failed
/// after its rename leaves a whole record, whose pair the next start keeps.
#[test]
fn a_first_start_on_a_full_disk_runs_again_at_each_step_and_opens_once_there_is_space() {
    let own = fresh_tests::local_record();
    for prior in [Prior::Absent, Prior::Own, Prior::Elsewhere] {
        for (step, failed, lands) in BOUNDARIES {
            let named = format!("{prior:?} {step:?}");
            let idle = Idle::new(prior);
            let marker = marker_path(&idle.setup, &elsewhere());
            fs::write(marker, elsewhere().encode().unwrap()).unwrap();
            let before = idle.entries();
            let (refused, reached) = idle.start(&Placement, &[(step, FULL)]);
            let refused = refused.expect_err(&named);
            assert_eq!(row(&refused), runs_again(), "{named}: {refused:?}");
            assert_eq!(refused.cause, full_at(failed), "{named}");
            let last = reached.last().map(|(step, _)| *step);
            assert_eq!(
                last,
                Some(step),
                "{named}: the write ends at its failed step"
            );
            idle.untouched(&named);
            let landed = lands.then(|| idle.stored());
            if let Some(landed) = &landed {
                assert_eq!(
                    (landed.binding(), landed.pair().key),
                    (own.binding(), own.pair().key),
                    "{named}: a whole record of this attachment"
                );
            }
            let others = |entries: Vec<(String, Vec<u8>)>| {
                let kept = entries.into_iter();
                let kept = kept.filter(|(name, _)| !lands || name != "authority");
                kept.collect::<Vec<_>>()
            };
            assert_eq!(others(idle.entries()), others(before), "{named}");
            idle.opens(&named);
            let kept = landed.or_else(|| (prior == Prior::Own).then(|| own.clone()));
            if let Some(kept) = kept {
                assert_eq!(idle.stored(), kept, "{named}: the record the start kept");
            }
        }
    }
}

#[test]
fn a_rename_that_landed_and_reported_a_failure_leaves_a_whole_record_that_the_next_start_keeps() {
    let own = fresh_tests::local_record();
    for prior in [Prior::Absent, Prior::Own, Prior::Elsewhere] {
        let named = format!("{prior:?}");
        let idle = Idle::new(prior);
        let marker = marker_path(&idle.setup, &elsewhere());
        fs::write(&marker, elsewhere().encode().unwrap()).unwrap();
        let (staged, authority) = (idle.setup.state.join("authority.tmp"), idle.authority());
        let landing = move |step| {
            if step == RecordStep::Rename {
                fs::rename(&staged, &authority).unwrap();
            }
        };
        let faults = [(RecordStep::Rename, Scripted::Errno(libc::EIO))];
        let (refused, _) = idle.start_beside(&Placement, &faults, landing);
        let refused = refused.expect_err(&named);
        assert_eq!(row(&refused), runs_again(), "{named}: {refused:?}");
        let cause = "fresh::Check::Persist error=DurableWrite(authority: rename: Input/output error (os error 5))";
        assert_eq!(refused.cause, cause, "{named}");
        idle.untouched(&named);
        let landed = idle.stored();
        assert_eq!(landed.binding(), own.binding(), "{named}");
        let kept = fs::read(&marker).unwrap();
        assert_eq!(kept, elsewhere().encode().unwrap(), "{named}: the refusal");
        idle.opens(&named);
        assert_eq!(idle.stored(), landed, "{named}: the record the start kept");
    }
}

#[test]
fn an_entry_the_write_did_not_make_asks_for_the_flip_and_stands() {
    let standing = Idle::new(Prior::Own);
    let staged = standing.setup.state.join("authority.tmp");
    fs::write(&staged, b"another program's").unwrap();
    let before = standing.entries();
    for start in 1..=2 {
        let (refused, _) = standing.start(&Placement, &[]);
        let refused = refused.expect_err("a taken name");
        assert_eq!(row(&refused), asks_for_the_flip(), "start {start}");
        let cause = "fresh::Check::Persist error=DurableWrite(another entry at authority.tmp: write: entity already exists)";
        assert_eq!(refused.cause, cause, "start {start}");
        assert_eq!(standing.entries(), before, "start {start}");
        standing.untouched("a taken name");
    }
    let replaced = Idle::new(Prior::Own);
    let staged = replaced.setup.state.join("authority.tmp");
    let taking = move |step| {
        if step == RecordStep::Rename {
            fs::remove_file(&staged).unwrap();
            fs::write(&staged, b"another program's").unwrap();
        }
    };
    let (refused, _) = replaced.start_beside(&Placement, &[], taking);
    let refused = refused.expect_err("a replaced record");
    assert_eq!(row(&refused), asks_for_the_flip());
    let cause =
        "fresh::Check::Persist error=DurableWrite(another entry at authority: rename: other error)";
    assert_eq!(refused.cause, cause);
    assert_eq!(
        fs::read(replaced.authority()).unwrap(),
        b"another program's"
    );
    replaced.untouched("a replaced record");
}

struct Failing<E> {
    error: E,
    failures: AtomicU32,
}

impl<E: Fn() -> io::Error + Sync> Metadata for Failing<E> {
    fn get(&self, path: &str) -> io::Result<String> {
        let left = self.failures.load(Ordering::Relaxed);
        if left == 0 {
            return Placement.get(path);
        }
        self.failures.store(left - 1, Ordering::Relaxed);
        Err((self.error)())
    }
}

fn failing_once(error: impl Fn() -> io::Error + Sync + 'static) -> Box<dyn Metadata> {
    Box::new(Failing {
        error,
        failures: AtomicU32::new(1),
    })
}

struct Another;

impl Metadata for Another {
    fn get(&self, _: &str) -> io::Result<String> {
        Ok("i-0fedcba9876543210".to_owned())
    }
}

#[test]
fn a_first_start_with_no_answer_a_500_or_a_503_from_the_metadata_service_runs_again_and_opens_on_the_next()
 {
    let os = |errno| move || io::Error::from_raw_os_error(errno);
    let rows: [(&str, Box<dyn Metadata>); 6] = [
        (
            "NoAnswer(timed out)",
            failing_once(|| io::ErrorKind::TimedOut.into()),
        ),
        (
            "NoAnswer(Connection refused (os error 111))",
            failing_once(os(libc::ECONNREFUSED)),
        ),
        (
            "NoAnswer(Connection reset by peer (os error 104))",
            failing_once(os(libc::ECONNRESET)),
        ),
        (
            "NoAnswer(Network is unreachable (os error 101))",
            failing_once(os(libc::ENETUNREACH)),
        ),
        (
            "Status(500)",
            failing_once(|| io::Error::new(io::ErrorKind::InvalidData, Answered(500))),
        ),
        (
            "Status(503)",
            failing_once(|| io::Error::new(io::ErrorKind::InvalidData, Answered(503))),
        ),
    ];
    for (named, metadata) in rows {
        let idle = Idle::new(Prior::Own);
        let before = idle.entries();
        let (refused, reached) = idle.start(&*metadata, &[]);
        let refused = refused.expect_err(named);
        assert_eq!(row(&refused), runs_again(), "{named}: {refused:?}");
        let cause = format!("fresh::Check::Persist error=Metadata({named})");
        assert_eq!(refused.cause, cause);
        assert_eq!((reached, idle.entries()), (vec![], before), "{named}");
        idle.untouched(named);
        idle.opens(named);
    }
}

#[test]
fn an_answer_of_the_metadata_service_other_than_this_host_s_instance_asks_for_the_flip() {
    use io::ErrorKind::{FileTooLarge, InvalidData, NotFound};
    let status = |kind, status| move || io::Error::new(kind, Answered(status));
    let answers: [(&str, Box<dyn Metadata>); 7] = [
        ("Instance", Box::new(Another)),
        ("Metadata(Status(404))", failing_once(status(NotFound, 404))),
        (
            "Metadata(Status(401))",
            failing_once(status(InvalidData, 401)),
        ),
        (
            "Metadata(Status(502))",
            failing_once(status(InvalidData, 502)),
        ),
        (
            "Metadata(NotUnderstood(invalid input parameter))",
            failing_once(|| io::ErrorKind::InvalidInput.into()),
        ),
        (
            "Metadata(NotUnderstood(invalid data))",
            failing_once(|| InvalidData.into()),
        ),
        (
            "Metadata(NotUnderstood(file too large))",
            failing_once(|| FileTooLarge.into()),
        ),
    ];
    for (named, metadata) in answers {
        let idle = Idle::new(Prior::Own);
        let before = idle.entries();
        let (refused, reached) = idle.start(&*metadata, &[]);
        let refused = refused.expect_err(named);
        assert_eq!(row(&refused), asks_for_the_flip(), "{named}: {refused:?}");
        let cause = format!("fresh::Check::Persist error={named}");
        assert_eq!(refused.cause, cause);
        assert_eq!((reached, idle.entries()), (vec![], before), "{named}");
        idle.untouched(named);
    }
}

#[test]
fn a_recorded_refusal_and_a_key_this_host_does_not_hold_ask_for_the_flip_on_every_start() {
    use crate::failover::fresh::LocalRecords;
    let own = fresh_tests::local_record();
    let marked = Idle::new(Prior::Own);
    let retained = owner_records(&marked.setup).retain_refusal(&own);
    retained.unwrap();
    let enrolled = RecordedPair {
        host: fresh_tests::holder().host,
        pair: crate::failover::evidence::Pair {
            key: attachment_key(1).unwrap(),
            ..own.pair()
        },
        attach: 0,
        limits: None,
    };
    let volume = VolumeRecord {
        pairs: vec![enrolled],
        ..fresh_tests::volume_record()
    };
    for (idle, error) in [
        (marked, "Retained"),
        (Idle::over(Prior::Own, volume), "Key"),
    ] {
        let before = idle.entries();
        for start in 1..=2 {
            let named = format!("{error}, start {start}");
            let (refused, reached) = idle.start(&Placement, &[]);
            let refused = refused.expect_err(&named);
            assert_eq!(row(&refused), asks_for_the_flip(), "{named}");
            let cause = format!("fresh::Check::Persist error={error}");
            assert_eq!(refused.cause, cause, "{named}");
            assert_eq!(
                (reached, idle.entries()),
                (vec![], before.clone()),
                "{named}"
            );
            idle.untouched(&named);
        }
    }
}

pub(crate) struct Ran {
    pub(crate) started_us: u64,
    pub(crate) ended_us: u64,
    pub(crate) last: Status,
}

/// The supervisor applies `POLICY` to schedule retries from the preceding run's `ended_us`.
pub(crate) fn starts_on_a_disk_that_stays_full(run_us: u64, until_us: u64) -> Vec<Ran> {
    let idle = Idle::new(Prior::Absent);
    let policy = crate::bind::supervise::POLICY;
    let mut core = Core::new(policy, None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    let mut ran = Vec::new();
    let mut now_us = 1;
    while now_us <= until_us {
        let output = core.step(Event::Tick { now_us });
        let Some(Output::Start { incarnation, .. }) = output else {
            panic!("no start at {now_us}: {output:?}");
        };
        let (refused, _) = idle.start(&Placement, &[(RecordStep::Write, FULL)]);
        let refused = refused.expect_err("a full disk");
        assert_eq!(row(&refused), runs_again());
        let ended_us = now_us + run_us;
        let run: (u32, Incarnation) = (1, incarnation);
        let key = (&fresh_tests::holder(), shard(), run);
        let last = fresh_rerun_status(key, &refused.exit, &refused.attempts, ended_us);
        let last = last.expect("the final status of a start that runs again");
        let label = Some(Ended::from(&refused.exit));
        assert_eq!(core.step(Event::status(&last)), None);
        ran.push(Ran {
            started_us: now_us,
            ended_us,
            last,
        });
        let output = keeper.end(&mut core, incarnation, ended_us, label, None);
        let Some(Output::Wake { at_us }) = output else {
            panic!("no wake behind the end at {ended_us}: {output:?}");
        };
        now_us = at_us;
    }
    idle.untouched("behind every start");
    ran
}
