use super::*;
use crate::storage::device::sim::Fault;

fn ended_behind(
    fault: Option<Fault>,
    interrupt: bool,
) -> impl FnOnce(&mut Scene<'_, '_, '_, '_>, &mut OwnerLock) {
    move |scene, _| {
        let control = scene.soak.device.clone().unwrap();
        for _ in 0..300 {
            scene.step();
        }
        assert_eq!(scene.soak.failure(), None, "premise: the run serves");
        let mut held = None;
        for _ in 0..10_000 {
            let before = read_tokens(&control).last().copied();
            scene.step();
            let last = read_tokens(&control).last().copied();
            if let Some(token) = last.filter(|token| Some(*token) != before)
                && control.try_hold(token).is_ok()
            {
                held = Some(token);
                break;
            }
        }
        let token = held.expect("premise: the soak issued a read the device holds");
        if let Some(fault) = fault {
            control.fault(token, fault);
        }
        assert_eq!(scene.soak.failure(), None, "premise: no failure yet");
        if interrupt {
            scene.soak.interrupt();
        }
        control.release(token);
    }
}

#[test]
fn oar9_the_run_behind_an_act_of_another_run() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let plants = [
        ("clean", None),
        ("changed", Some(Fault::CorruptSuccess)),
        ("failed", Some(failed_write(-5))),
    ];
    for (name, fault) in plants {
        for interrupt in [true, false] {
            let (state, mut lock) = scratch(&format!("oar9-{name}-{interrupt}"));
            let device = media(MEDIA);
            let ground = run_over(&mut lock, &device, WIDE, soak_for(300)).unwrap();
            assert_eq!(ground.failure, None, "premise: the ground run drains");
            let first = run_over(&mut lock, &device, WIDE, ended_behind(fault, interrupt)).unwrap();
            let next = run_over(&mut lock, &device, WIDE, soak_for(600)).unwrap();
            let act = first
                .failure
                .map(|failure| failure.remedy(Reach::Instance))
                .unwrap_or("none");
            println!(
                "OAR9-NEXT plant={name} sigterm={interrupt} first={:?} first_attempt={} next={:?} \
                 next_served={} next_attempt={} next_drained={} next_opened_cold={}",
                first.failure,
                first.attempts.1,
                next.failure,
                next.witnesses.served,
                next.attempts.1,
                next.line.contains("\"lifecycle\": \"drained\""),
                code(&next.line, "opened cold"),
            );
            println!("OAR9-NEXT-ACT plant={name} sigterm={interrupt} {act}");
            println!(
                "OAR9-NEXT-LINE plant={name} sigterm={interrupt} {}",
                first.line
            );
            drop(lock);
            remove(&state);
        }
    }
}

#[test]
fn oar9_a_cancel_the_soak_did_not_ask_behind_a_sigterm() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for interrupt in [false, true] {
        let (state, mut lock) = scratch(&format!("oar9-cancel-{interrupt}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WIDE, |scene, _| {
            let control = scene.soak.device.clone().unwrap();
            for _ in 0..300 {
                scene.step();
            }
            assert_eq!(scene.soak.failure(), None, "premise: the run serves");
            let mut held = None;
            for _ in 0..10_000 {
                let before = read_tokens(&control).last().copied();
                scene.step();
                let last = read_tokens(&control).last().copied();
                if let Some(token) = last.filter(|token| Some(*token) != before)
                    && control.try_hold(token).is_ok()
                {
                    held = Some(token);
                    break;
                }
            }
            let token = held.expect("premise: the soak issued a read the device holds");
            assert_eq!(scene.soak.failure(), None, "premise: no failure yet");
            if interrupt {
                scene.soak.interrupt();
            }
            let op = scene.soak.reads.last().expect("premise: a live read").op;
            assert_eq!(scene.soak.volume.cancel_read(op), Ok(()), "premise");
            control.release(token);
        })
        .unwrap();
        let act = run
            .failure
            .map(|failure| failure.remedy(Reach::Instance))
            .unwrap_or("none");
        let again = act.contains("run the soak again");
        println!(
            "OAR9-CANCEL sigterm={interrupt} named={:?} again={again} line={}",
            run.failure, run.line
        );
        if interrupt {
            assert_eq!(run.failure, Some(SoakFailure::Interrupted));
        } else {
            assert!(matches!(run.failure, Some(SoakFailure::Cancelled { .. })));
            assert!(!again, "alone it keeps the volume");
        }
        drop(lock);
        remove(&state);
    }
}
