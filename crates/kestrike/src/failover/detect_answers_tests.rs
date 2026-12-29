use super::*;

fn heard(request: ProbeRequest, prober: u64, hearing: Hearing) -> Heard {
    Heard {
        request,
        prober: host(prober),
        hearing,
    }
}

fn held() -> (Watch, Nominated) {
    let mut w = suspect();
    answer(&mut w, 31, SILENT);
    tick(&mut w, 40);
    let named = w.published()[0];
    assert!(valid(&w, &named, 41));
    (w, named)
}

#[test]
fn a_heard_answer_withholds_the_owner_s_nomination_for_a_vote_s_life_and_leaves_the_count() {
    let (mut w, named) = held();
    let ask = w.asks().next().expect("the silent owner has a target");
    assert_eq!(ask, request_for(&w, 11));
    let probed: Vec<ProbeRequest> = w.probes().collect();
    w.hear(heard(ask, 24, Hearing::Heard), 41).unwrap();
    assert!(!valid(&w, &named, 41), "host 24 hears the owner");
    assert_eq!(w.census().suspected, 1);
    assert_eq!(
        w.probes().collect::<Vec<_>>(),
        probed,
        "the probe cycle runs on"
    );
    for t in [50, 60, 70] {
        answer(&mut w, t - 5, SILENT);
        tick(&mut w, t);
        assert_eq!(w.published().len(), 0, "{t}");
        assert!(!valid(&w, &named, t + 5), "{t}");
    }
    assert!(
        valid(&w, &named, 76),
        "the answer of 41 withholds through 75, the life of a vote"
    );

    let (mut voted, named) = held();
    let request = request_for(&voted, 11);
    voted.probe(reply(request, 24, Reading::Alive), 41).unwrap();
    assert!(!valid(&voted, &named, 41));
    assert_eq!(
        voted.census().suspected,
        0,
        "an ALIVE vote takes the owner out of the count, which a HEARD answer does not"
    );
}

#[test]
fn a_silent_or_cannot_answer_leaves_the_detector_as_it_was() {
    let (mut w, named) = held();
    let ask = w.asks().next().unwrap();
    let before = w.snapshot();
    for hearing in [Hearing::Silent, Hearing::Cannot] {
        w.hear(heard(ask, 24, hearing), 41).unwrap();
        assert_eq!(w.snapshot(), before, "{hearing:?}");
    }
    assert!(valid(&w, &named, 41));
}

#[test]
fn a_heard_answer_to_an_earlier_cycle_s_ask_withholds_the_nomination() {
    let (mut w, named) = held();
    let ask = w.asks().next().unwrap();
    let earlier = ProbeRequest {
        cycle: ask.cycle + 7,
        ..ask
    };
    w.hear(heard(earlier, 24, Hearing::Heard), 41).unwrap();
    assert!(!valid(&w, &named, 41));
}

#[test]
fn an_answer_of_another_generation_or_from_a_host_that_casts_no_vote_is_refused() {
    let (mut w, named) = held();
    let ask = w.asks().next().unwrap();
    let before = w.snapshot();
    let generation = ObservationGeneration(ask.generation.0 + 1);
    let stale = [
        ProbeRequest { generation, ..ask },
        ProbeRequest {
            suspect: host(21),
            ..ask
        },
    ];
    for request in stale {
        let refused = w.hear(heard(request, 24, Hearing::Heard), 41);
        assert_eq!(refused, Err(WatchRefusal::Stale), "{request:?}");
    }
    for prober in [OWN, 11, 12, 99] {
        let refused = w.hear(heard(ask, prober, Hearing::Heard), 41);
        assert_eq!(refused, Err(WatchRefusal::Prober), "{prober}");
    }
    assert_eq!(w.snapshot(), before);
    assert!(valid(&w, &named, 41));
}

#[test]
fn a_quorum_in_the_first_window_of_an_asked_owner_s_cycle_waits_for_its_close() {
    let mut w = watch(&[record(1, 11, 2), record(2, 12, 2)]);
    w.heartbeat(&beat(12, 1, 1, &[]), key, 5).unwrap();
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    answer(&mut w, 31, SILENT);
    tick(&mut w, 35);
    assert_eq!(
        w.published().len(),
        0,
        "host 12's window closes at 35, five behind the requests about host 11"
    );
    tick(&mut w, 40);
    assert_eq!(w.published().len(), 1);
}

#[test]
fn the_observer_asks_about_a_silent_owner_it_stands_by_for_and_about_no_other_suspect() {
    let other = ShardRecord {
        standby: Some(host(11)),
        ..record(2, 12, 2)
    };
    let mut w = watch(&[record(1, 11, 2), other, record(3, 23, 2)]);
    for (t, sequence) in [(5, 1), (15, 2), (25, 3)] {
        let unhealthy = Header {
            healthy: false,
            ..header(23, 1, sequence)
        };
        w.heartbeat(&sealed(&unhealthy, &[], OWN), key, t).unwrap();
        tick(&mut w, t + 5);
    }
    let failure = |h: u64| match w.liveness(host(h)) {
        Some(Liveness::Dead(suspicion)) => Some(suspicion.failure),
        _ => None,
    };
    assert_eq!(failure(11), Some(Failure::Silent));
    assert_eq!(failure(23), Some(Failure::Declared));
    let mut probed: Vec<u64> = w.probes().map(|request| request.suspect.get()).collect();
    probed.sort_unstable();
    let asked: Vec<u64> = w.asks().map(|request| request.suspect.get()).collect();
    assert_eq!((probed, asked), (vec![11, 12, 23], vec![11]));
}

#[test]
fn a_host_answers_from_its_reading_of_a_tracked_suspect_and_from_its_receipt_of_any_other() {
    let w = suspect();
    let at = |suspect: u64, age: Option<u64>| w.hearing(host(suspect), age, 31, clock(31));
    assert_eq!(at(11, Some(29)), Hearing::Cannot, "below the onset of 30");
    assert_eq!(at(11, Some(30)), Hearing::Silent);
    assert_eq!(at(11, None), Hearing::Cannot);
    let untrusted = w.hearing(host(11), Some(30), 31, Clock::Untrusted);
    assert_eq!(untrusted, Hearing::Cannot);
    assert_eq!(at(24, Some(15)), Hearing::Heard, "a window and the jitter");
    assert_eq!(at(24, Some(16)), Hearing::Cannot);
    assert_eq!(at(24, Some(30)), Hearing::Silent);

    let mut w = watch(&[record(1, 11, 2)]);
    w.heartbeat(&beat(11, 1, 1, &[]), key, 8).unwrap();
    let heard = w.hearing(host(11), Some(2), 10, clock(10));
    assert_eq!(heard, Hearing::Heard);
    let later = w.hearing(host(11), Some(2), 24, clock(24));
    assert_eq!(
        later,
        Hearing::Cannot,
        "the detector's own receipt of a tracked host is sixteen old"
    );
}
