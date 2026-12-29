use super::*;
use crate::bind::record_step::{SCRIPT, Script};
use crate::failover::fresh::Activated;
use crate::failover::poll::Verdict;
use crate::failover::retire::Trigger;
use crate::failover::sim::{FOREIGN, Plane};

type Resumed = Result<Result<Activated, Refused>, Hold>;

impl World {
    fn boot(&mut self) {
        self.disk.entries.clear();
        self.disk.rtype = 0;
    }

    fn resume(&mut self) -> (Resumed, Vec<String>) {
        self.resume_over(&mut plane(), None)
    }

    fn resume_listed(&mut self, plane: &mut Plane) -> (Resumed, Vec<String>) {
        self.resume_over(plane, None)
    }

    fn resume_over(
        &mut self,
        plane: &mut Plane,
        confirm: Option<Answer>,
    ) -> (Resumed, Vec<String>) {
        self.setup.relock();
        let life = Life::of(None);
        let wire = Wire {
            inner: self.store.clone(),
            life: life.clone(),
            bump: None,
            confirm,
            retry: None,
            plants: Vec::new(),
            on_read: None,
            shard_writes: 0,
        };
        let mut client = Client::open(wire, self.log.clone()).unwrap();
        let mut desk = Desk {
            inner: owner_records(&self.setup),
            life: life.clone(),
            marker: Marker::Written,
        };
        let mut plug = Plug {
            disk: &mut self.disk,
            life: life.clone(),
            cntlid: 1,
            faults: Faults::default(),
        };
        let resumed = fresh_of(shard(), holder()).resume(
            &mut client,
            plane,
            &mut desk,
            &mut plug,
            &mut Refusals::default(),
        );
        let trace = life.trace.borrow().clone();
        (resumed, trace)
    }

    fn fence(&self, page: u16) -> u64 {
        let read = client(&self.store)
            .read::<crate::failover::records::CoveragePage>(Key::Page(shard(), page));
        read.unwrap().value().fence
    }

    fn writes(&self) -> Vec<usize> {
        let store = self.store.0.borrow();
        [Key::Shard(shard()), Key::Volume(holder().volume)]
            .into_iter()
            .chain((0..2).map(|page| Key::Page(shard(), page)))
            .map(|key| store.commit_count(&key))
            .collect()
    }
}

const UNHELD: [&str; 4] = [
    "device start",
    "device ready",
    "device host id",
    "device report",
];

fn resuming() -> Start {
    Start {
        resumes: true,
        ..Start::default()
    }
}

const RESUMED: [&str; 6] = [
    "device start",
    "device ready",
    "device host id",
    "device report",
    "device report",
    "store shard",
];

#[test]
fn an_exit_between_the_bump_and_the_acquire_is_resumed_at_the_second_start() {
    for (kind, shard_of) in ORIGINS {
        for behind in 3..=5 {
            let name = format!("{kind}, exit behind {}", EFFECTS[behind - 1]);
            let mut world = World::over(shard_of());
            let exits = Start {
                exits: Some(behind),
                ..Start::default()
            };
            exited(&mut world, exits, &name);
            let second = world.start(resuming());
            assert!(
                matches!(second.end, End::Resumed),
                "{name}: {:?}",
                second.end
            );
            let registers = usize::from(EFFECTS[behind - 1] != "device register");
            let mut resumed = RESUMED.to_vec();
            resumed.extend(&["device register"][..registers]);
            resumed.extend(&EFFECTS[5..]);
            assert_eq!(second.trace, resumed, "{name}");
            assert_eq!((world.attempts(), second.late), (2, 0), "{name}");
            assert!(!world.marked(), "{name}");
        }
    }
}

#[test]
fn an_exit_inside_the_resume_leaves_an_owner_at_the_third_start_unless_page_0_is_fenced() {
    let mut whole = RESUMED.to_vec();
    whole.push("device register");
    whole.extend(&EFFECTS[5..]);
    let rows = ORIGINS
        .into_iter()
        .flat_map(|origin| [false, true].map(|cleared| (origin, cleared)));
    for ((kind, shard_of), cleared) in rows {
        for inside in 1..=whole.len() {
            let name = format!(
                "{kind}, exit behind {} of the second start, table cleared {cleared}",
                whole[inside - 1]
            );
            let mut world = World::over(shard_of());
            let behind_bump = Start {
                exits: Some(3),
                ..Start::default()
            };
            exited(&mut world, behind_bump, &name);
            let second = world.start(Start {
                exits: Some(inside),
                ..resuming()
            });
            assert!(
                matches!(second.end, End::Exited),
                "{name}: {:?}",
                second.end
            );
            assert_eq!(second.trace, whole[..inside], "{name}");
            let (bumped, held, fenced) = (inside >= 6, inside >= 8, inside >= 13);
            assert_eq!(world.attempts(), 1 + u32::from(bumped), "{name}");
            if cleared {
                world.boot();
            }
            let writes = world.writes();
            let third = world.start(resuming());
            let generation = shard_now(&world.store).generation.get();
            match (cleared, held, fenced) {
                (true, _, true) => {
                    let End::Restart(refused) = &third.end else {
                        panic!("{name}: {:?}", third.end);
                    };
                    assert_eq!(refused.check, restart::Check::Unheld, "{name}");
                    assert_eq!(third.hold, Some(Hold::Fenced(world.fence(0))), "{name}");
                    assert_eq!((world.attempts(), world.writes()), (2, writes), "{name}");
                }
                (false, true, _) => {
                    assert!(
                        matches!(third.end, End::Restarted),
                        "{name}: {:?}",
                        third.end
                    );
                    assert_eq!(world.attempts(), 3, "{name}");
                }
                _ => {
                    assert!(matches!(third.end, End::Resumed), "{name}: {:?}", third.end);
                    let attempts = 2 + u32::from(bumped);
                    assert_eq!(world.attempts(), attempts, "{name}");
                    let session = (generation << 32) | u64::from(2 * attempts);
                    assert_eq!(
                        (world.fence(0), world.fence(1)),
                        (session, session),
                        "{name}"
                    );
                }
            }
            assert!(!world.marked(), "{name}");
        }
    }
}

fn exited(world: &mut World, start: Start, name: &str) {
    let first = world.start(start);
    assert!(matches!(first.end, End::Exited), "{name}: {:?}", first.end);
    assert_eq!(first.late, 0, "{name}");
    assert!(!world.marked(), "{name}: no marker");
    assert_eq!(world.attempts(), 1, "{name}");
}

#[test]
fn a_boot_behind_an_exit_of_a_first_acquisition_leaves_an_owner_unless_page_0_is_fenced() {
    for (kind, shard_of) in ORIGINS {
        for behind in 3..=EFFECTS.len() {
            let name = format!("{kind}, exit behind {} and a boot", EFFECTS[behind - 1]);
            let mut world = World::over(shard_of());
            let exits = Start {
                exits: Some(behind),
                ..Start::default()
            };
            exited(&mut world, exits, &name);
            world.boot();
            let generation = shard_now(&world.store).generation.get();
            let fenced = world.fence(0) >> 32 == generation;
            assert_eq!(fenced, behind >= 11, "{name}");
            let writes = world.writes();
            let second = world.start(resuming());
            if fenced {
                let End::Restart(refused) = &second.end else {
                    panic!("{name}: {:?}", second.end);
                };
                assert_eq!(
                    (refused.check.clone(), refused.flip),
                    (restart::Check::Unheld, None),
                    "{name}"
                );
                assert_eq!(second.hold, Some(Hold::Fenced(world.fence(0))), "{name}");
                assert_eq!(second.trace, UNHELD, "{name}");
                assert_eq!((world.attempts(), world.writes()), (1, writes), "{name}");
            } else {
                assert!(
                    matches!(second.end, End::Resumed),
                    "{name}: {:?}",
                    second.end
                );
                assert_eq!(world.attempts(), 2, "{name}");
                let session = (generation << 32) | 4;
                assert_eq!(
                    (world.fence(0), world.fence(1)),
                    (session, session),
                    "{name}"
                );
            }
            assert!(!world.marked(), "{name}");
        }
    }
}

#[test]
fn a_first_acquisition_that_reached_its_boundary_is_the_restart_s_and_the_resume_holds() {
    let confirmed = |refusal| Start {
        exits: Some(10),
        confirm: Some(Answer::Refuse(refusal)),
        ..Start::default()
    };
    let behind = |effect: usize| Start {
        exits: Some(effect),
        ..Start::default()
    };
    let rows = [
        ("an exit behind the Acquire", behind(6)),
        ("an exit behind the fresh Report", behind(7)),
        ("an exit behind the activation write", behind(8)),
        ("an exit behind the activation read-back", behind(9)),
        (
            "an exit behind a Confirm the store rejected",
            confirmed(Refusal::Rejected),
        ),
        (
            "an exit behind a Confirm the store denied",
            confirmed(Refusal::Denied),
        ),
        (
            "an exit behind a committed Confirm, ahead of its watermark",
            behind(10),
        ),
        ("an exit behind the fence of page 0", behind(11)),
        ("an exit behind the fence of page 1", behind(12)),
    ];
    for (name, start) in rows {
        let mut world = World::over(new_shard());
        exited(&mut world, start, name);
        let writes = world.writes();
        let (resumed, trace) = world.resume();
        let held = match resumed {
            Err(hold) => hold,
            other => panic!("{name}: the resume ran: {other:?}"),
        };
        let fenced = world.fence(0) != 0;
        let expected = match fenced {
            true => (Hold::Fenced(world.fence(0)), Vec::new()),
            false => (Hold::Registrants, vec!["device report".to_owned()]),
        };
        assert_eq!((held, trace), expected, "{name}");
        assert_eq!((world.attempts(), world.writes()), (1, writes), "{name}");
        let second = world.start(Start::default());
        assert!(
            matches!(second.end, End::Restarted),
            "{name}: {:?}",
            second.end
        );
        assert_eq!(
            (world.attempts(), second.hold, world.marked()),
            (2, None, false),
            "{name}"
        );
    }
}

#[test]
fn a_second_attachment_that_writes_while_nobody_holds_holds_the_resume() {
    for behind in 3..=5 {
        let name = format!("exit behind {}", EFFECTS[behind - 1]);
        let mut world = World::over(new_shard());
        let exits = Start {
            exits: Some(behind),
            ..Start::default()
        };
        exited(&mut world, exits, &name);
        world.disk.unit = Some(vec![0xa5; RECORD_LEN]);
        let mut listed = plane();
        let own = holder().volume;
        listed
            .listed
            .get_mut(&own)
            .unwrap()
            .push(FOREIGN.to_owned());
        let writes = world.writes();
        let (resumed, trace) = world.resume_listed(&mut listed);
        let Err(Hold::Poll(Verdict::Retire(retirement))) = resumed else {
            panic!("{name}: {resumed:?}");
        };
        assert!(
            matches!(retirement.trigger(), Trigger::Attachment(_)),
            "{name}: {retirement:?}"
        );
        assert!(trace.is_empty(), "{name}: {trace:?}");
        assert_eq!((world.attempts(), world.writes()), (1, writes), "{name}");
        assert_eq!(world.disk.unit, Some(vec![0xa5; RECORD_LEN]), "{name}");
        assert!(
            world.disk.entries.iter().all(|entry| !entry.holder),
            "{name}"
        );
    }
}

fn refused_with_no_retention_stored(
    world: &mut World,
    resumes: bool,
) -> crate::failover::retire::Retirement {
    let mut outcomes = vec![
        (RecordStep::Create, Scripted::Errno(libc::EROFS)),
        (RecordStep::Unlink, Scripted::Errno(libc::EROFS)),
    ];
    match resumes {
        true => {
            let behind_bump = Start {
                exits: Some(3),
                ..Start::default()
            };
            exited(world, behind_bump, "the first start");
        }
        false => outcomes.insert(0, (RecordStep::Create, Scripted::Pass)),
    }
    SCRIPT.set(Some(Script {
        outcomes,
        reached: vec![],
        observe: Box::new(|_| {}),
    }));
    let first = world.start(Start {
        resumes,
        ..Start::failing_write(Failed(None))
    });
    let script = SCRIPT.take().unwrap();
    let End::Fresh(refused) = &first.end else {
        panic!("the first start ended {:?}", first.end);
    };
    let failed: Vec<RecordStep> = (script.reached.iter())
        .filter(|(_, outcome)| matches!(outcome, Some(Scripted::Errno(_))))
        .map(|(step, _)| *step)
        .collect();
    assert_eq!(
        failed,
        [RecordStep::Create, RecordStep::Unlink],
        "the marker's write and the local record's removal both failed: {:?}",
        script.reached
    );
    assert!(
        matches!(
            &refused.check,
            Check::Retention { original, .. } if **original == Check::Write(Failed(None))
        ),
        "{:?}",
        refused.check
    );
    let attempts = 1 + u32::from(resumes);
    let bumped = Target {
        attempts,
        ..bumped_target(&world.store)
    };
    assert_eq!(refused.flip, Some(bumped));
    assert_eq!(
        (world.marked(), world.local(), world.attempts()),
        (false, Ok(local_record()), attempts),
        "the state directory stored no retention and kept the local record"
    );
    refused.retirement(shard(), holder().volume).unwrap()
}

#[test]
fn a_restart_behind_a_flip_request_with_no_retention_stored_serves_as_the_owner_or_issues_nothing_once_flipped()
 {
    for resumes in [false, true] {
        a_restart_follows_the_records(resumes);
    }
}

fn a_restart_follows_the_records(resumes: bool) {
    let mut unflipped = World::over(store(shard_record(0), volume_record()));
    let request = refused_with_no_retention_stored(&mut unflipped, resumes);
    let second = unflipped.start(Start::default());
    assert!(matches!(second.end, End::Restarted), "{:?}", second.end);
    let record = shard_now(&unflipped.store);
    assert_eq!(
        (record.owner, record.active, record.attempts),
        (holder().host, holder().volume, 2 + u32::from(resumes)),
        "with no flip the record names the restarted host owner of the same volume"
    );
    assert_eq!(
        request.admit(&record),
        Err(crate::failover::retire::Stale::Target),
        "the first start's request reads stale behind the restart's bump"
    );

    let mut flipped = World::over(store(shard_record(0), volume_record()));
    let request = refused_with_no_retention_stored(&mut flipped, resumes);
    Reconciler::new(client(&flipped.store))
        .flip(&StandbyGate::qualified(), shard(), request.target)
        .unwrap();
    let successor = shard_now(&flipped.store);
    assert_ne!(successor.active, holder().volume);
    assert_eq!(successor.attempts, 0);
    assert_eq!(
        role(&mut client(&flipped.store), shard(), &holder()),
        Ok(Role::Retired),
        "the next start's role read finds the volume retired and runs no sequence"
    );
    let (writes, table) = (flipped.writes(), flipped.disk.entries.clone());
    flipped.setup.relock();
    let life = Life::of(None);
    let desk = Desk {
        inner: owner_records(&flipped.setup),
        life: life.clone(),
        marker: Marker::Written,
    };
    let mut plug = Plug {
        disk: &mut flipped.disk,
        life: life.clone(),
        cntlid: 1,
        faults: Faults::default(),
    };
    let stale = restart::tests::restart_of(shard(), holder())
        .run(&mut client(&flipped.store), &desk, &mut plug)
        .unwrap_err();
    assert_eq!(
        (stale.check, stale.flip, stale.recovery),
        (restart::Check::Deposed, None, None),
        "a restart that read its role ahead of the flip refuses at its step 1"
    );
    assert!(life.trace.borrow().is_empty(), "{:?}", life.trace.borrow());
    assert_eq!(
        (
            flipped.writes(),
            &flipped.disk.entries,
            shard_now(&flipped.store)
        ),
        (writes, &table, successor),
        "the superseded owner writes no record and no page and issues no command"
    );
}

#[test]
fn a_confirm_of_the_resume_that_the_store_refuses_requests_no_flip_and_the_restart_opens() {
    for refusal in [Refusal::Rejected, Refusal::Denied] {
        let name = format!("a Confirm the store answers {refusal:?}");
        let mut world = World::over(new_shard());
        let behind_bump = Start {
            exits: Some(3),
            ..Start::default()
        };
        exited(&mut world, behind_bump, &name);
        let answer = Some(Answer::Refuse(refusal));
        let (resumed, trace) = world.resume_over(&mut plane(), answer);
        let Ok(Err(refused)) = resumed else {
            panic!("{name}: {resumed:?}");
        };
        assert_eq!(
            (refused.check.clone(), refused.flip),
            (Check::Confirm(StoreError::Refused(refusal)), None),
            "{name}"
        );
        assert!(refused.check.restarts(), "{name}: the hint names a restart");
        assert_eq!(refused.retirement(shard(), holder().volume), None, "{name}");
        assert_eq!(
            trace.last().map(String::as_str),
            Some("store shard"),
            "{name}"
        );
        assert_eq!(
            (world.marked(), world.attempts(), world.fence(0)),
            (false, 2, 0),
            "{name}: no marker, the resume's bump stands and no page is fenced"
        );
        let next = world.start(Start::default());
        assert!(matches!(next.end, End::Restarted), "{name}: {:?}", next.end);
        assert_eq!(world.attempts(), 3, "{name}");
    }
}
