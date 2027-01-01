use std::sync::atomic::Ordering;

use super::{
    CLASSED_KEYS, Classed, LAB, PUTS, Round, Stepping, Upload, UploadOutcome, classed,
    classed_serving, put, turning_key,
};

#[test]
fn of_224_small_puts_in_flight_each_that_meets_a_full_journal_waits_for_the_pass_and_none_is_refused_for_it()
 {
    let _memory = super::holding_mib(670);
    const LOAD_US: u64 = 3_500_000;
    let classed = classed(Classed::Ebs, CLASSED_KEYS);
    let each = classed.2.owner.put.peer_small_puts as usize;
    assert_eq!(2 * each, 224);
    let object = vec![0x5A_u8; 1_000];
    let mut uploads: Vec<Vec<(Upload, u32)>> = vec![vec![(None, 0); each]; 2];
    let (mut named, mut published, mut from) = (0_u32, 0_u64, None::<u64>);
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        if PUTS.get().is_some_and(|puts| puts.published >= 5_000) {
            from.get_or_insert(now);
        }
        for (peer, lanes) in uploads.iter_mut().enumerate() {
            for (upload, key) in lanes {
                if upload.is_none() {
                    (*key, named) = (named, named + 1);
                }
                let key = (turning_key(*key), 0);
                let ended = put(&mut round.clients[peer], upload, key, &object, now).0;
                published += u64::from(ended == Some(UploadOutcome::Published));
            }
        }
        if from.is_some_and(|from| now >= from + LOAD_US) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 20_000,
        ..LAB
    };
    let report = classed_serving(&classed, Some(stepping), script);
    assert!(
        report.journal_waits + report.record_waits >= 224 && published >= 100_000,
        "premise: every PUT in flight waits for the journal, ahead of its grant or behind its bytes, and the pass \
         gives its room back inside the load: {published} published, {report:?}"
    );
    assert_eq!(
        (report.refused_journal, report.failed_publish),
        (0, 0),
        "a wait that ends with the run wait of 60 ms refuses each waiting PUT ahead of the pass that frees its \
         room, again and again, and a journal that has not opened, read as a closed one, refuses each PUT that was \
         granted ahead of the tenure's first pass: {report:?}"
    );
}
