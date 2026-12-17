use super::*;

const INSIDE: &str = "the stop outlived its deadline inside its unregistration";
const BEHIND: &str = "the stop outlived its deadline at its unregistration";

#[test]
fn an_undo_step_that_returns_at_the_stop_s_deadline_parks_the_owner_ahead_of_the_next_native_step()
{
    child(
        "gates::an_undo_step_that_returns_at_the_stop_s_deadline_parks_the_owner_ahead_of_the_next_native_step",
        || {
            use UndoStep::{Extmem, Spdk, Unmap};
            let rows: [(bool, UndoStep, &str, &[UndoStep]); 5] = [
                (true, Spdk, INSIDE, &[Spdk]),
                (true, Unmap, INSIDE, &[Spdk, Unmap]),
                (true, Extmem, BEHIND, &[Spdk, Unmap, Extmem]),
                (false, Spdk, INSIDE, &[Spdk]),
                (false, Extmem, BEHIND, &[Spdk, Extmem]),
            ];
            let bdfs = [
                "0000:5d:0a.0",
                "0000:5d:0a.1",
                "0000:5d:0a.2",
                "0000:5d:0a.3",
                "0000:5d:0a.4",
                "0000:5d:0a.5",
                "0000:5d:0a.6",
                "0000:5d:0a.7",
                "0000:5d:0b.0",
                "0000:5d:0b.1",
            ];
            let cases = rows
                .into_iter()
                .flat_map(|row| LATENESS.map(|lateness| (row, lateness)));
            for (bdf, ((mapped, at, why, ran), (how, late))) in bdfs.into_iter().zip(cases) {
                let step = apart(bdf, move |hooks| {
                    let deadlines = hooks.deadlines.clone();
                    hooks.mapped = mapped;
                    hooks.undoing = (
                        at,
                        Box::new(move || clocked(&deadlines, Deadline::Stop, late)),
                    );
                });
                let case = format!("mapped {mapped}, {at:?}, {how}");
                let (log, undone) = parked_undone(&step, bdf, why);
                assert_eq!(undone, ran, "{case}: the undo steps that began");
                assert!(log.contains(&Call::Free), "{case}: {log:?}");
                assert!(!log.contains(&Call::Detach), "{case}: {log:?}");
                assert_eq!(
                    began(&step.deadlines),
                    [Deadline::Attach, Deadline::Stop, Deadline::Teardown],
                    "{case}"
                );
                assert!(
                    clocked(&step.deadlines, Deadline::Teardown, Clocked::running),
                    "{case}: the teardown's deadline keeps running"
                );
                assert_eq!(step.written(), accepted_ebs(bdf), "{case}");
            }
        },
    );
}

#[test]
fn a_stop_due_behind_its_teardown_s_arm_parks_the_owner_ahead_of_the_first_undo_step() {
    child(
        "gates::a_stop_due_behind_its_teardown_s_arm_parks_the_owner_ahead_of_the_first_undo_step",
        || {
            for (bdf, (how, late)) in ["0000:5d:0c.0", "0000:5d:0c.1"].into_iter().zip(LATENESS) {
                let (phase, teardown) = (
                    Arc::new(Contained::default()),
                    Arc::new(Contained::default()),
                );
                let (containing, tearing) = (phase.clone(), teardown.clone());
                let (holding, held) = std::sync::mpsc::channel();
                let stopping = std::thread::spawn(move || {
                    let setup = recorded_attach(0, Live::Recorded, bdf);
                    let mappings = setup.lock.mappings().unwrap();
                    let provenance = Provenance {
                        instance: &mappings.instance,
                        boot: &mappings.boot,
                    };
                    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                    let (mut registration, undone) = registration_tests::undoing_behind(
                        &env,
                        &arena,
                        true,
                        (UndoStep::Spdk, Box::new(|| {})),
                    );
                    HELD.set(Some(Box::new(move |why: &str| {
                        holding.send((why.to_owned(), calls(), undone())).unwrap();
                    })));
                    let (attaching, _) = reserved_for(PHASE, containing.clone());
                    let attaching = attaching.begin();
                    let mut claim = None;
                    let within = Within {
                        deadline: &attaching,
                        claim: &mut claim,
                    };
                    let nvme = mappings.nvme.as_ref().unwrap();
                    let (host, lock, limits) = (setup.host(), &setup.lock, limits().unwrap());
                    let disk = attach::<Scripted>(
                        host,
                        lock,
                        &mut registration,
                        provenance,
                        nvme,
                        limits,
                        within,
                    )
                    .unwrap();
                    let (reserved, clock) = reserved_for(PHASE, containing);
                    let deadline = reserved.begin();
                    let (watchdog, _clock) = crate::native::watchdog_tests::scripted(tearing);
                    let arm = move || {
                        late(&clock);
                        Ok(watchdog)
                    };
                    drop(disk.stop(registration, SMOKE.patience, &deadline, arm));
                });
                let (why, log, undone) = held
                    .recv_timeout(SETTLED)
                    .expect("the stop's thread parked in `hold`");
                assert_eq!(why, INSIDE, "{how}");
                assert_eq!(undone, Vec::new(), "{how}: no undo step began");
                assert!(log.contains(&Call::Free), "{how}: {log:?}");
                assert!(!log.contains(&Call::Detach), "{how}: {log:?}");
                let containing = Instant::now();
                while phase.0.load(Ordering::SeqCst) == 0 {
                    assert!(
                        containing.elapsed() < SETTLED,
                        "{how}: the expiry asked for no containment"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert_eq!(phase.0.load(Ordering::SeqCst), 1, "{how}");
                assert_eq!(
                    teardown.0.load(Ordering::SeqCst),
                    0,
                    "{how}: the teardown's deadline keeps running"
                );
                assert!(scripted_attached(bdf), "{how}: the address stays attached");
                assert!(!stopping.is_finished(), "{how}: the owner stays parked");
            }
        },
    );
}

const QPAIR: &str = "the attach outlived its deadline ahead of its queue pair";
const TIMEOUT: &str = "the attach outlived its deadline ahead of its timeout registration";
const ROLLBACK: &str = "the attach outlived its deadline ahead of its rollback detach";

#[test]
fn a_configuration_call_that_returns_at_the_attach_s_deadline_parks_the_owner_ahead_of_the_next_gated_call()
 {
    child(
        "gates::a_configuration_call_that_returns_at_the_attach_s_deadline_parks_the_owner_ahead_of_the_next_gated_call",
        || {
            let refused = Live::Serial("vol0fedcba9876543210");
            let rows: [(Live, Call, &str, Call); 4] = [
                (
                    Live::Recorded,
                    Call::NamespaceFacts,
                    QPAIR,
                    Call::AllocQpair,
                ),
                (
                    Live::Recorded,
                    Call::AllocQpair,
                    TIMEOUT,
                    Call::RegisterTimeout,
                ),
                (refused, Call::Pci, ROLLBACK, Call::Detach),
                (Live::NoQpair, Call::AllocQpair, ROLLBACK, Call::Detach),
            ];
            let bdfs = [
                "0000:5d:0d.0",
                "0000:5d:0d.1",
                "0000:5d:0d.2",
                "0000:5d:0d.3",
                "0000:5d:0d.4",
                "0000:5d:0d.5",
                "0000:5d:0d.6",
                "0000:5d:0d.7",
            ];
            let cases = rows
                .into_iter()
                .flat_map(|row| LATENESS.map(|lateness| (row, lateness)));
            for (bdf, ((live, inside, why, gated), (how, late))) in bdfs.into_iter().zip(cases) {
                let step = apart_live(bdf, live, move |hooks| {
                    let deadlines = hooks.deadlines.clone();
                    Scripted::entering(
                        inside,
                        Box::new(move || clocked(&deadlines, Deadline::Attach, late)),
                    );
                });
                let case = format!("{inside:?} ahead of {gated:?}, {how}");
                let log = parked(&step, bdf, why);
                assert!(log.contains(&inside), "{case}: {log:?}");
                assert!(!log.contains(&gated), "{case}: {log:?}");
                assert!(!log.contains(&Call::RegisterTimeout), "{case}: {log:?}");
                assert!(!log.contains(&Call::Detach), "{case}: {log:?}");
                assert_eq!(
                    step.written(),
                    "",
                    "{case}: the late attach printed nothing"
                );
                assert_eq!(began(&step.deadlines), [Deadline::Attach], "{case}");
            }
        },
    );
}

const SETUP_LIMIT: Duration = Duration::from_secs(30);

#[test]
fn a_connect_whose_steps_each_stay_inside_the_setup_limit_outruns_the_attach_s_deadline_and_parks_the_owner()
 {
    child(
        "gates::a_connect_whose_steps_each_stay_inside_the_setup_limit_outruns_the_attach_s_deadline_and_parks_the_owner",
        || {
            let rows = [
                (Live::Recorded, "0000:5d:0e.0"),
                (Live::Unconnected, "0000:5d:0e.1"),
            ];
            for (live, bdf) in rows {
                let step = apart_live(bdf, live, move |hooks| {
                    let deadlines = hooks.deadlines.clone();
                    Scripted::on_connect(Box::new(move || {
                        let steps = [12, 24, 36].map(Duration::from_secs);
                        let expired = clocked(&deadlines, Deadline::Attach, |clock| {
                            steps.map(|reading| clock.wake_at(reading))
                        });
                        assert!(steps[0] < SETUP_LIMIT && steps[2] - steps[1] < SETUP_LIMIT);
                        assert!(steps[1] < PHASE && PHASE < steps[2]);
                        assert_eq!(expired, [false, false, true]);
                    }));
                });
                let log = parked(
                    &step,
                    bdf,
                    "the attach outlived its deadline at its connect",
                );
                assert_eq!(log, [Call::ConnectOptions, Call::Connect], "{bdf}");
                assert_eq!(
                    step.written(),
                    "",
                    "{bdf}: the late connect printed nothing"
                );
                assert_eq!(began(&step.deadlines), [Deadline::Attach], "{bdf}");
            }
        },
    );
}
