use std::num::NonZeroU16;

use super::super::exit::Refusal;
use super::super::incarnation::Opening;
use super::super::recover::{Recovery, Resuming};
use super::*;
use crate::failover::records::{CoveragePage, ShardRecord};
use crate::failover::report::{RecoveryKind, RecoveryOutcome};
use crate::failover::restart::Check;
use crate::storage::store::Key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    Bump,
    HostId,
    Register,
    Report,
}

const SPANS: [Behind; 3] = [Behind::Bump, Behind::HostId, Behind::Register];

struct Ending<'f, F> {
    device: &'f mut F,
    behind: Behind,
}

impl<F: fresh::Device> fresh::Device for Ending<'_, F> {
    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        if self.behind == Behind::Bump {
            resume_unwind(Box::new(Exited));
        }
        self.device.set_host_id(exhid)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        if self.behind == Behind::HostId {
            resume_unwind(Box::new(Exited));
        }
        self.device.register(own)
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        if self.behind != Behind::Report {
            resume_unwind(Box::new(Exited));
        }
        self.device.acquire(own)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        assert_eq!(self.behind, Behind::Report, "the first start ended");
        self.device.report()
    }

    fn look(
        &mut self,
        _: &Fenced,
        _: u64,
        _: &crate::storage::Session,
    ) -> Result<Option<crate::storage::Unwritten>, Failed> {
        assert_eq!(self.behind, Behind::Report, "the first start ended");
        resume_unwind(Box::new(Exited))
    }

    fn write(&mut self, _: &Fenced, _: u64, _: &[u8; RECORD_LEN]) -> Result<(), Failed> {
        unreachable!("the first start ends ahead of its look")
    }

    fn read(&mut self, _: &Fenced, _: u64) -> Result<Vec<u8>, Failed> {
        unreachable!("the first start ends ahead of its activation write")
    }
}

fn record_of(pages: u16) -> ShardRecord {
    ShardRecord {
        pages: NonZeroU16::new(pages).unwrap(),
        ..fresh_tests::shard_record(0)
    }
}

fn first_start_ending(behind: Behind, pages: u16) -> Volume {
    let volume = Volume {
        setup: owner_setup(),
        store: fresh_tests::store(record_of(pages), fresh_tests::volume_record()),
        registry: shared_table(Vec::new()),
        media: media(MEDIA),
        activation: [0; RECORD_LEN],
    };
    let own = fresh_tests::own();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, []);
    let mut fencer = fencer_of(disk, own, &arena, &clock);
    let run = catch_unwind(AssertUnwindSafe(|| {
        fresh_tests::fresh_of(shard(), fresh_tests::holder())
            .run(
                &mut client(&volume.store),
                &mut fresh_tests::plane(),
                &mut owner_records(&volume.setup),
                &mut Ending {
                    device: &mut fencer,
                    behind,
                },
                &mut Refusals::default(),
            )
            .map(drop)
    }));
    match run {
        Err(payload) if payload.is::<Exited>() => {}
        Err(payload) => resume_unwind(payload),
        Ok(returned) => panic!("{behind:?}: the first start returned {returned:?}"),
    }
    let connected = !matches!(fencer.release(), Release::Unconnected);
    assert_eq!(connected, behind != Behind::Bump, "{behind:?}");
    let registered: &[&str] = match behind {
        Behind::Report => &["register", "acquire", "report"],
        Behind::Register => &["register"],
        Behind::Bump | Behind::HostId => &[],
    };
    assert_eq!(
        (
            fresh_tests::shard_now(&volume.store).attempts,
            commands(&volume.registry),
            volume.registry.borrow().medium,
        ),
        (1, registered.to_vec(), 0),
        "{behind:?}: the bump committed and no medium command was issued"
    );
    let record = fresh_tests::local_record();
    assert_eq!(
        (
            marker_path(&volume.setup, &record).exists(),
            owner_records(&volume.setup).local(),
        ),
        (false, Ok(record)),
        "{behind:?}"
    );
    volume
}

fn fence_of(volume: &Volume, page: u16) -> u64 {
    let read = client(&volume.store).read::<CoveragePage>(Key::Page(shard(), page));
    read.unwrap().value().fence
}

fn resumed_start<R>(
    volume: &Volume,
    behind: Behind,
    body: impl for<'w> FnOnce(Result<Stage<'w>, Short>) -> R,
) -> R {
    let holder = fresh_tests::holder();
    assert_eq!(
        role(&mut client(&volume.store), shard(), &holder),
        Ok(Role::Restart),
        "{behind:?}"
    );
    let (store, setup, registry) = (volume.store.clone(), &volume.setup, volume.registry.clone());
    let issued = commands(&registry).len();
    staged_reading_by(
        (volume.registry.clone(), fresh_tests::own(), true),
        (volume.store.clone(), Rc::clone(&volume.media)),
        (|| storage(1), 0, TRUSTED),
        move |disk, arena, fencing_clock, serving| {
            let mut attempts = RecoveryStatus::NO_ATTEMPT;
            let _resuming = Resuming::set();
            let recovery = recover(
                (&HostGate::qualified(), &Source::INITIAL),
                (Role::Restart, reached_over(&store)),
                (&inputs(), &[]),
                Sources {
                    client: &mut client(&store),
                    local: &mut owner_records(setup),
                    plane: &mut fresh_tests::plane(),
                    refusals: &mut Refusals::default(),
                },
                fencer_of(disk, fresh_tests::own(), arena, fencing_clock),
                serving,
                (&mut attempts, 0),
            );
            let tenure = super::super::recover_tests::tenure(recovery);
            let register: &[&str] = match behind {
                Behind::Register | Behind::Report => &[],
                Behind::Bump | Behind::HostId => &["register"],
            };
            let mut expected = vec!["report", "report"];
            expected.extend(register);
            expected.extend(["acquire", "report"]);
            assert_eq!(commands(&registry)[issued..], expected, "{behind:?}");
            let part = attempts.recovery(0);
            assert_eq!(
                (part.kind, part.outcome),
                (Some(RecoveryKind::Fresh), Some(RecoveryOutcome::Completed)),
                "{behind:?}: the attempt that completed is the fresh acquisition's"
            );
            assert!(tenure.warm().is_none(), "{behind:?}: no warm source");
            assert!(!tenure.opens_warm(), "{behind:?}");
            assert!(tenure.named().is_none(), "{behind:?}");
            let (generation, epoch) = tenure.session();
            assert_eq!(
                epoch.get(),
                4,
                "{behind:?}: the session of the resume's own bump"
            );
            assert_eq!(
                Opening::accepted(&tenure, Role::Restart),
                Opening::Cold(generation, epoch),
                "{behind:?}"
            );
            tenure
        },
        body,
    )
}

fn opens_and_serves(pages: u16) {
    for behind in SPANS {
        let volume = first_start_ending(behind, pages);
        let served = resumed_start(&volume, behind, |staged| {
            let stage = staged.unwrap_or_else(|short| panic!("{behind:?}: {short:?}"));
            serve_one_fill(stage, None)
        });
        assert_eq!(
            served,
            Served {
                exit: Exit::Stopped,
                fill: (Ok(()), 0),
                filled: Some(Fetched::Complete),
                bytes: content(1, 0x5c),
                unfilled: Some(Fetched::Missing),
            },
            "{behind:?}, {pages} pages"
        );
        let record = fresh_tests::shard_now(&volume.store);
        assert_eq!(record.attempts, 2, "{behind:?}, {pages} pages");
        let session = (record.generation.get() << 32) | 4;
        for page in 0..pages {
            assert_eq!(fence_of(&volume, page), session, "{behind:?}: page {page}");
        }
        let record = fresh_tests::local_record();
        assert!(!marker_path(&volume.setup, &record).exists(), "{behind:?}");
    }
}

#[test]
fn a_first_start_that_ended_between_its_bump_and_its_acquire_opens_and_serves_at_the_next_start() {
    opens_and_serves(2);
}

#[test]
fn a_first_start_that_ended_between_its_bump_and_its_acquire_opens_at_32_coverage_pages() {
    opens_and_serves(32);
}

fn requests(volume: &Volume) -> Vec<u64> {
    let store = volume.store.0.borrow();
    let pages = (0..2).map(|page| Key::Page(shard(), page));
    [
        Key::Shard(shard()),
        Key::Volume(fresh_tests::holder().volume),
    ]
    .into_iter()
    .chain(pages)
    .map(|key| store.requests(&key))
    .collect()
}

#[test]
fn with_the_switch_off_each_gate_parks_unheld_with_the_refusal_the_status_and_the_requests_of_a_bare_restart()
 {
    use crate::failover::report::{RecoveryCheck, RecoveryNext};
    for (serving, behind) in [false, true]
        .into_iter()
        .flat_map(|gate| SPANS.map(|at| (gate, at)))
    {
        let gate = match serving {
            true => "the serving gate",
            false => "the fixture gate",
        };
        let name = format!("{gate}, {behind:?}");
        let twin = first_start_ending(behind, 2);
        let (disk, control) = host_over(&twin.registry, &twin.media, fresh_tests::own());
        let arena = arena_with(16, 9);
        let clock = Driving::new(&control, []);
        let bare = crate::failover::restart::tests::restart_of(shard(), fresh_tests::holder())
            .run(
                &mut client(&twin.store),
                &owner_records(&twin.setup),
                &mut fencer_of(disk, fresh_tests::own(), &arena, &clock),
            )
            .unwrap_err();
        assert_eq!(bare.check, Check::Unheld, "{name}");

        let volume = first_start_ending(behind, 2);
        let own = fresh_tests::own();
        let (disk, control) = host_over(&volume.registry, &volume.media, own);
        let arena = arena_with(16, 9);
        let clock = Driving::new(&control, []);
        let mut attempts = RecoveryStatus::NO_ATTEMPT;
        let mut refusals = Refusals::default();
        let gate = match serving {
            true => HostGate::serving(),
            false => HostGate::qualified(),
        };
        let recovery = recover(
            (&gate, &Source::INITIAL),
            (Role::Restart, reached_over(&volume.store)),
            (&inputs(), &[]),
            Sources {
                client: &mut client(&volume.store),
                local: &mut owner_records(&volume.setup),
                plane: &mut fresh_tests::plane(),
                refusals: &mut refusals,
            },
            fencer_of(disk, own, &arena, &clock),
            Box::new(crate::storage::gate_fixture::ZeroClock),
            (&mut attempts, 0),
        );
        let Recovery::Ended(ended) = recovery else {
            panic!("{name}: the recovery resumed");
        };
        let parked = Exit::Refused(Refusal::Restart(Check::Unheld));
        assert_eq!(ended.exit, parked, "{name}");
        assert_eq!(
            ended.cause,
            Some(super::super::cause::Cause::Restart(Check::Unheld)),
            "{name}"
        );
        assert_eq!(
            super::super::recover_tests::class_of(ended.refusal),
            Some((RecoveryCheck::Unheld, RecoveryNext::Hold)),
            "{name}"
        );
        let part = attempts.recovery(0);
        assert_eq!(
            (part.kind, part.outcome, part.check),
            (
                Some(RecoveryKind::Restart),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Unheld)
            ),
            "{name}"
        );
        let run = (7, super::super::link::Incarnation::new(1).unwrap());
        let key = (&fresh_tests::holder(), shard(), run);
        let status = super::super::recover::unheld_status(key, &ended.exit, &attempts);
        assert!(
            status.is_some(),
            "{name}: the park's parked status is built"
        );
        assert_eq!(
            (commands(&volume.registry), requests(&volume)),
            (commands(&twin.registry), requests(&twin)),
            "{name}: the device commands and the store requests are the bare restart's"
        );
        assert_eq!(refusals, Refusals::default(), "{name}");
        assert_eq!(fresh_tests::shard_now(&volume.store).attempts, 1, "{name}");
        assert_eq!(fence_of(&volume, 0), 0, "{name}");
        drop(ended);
    }
}

#[test]
fn a_resume_whose_activation_write_fails_ends_the_recovery_with_the_fresh_refusal_and_its_flip() {
    use crate::failover::report::{RecoveryCheck, RecoveryNext};
    let volume = first_start_ending(Behind::Bump, 2);
    let own = fresh_tests::own();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, behind_the_look([Some(Fault::Status(FAILING))]));
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let mut refusals = Refusals::default();
    let _resuming = Resuming::set();
    let recovery = recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (Role::Restart, reached_over(&volume.store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&volume.store),
            local: &mut owner_records(&volume.setup),
            plane: &mut fresh_tests::plane(),
            refusals: &mut refusals,
        },
        fencer_of(disk, own, &arena, &clock),
        Box::new(crate::storage::gate_fixture::ZeroClock),
        (&mut attempts, 0),
    );
    let Recovery::Ended(ended) = recovery else {
        panic!("the resume activated over a failed activation write");
    };
    let record = fresh_tests::shard_now(&volume.store);
    assert_eq!(
        record.attempts, 2,
        "the admission passed and the bump committed"
    );
    let write = fresh::Check::Write(Failed(Some(FAILING)));
    assert_eq!(ended.exit, Exit::Retire(Target::of(&record)));
    assert_eq!(
        ended.cause,
        Some(super::super::cause::Cause::Fresh(write.clone()))
    );
    assert!(
        !ended.bumped,
        "a restart role's end reads no fresh bump hint"
    );
    let part = attempts.recovery(0);
    assert_eq!(
        (part.kind, part.outcome, part.check, part.next),
        (
            Some(RecoveryKind::Fresh),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Write),
            Some(RecoveryNext::Flip)
        )
    );
    assert_eq!(
        (refusals.after_fb, refusals.flip_requests, refusals.last),
        (1, 1, Some(write))
    );
    let local = fresh_tests::local_record();
    assert!(
        marker_path(&volume.setup, &local).exists(),
        "the refusal is retained as the resume returns"
    );
    assert_eq!(fence_of(&volume, 0), 0);
    drop(ended);
}

struct Listing {
    plane: crate::failover::sim::Plane,
    fail: Rc<Cell<bool>>,
}

impl crate::failover::attachments::ControlPlane for Listing {
    fn attachments(
        &mut self,
        volume: &crate::failover::records::VolumeId,
    ) -> Result<Vec<String>, crate::failover::attachments::Unlisted> {
        self.fail.set(true);
        self.plane.attachments(volume)
    }
}

#[test]
fn a_page_read_of_the_resume_that_withdraws_the_client_ends_the_recovery_on_that_read_with_no_parked_status()
 {
    use crate::failover::report::{RecoveryCheck, RecoveryNext};
    use crate::storage::store::sim::MemLog;
    use crate::storage::store::{Client, StoreError};
    let volume = first_start_ending(Behind::Bump, 2);
    let own = fresh_tests::own();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, []);
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let mut refusals = Refusals::default();
    let log = MemLog::default();
    let mut listing = Listing {
        plane: fresh_tests::plane(),
        fail: log.fail.clone(),
    };
    let mut client = Client::open(volume.store.clone(), log).unwrap();
    let (issued, asked) = (commands(&volume.registry).len(), requests(&volume));
    let _resuming = Resuming::set();
    let recovery = recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (Role::Restart, reached_over(&volume.store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client,
            local: &mut owner_records(&volume.setup),
            plane: &mut listing,
            refusals: &mut refusals,
        },
        fencer_of(disk, own, &arena, &clock),
        Box::new(crate::storage::gate_fixture::ZeroClock),
        (&mut attempts, 0),
    );
    let Recovery::Ended(ended) = recovery else {
        panic!("the resume activated behind a page read that failed");
    };
    assert!(
        client.withdrawn(),
        "the log refused the mark of page 0's first read"
    );
    let read = fresh::Check::Records(StoreError::Log);
    assert_eq!(ended.exit, Exit::Rerun(super::super::exit::Rerun::Records));
    assert_eq!(ended.cause, Some(super::super::cause::Cause::Fresh(read)));
    assert_eq!(
        super::super::recover_tests::class_of(ended.refusal),
        Some((RecoveryCheck::Records, RecoveryNext::Stop))
    );
    let part = attempts.recovery(0);
    assert_eq!(
        (part.kind, part.outcome, part.check),
        (
            Some(RecoveryKind::Restart),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Records)
        )
    );
    let run = (7, super::super::link::Incarnation::new(1).unwrap());
    let key = (&fresh_tests::holder(), shard(), run);
    let status = super::super::recover::unheld_status(key, &ended.exit, &attempts);
    assert_eq!(status, None, "no park begins, so no parked status is built");
    assert_eq!(commands(&volume.registry)[issued..], ["report"]);
    assert_eq!(
        requests(&volume)[2..],
        [asked[2] + 1, asked[3]],
        "page 0 was read once and page 1 not"
    );
    assert_eq!(refusals, Refusals::default());
    assert_eq!(fresh_tests::shard_now(&volume.store).attempts, 1);
    assert_eq!(fence_of(&volume, 0), 0);
    drop(ended);
}

struct Unavailing {
    plane: crate::failover::sim::Plane,
    store: Shared,
}

impl crate::failover::attachments::ControlPlane for Unavailing {
    fn attachments(
        &mut self,
        volume: &crate::failover::records::VolumeId,
    ) -> Result<Vec<String>, crate::failover::attachments::Unlisted> {
        self.store
            .schedule(crate::storage::store::sim::Arm::Unavailable);
        self.plane.attachments(volume)
    }
}

#[test]
fn a_page_read_of_the_resume_that_fails_over_a_usable_client_parks_unheld_with_the_bare_restart_s_refusal_and_status()
 {
    use crate::failover::report::{RecoveryCheck, RecoveryNext};
    let park = |resumes: bool| {
        let name = match resumes {
            true => "the switch set",
            false => "the bare restart",
        };
        let volume = first_start_ending(Behind::Bump, 2);
        let own = fresh_tests::own();
        let (disk, control) = host_over(&volume.registry, &volume.media, own);
        let arena = arena_with(16, 9);
        let clock = Driving::new(&control, []);
        let mut attempts = RecoveryStatus::NO_ATTEMPT;
        let mut refusals = Refusals::default();
        let mut client = client(&volume.store);
        let mut listing = Unavailing {
            plane: fresh_tests::plane(),
            store: volume.store.clone(),
        };
        let (issued, asked) = (commands(&volume.registry).len(), requests(&volume));
        let _resuming = resumes.then(Resuming::set);
        let recovery = recover(
            (&HostGate::qualified(), &Source::INITIAL),
            (Role::Restart, reached_over(&volume.store)),
            (&inputs(), &[]),
            Sources {
                client: &mut client,
                local: &mut owner_records(&volume.setup),
                plane: &mut listing,
                refusals: &mut refusals,
            },
            fencer_of(disk, own, &arena, &clock),
            Box::new(crate::storage::gate_fixture::ZeroClock),
            (&mut attempts, 0),
        );
        let Recovery::Ended(ended) = recovery else {
            panic!("{name}: the recovery acquired a tenure");
        };
        assert!(!client.withdrawn(), "{name}: the client stays usable");
        let parked = Exit::Refused(Refusal::Restart(Check::Unheld));
        assert_eq!(ended.exit, parked, "{name}");
        assert_eq!(
            ended.cause,
            Some(super::super::cause::Cause::Restart(Check::Unheld)),
            "{name}"
        );
        assert_eq!(
            super::super::recover_tests::class_of(ended.refusal),
            Some((RecoveryCheck::Unheld, RecoveryNext::Hold)),
            "{name}"
        );
        let part = attempts.recovery(0);
        assert_eq!(
            (part.kind, part.outcome, part.check),
            (
                Some(RecoveryKind::Restart),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Unheld)
            ),
            "{name}"
        );
        let run = (7, super::super::link::Incarnation::new(1).unwrap());
        let key = (&fresh_tests::holder(), shard(), run);
        let status = super::super::recover::unheld_status(key, &ended.exit, &attempts);
        assert!(status.is_some(), "{name}: the parked status is built");
        assert_eq!(commands(&volume.registry)[issued..], ["report"], "{name}");
        let now = requests(&volume);
        let pages = [now[2] - asked[2], now[3] - asked[3]];
        assert_eq!(refusals, Refusals::default(), "{name}");
        assert_eq!(fresh_tests::shard_now(&volume.store).attempts, 1, "{name}");
        assert_eq!(fence_of(&volume, 0), 0, "{name}");
        drop(ended);
        (part, status, pages)
    };
    let (bare_part, bare_status, bare_pages) = park(false);
    let (part, status, pages) = park(true);
    assert_eq!(
        (bare_pages, pages),
        ([0, 0], [1, 0]),
        "the resume's admission read page 0 once, and the bare restart read no page"
    );
    assert_eq!(
        (part, status),
        (bare_part, bare_status),
        "the hold on a failed page read publishes the bare restart's refusal and parked status"
    );
}

#[test]
fn a_restart_whose_self_preempt_unregisters_its_caller_is_resumed_cold_at_the_next_e_and_parks_where_page_0_is_fenced()
 {
    use crate::failover::report::RecoveryCheck;
    for fenced in [false, true] {
        let volume = first_start_ending(Behind::Report, 2);
        volume.registry.borrow_mut().preempt_unregisters = true;
        let earlier = (fresh_tests::shard_now(&volume.store).generation.get() << 32) | 2;
        if fenced {
            let mut first = client(&volume.store);
            let page = first.read::<CoveragePage>(Key::Page(shard(), 0)).unwrap();
            let next = CoveragePage {
                fence: earlier,
                ..page.value().clone()
            };
            first.replace(&page, next).unwrap();
        }
        let own = fresh_tests::own();
        let (disk, control) = host_over(&volume.registry, &volume.media, own);
        let arena = arena_with(16, 9);
        let clock = Driving::new(&control, []);
        let mut attempts = RecoveryStatus::NO_ATTEMPT;
        let mut refusals = Refusals::default();
        let issued = commands(&volume.registry).len();
        let _resuming = Resuming::set();
        let recovery = recover(
            (&HostGate::qualified(), &Source::INITIAL),
            (Role::Restart, reached_over(&volume.store)),
            (&inputs(), &[]),
            Sources {
                client: &mut client(&volume.store),
                local: &mut owner_records(&volume.setup),
                plane: &mut fresh_tests::plane(),
                refusals: &mut refusals,
            },
            fencer_of(disk, own, &arena, &clock),
            Box::new(crate::storage::gate_fixture::ZeroClock),
            (&mut attempts, 0),
        );
        let sent = commands(&volume.registry)[issued..].to_vec();
        let part = attempts.recovery(0);
        let bumps = fresh_tests::shard_now(&volume.store).attempts;
        if fenced {
            let Recovery::Ended(ended) = recovery else {
                panic!("the resume activated over a page 0 fenced at the generation");
            };
            let parked = Exit::Refused(Refusal::Restart(Check::Unheld));
            assert_eq!(ended.exit, parked);
            assert_eq!(sent, ["report", "preempt", "report"]);
            assert_eq!(
                (part.kind, part.outcome, part.check),
                (
                    Some(RecoveryKind::Restart),
                    Some(RecoveryOutcome::Refused),
                    Some(RecoveryCheck::Unheld)
                )
            );
            let run = (7, super::super::link::Incarnation::new(1).unwrap());
            let key = (&fresh_tests::holder(), shard(), run);
            let status = super::super::recover::unheld_status(key, &ended.exit, &attempts);
            assert!(status.is_some(), "the park's parked status is built");
            assert_eq!(bumps, 2, "the restart's bump alone");
            assert_eq!(fence_of(&volume, 0), earlier);
            drop(ended);
        } else {
            let tenure = super::super::recover_tests::tenure(recovery);
            let resumed = ["report", "register", "acquire", "report"];
            assert_eq!(sent[..3], ["report", "preempt", "report"]);
            assert_eq!(sent[3..], resumed);
            assert_eq!(
                (part.kind, part.outcome),
                (Some(RecoveryKind::Fresh), Some(RecoveryOutcome::Completed))
            );
            assert_eq!(bumps, 3, "the restart's bump and the resume's");
            let (generation, epoch) = tenure.session();
            assert_eq!(epoch.get(), 6, "the session of the resume's own bump");
            assert_eq!(
                Opening::accepted(&tenure, Role::Restart),
                Opening::Cold(generation, epoch)
            );
            assert!(tenure.warm().is_none() && !tenure.opens_warm());
            let own_session = (generation.get() << 32) | u64::from(epoch.get());
            assert_eq!(fence_of(&volume, 0), own_session);
        }
        assert_eq!(refusals, Refusals::default(), "fenced {fenced}");
    }
}

#[test]
fn a_resume_over_a_volume_whose_first_format_the_guard_holds_back_ends_at_its_look_and_changes_no_byte()
 {
    use crate::failover::report::{RecoveryCheck, RecoveryNext};
    use crate::storage::activation::Fault as Refused;
    use crate::storage::foreign_images::{Held, images};
    use crate::storage::{HeldBack, Unwritten};
    let volume = first_start_ending(Behind::Bump, 2);
    let image = images(crate::storage::IO_UNIT)
        .into_iter()
        .find(|image| image.name == "a LUKS2 header");
    let image = image.expect("the fixture's LUKS2 image");
    image.written(&mut volume.media.borrow_mut());
    let before = volume.media.borrow().clone();
    let own = fresh_tests::own();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, []);
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let mut refusals = Refusals::default();
    let _resuming = Resuming::set();
    let recovery = recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (Role::Restart, reached_over(&volume.store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&volume.store),
            local: &mut owner_records(&volume.setup),
            plane: &mut fresh_tests::plane(),
            refusals: &mut refusals,
        },
        fencer_of(disk, own, &arena, &clock),
        Box::new(crate::storage::gate_fixture::ZeroClock),
        (&mut attempts, 0),
    );
    let Recovery::Ended(ended) = recovery else {
        panic!("the resume activated over a volume the guard holds back");
    };
    assert_eq!(
        fresh_tests::shard_now(&volume.store).attempts,
        2,
        "the admission passed and the bump committed"
    );
    assert_eq!(ended.exit, Exit::Rerun(crate::host::Rerun::Unactivated));
    let Some(super::super::cause::Cause::Fresh(fresh::Check::Activation(Refused::Held(
        Unwritten::Guard(HeldBack::Pattern { slot, block, .. }),
    )))) = ended.cause.clone()
    else {
        panic!("the resume ended on {:?}", ended.cause);
    };
    assert_eq!(image.held, Held::Pattern(slot, block));
    let part = attempts.recovery(0);
    assert_eq!(
        (part.kind, part.outcome, part.check, part.next),
        (
            Some(RecoveryKind::Fresh),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Activation),
            Some(RecoveryNext::Restart)
        )
    );
    assert_eq!((refusals.after_fb, refusals.flip_requests), (1, 0));
    assert!(
        !marker_path(&volume.setup, &fresh_tests::local_record()).exists(),
        "a held look retains no refusal"
    );
    assert_eq!(fence_of(&volume, 0), 0);
    assert_eq!(
        volume.registry.borrow().medium,
        SLOT_READS,
        "the look ends at the root slots"
    );
    assert!(
        *volume.media.borrow() == before,
        "the resume changed a byte of the volume"
    );
    drop(ended);
}
