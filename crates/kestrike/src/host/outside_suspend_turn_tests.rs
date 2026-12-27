use super::*;

const LENGTHS: [u64; 3] = [SECOND_US / 4, 30 * SECOND_US, 3_600 * SECOND_US];

const TURNS: usize = 8;

const READINGS: u32 = 30;

struct Swept {
    cause: Option<Cause>,
    /// Each element pairs a count of turn-clock readings with the objects the storage grants at that count.
    granted: Vec<(u32, Vec<u8>)>,
    named: bool,
}

/// After bring-up succeeds, `swept` runs up to [`TURNS`] serving turns, stopping at the first exit. It then
/// polls [`FURTHER_POLLS`] times even if a turn returned an exit. If the turn clock reaches its `at`th reading
/// (counting from one), `swept` applies `passes` before calling `ticks()`.
fn swept(at: u32, passes: Passes) -> Swept {
    let (store, media) = warm_volume();
    let named = shard_now(&store).checkpoint;
    let registry = own_holds();
    let (arena, fencing) = (arena_with(16, 9), Ticking::default());
    let (disk, control) = host_over(&registry, &media, role_pair(Role::Restart, &store));
    let script = Rc::new(Script::default());
    let serving = Box::new(Scripted(Rc::clone(&script)));
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let marks = (&mut attempts, 0);
    let recovery = recovered_on(
        Role::Restart,
        &store,
        disk,
        &arena,
        &fencing,
        serving,
        marks,
    );
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let ticks = turn_clock(&control, &script);
    let readings = Cell::new(0_u32);
    let now_us = || {
        readings.set(readings.get() + 1);
        if readings.get() == at {
            passes.apply(&script);
        }
        ticks()
    };
    let gate = HostGate::qualified();
    let brought = inline(|| {
        bring_up(
            (&gate, &Source::INITIAL),
            tenure(recovery),
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            &now_us,
            unread(&Link::default()),
        )
    });
    let mut seen = vec![(readings.get(), granted(&volume_storage))];
    let (cause, custody) = match brought {
        Err(unbrought) => {
            let Custody::Owner(owner) = &unbrought.custody else {
                panic!("premise: the bring-up returned its owner");
            };
            assert_eq!(
                unbrought.verdict.as_ref().map(|decided| decided.verdict()),
                Some(Verdict::Hold(crate::host::fallback::Held::Outcome)),
                "reading {at}"
            );
            (owner.authority_withdrawal(), unbrought.custody)
        }
        Ok(mut owner) => {
            let stop = AtomicBool::new(false);
            let mut recorded = false;
            let mut sink = std::io::sink();
            let mut duties = |_: &mut TestOwner<'_, '_, '_>, _: u64| None;
            for _ in 0..TURNS {
                let exit = turn(
                    &gate,
                    &mut owner,
                    &stop,
                    now_us(),
                    &mut duties,
                    (&mut recorded, &mut sink),
                );
                seen.push((readings.get(), granted(&volume_storage)));
                if exit.is_some() {
                    break;
                }
            }
            for _ in 0..FURTHER_POLLS {
                owner.poll(now_us());
            }
            seen.push((readings.get(), granted(&volume_storage)));
            (
                owner.authority_withdrawal(),
                Custody::Owner(Box::new(owner)),
            )
        }
    };
    let named = shard_now(&store).checkpoint == named;
    drop(release(custody, &control));
    Swept {
        cause,
        granted: seen,
        named,
    }
}

#[test]
fn a_warm_restart_grants_no_recovered_entry_behind_a_suspend_at_any_reading() {
    let mut withdrawn = 0;
    for at in 1..=READINGS {
        for us in LENGTHS {
            let counted = swept(at, Passes::Counted(us));
            let all = |(_, granted): &(u32, Vec<u8>)| *granted == WARM_VOLUME_OBJECTS;
            assert_eq!(counted.cause, None, "reading {at}, {us} us counted");
            assert!(
                counted.named && counted.granted.iter().all(all),
                "reading {at}, {us} us counted: {:?}",
                counted.granted
            );
            let slept = swept(at, Passes::Suspend(us));
            assert!(slept.named, "reading {at}, {us} us");
            if at == 1 {
                let kept = slept.cause.is_none() && slept.granted.iter().all(all);
                assert!(kept, "premise: the first reading precedes the boundary");
                continue;
            }
            assert_eq!(
                slept.cause,
                Some(Cause::Suspend),
                "reading {at}, {us} us: the tenure outlived the suspend"
            );
            let behind = slept.granted.iter().filter(|(reading, _)| *reading >= at);
            let granted: Vec<_> = behind.filter(|(_, granted)| !granted.is_empty()).collect();
            assert!(granted.is_empty(), "reading {at}, {us} us: {granted:?}");
            withdrawn += 1;
        }
    }
    assert_eq!(withdrawn, (READINGS as usize - 1) * LENGTHS.len());
}
