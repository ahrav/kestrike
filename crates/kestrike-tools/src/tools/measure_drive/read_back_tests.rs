//! Every acknowledged steady fill is read back once behind the steady phase and
//! compared as a hit, and the closing line's `read_back` is their count. A read-back whose bytes
//! differ, that misses, is refused or fails ends the run with a failed line of the phase
//! `read_back`, and a read-back the client answers `busy` is offered again in its place. Where
//! one turn decides a read-back that is no hit and one whose bytes differ, the run's stop and
//! its failed line are the differing one's. Where one turn decides several read-backs that are
//! no hit, the run's stop and its failed line are those of the one the client handed over
//! first. The
//! control runs the driver compiled beside a comparison that is a constant false
//! and shows the check fire.

use super::support_tests::{
    Asked, CONCURRENCY, Call, Case, Change, File, POPULATION, Rig, content, differences, drive,
    due_us, stops_at,
};
use super::{Bound, Cause, Decision, Phase, Stop, TURN_US, planted_compare_tests};

/// The steady requests that miss, in the tape's order: each reads a key above the loaded ones.
fn misses(case: &Case) -> Vec<Asked> {
    let missed = |asked: &&Asked| asked.key >= POPULATION;
    case.steady.iter().filter(missed).copied().collect()
}

/// The keys of the read-backs of the run that wrote `file`, in their order: the GETs `rig`
/// admitted between the steady phase's end and the saturation phase's begin.
fn read_backs(rig: &Rig, file: &File) -> Vec<u64> {
    let (steady, saturation) = (file.span("steady"), file.span("saturation"));
    let behind_steady = steady.end_us.expect("the phase closed")..saturation.begin_us;
    rig.gets_in(&behind_steady)
}

/// The tape time, on the clock of `file`, of the steady request that first reads `key`.
fn tape_time_us(case: &Case, file: &File, key: u64) -> u64 {
    let at = case.steady.iter().position(|asked| asked.key == key);
    let at = at.expect("the steady phase reads the key");
    due_us(file.span("steady").begin_us, at)
}

#[test]
fn every_acknowledged_steady_fill_is_read_back_once_and_the_closing_line_counts_them() {
    let case = Case::new();
    let misses = misses(&case);
    assert!(misses.len() >= 3, "the tape holds misses: {misses:?}");
    // The second fill is refused, so it is a row and no acknowledged fill.
    let refused = misses[1].key;
    let mut rig = Rig::put(refused, 0, Change::To(Decision::Refused));
    let file = case.closes(&mut rig);
    let fills = |outcome: &str| {
        let rows = file.span("steady").rows.iter();
        let fills = rows.filter(|row| row.op == "fill" && row.outcome == outcome);
        fills.map(|row| row.key).collect::<Vec<u64>>()
    };
    let acked: Vec<u64> = misses.iter().map(|asked| asked.key).collect();
    let acked: Vec<u64> = acked.into_iter().filter(|key| *key != refused).collect();
    assert_eq!(
        (fills("acked"), fills("refused")),
        (acked.clone(), vec![refused])
    );
    // The refused fill's row holds its tape row's body size and no count of compared bytes.
    let mut rows = file.span("steady").rows.iter();
    let row = rows.find(|row| row.op == "fill" && row.key == refused);
    let row = row.expect("the refused fill has a row");
    let sizes = (row.bytes, row.compared);
    assert_eq!(sizes, (misses[1].body as u64, None), "{}", row.line);
    // A fill that ends refused is intended at the tape time of its miss, which stands ahead of
    // the fill's admission, and not at its start.
    assert_eq!(
        row.intended_us,
        tape_time_us(&case, &file, refused),
        "{}",
        row.line
    );
    assert!(row.intended_us < row.start_us, "{}", row.line);
    assert_eq!(
        read_backs(&rig, &file),
        acked,
        "one read-back for each acknowledged fill"
    );
    // The refused fill is a fill row that `fills` leaves out, and a miss that is not read back.
    let fill_rows = case.load.len() + misses.len();
    let [_, _, fills, counted] = file.closed();
    assert_eq!((fills, counted), (fill_rows as u64 - 1, acked.len() as u64));
}

#[test]
fn a_miss_of_a_loaded_key_is_filled_and_read_back_for_each_fill_and_a_failed_fill_is_not() {
    let case = Case::new();
    let misses = misses(&case);
    // The steady phase reads one loaded key twice or more. The client answers the first two GETs
    // of that key as misses, and fails the fill of the tape's third miss.
    let reads = |key: u64| case.steady.iter().filter(move |asked| asked.key == key);
    let again = |asked: &&Asked| asked.key < POPULATION && reads(asked.key).count() >= 2;
    let again = *case
        .steady
        .iter()
        .find(again)
        .expect("a loaded key read twice");
    let failed = misses[2].key;
    let missed = Rig::get(again.key, 0, Change::To(Decision::Miss));
    let missed = missed.and_get(again.key, 1, Change::To(Decision::Miss));
    let mut rig = missed.and_put(failed, 0, Change::To(Decision::Failed));
    let file = case.closes(&mut rig);
    assert_eq!(
        rig.changed, 3,
        "the three planted decisions reached the driver"
    );
    // Each of the two misses has its fill directly behind it, with the miss's intended time, and
    // the key's later GETs hit.
    let rows = file.span("steady").rows.iter().enumerate();
    let of_key: Vec<_> = rows.filter(|(_, row)| row.key == again.key).collect();
    let ends = of_key.iter();
    let ends: Vec<_> = ends
        .map(|(_, row)| (row.op.as_str(), row.outcome.as_str()))
        .collect();
    let filled_miss = [("get", "miss"), ("fill", "acked")];
    let mut expected = [filled_miss, filled_miss].concat();
    expected.resize(reads(again.key).count() + 2, ("get", "hit"));
    assert_eq!(ends, expected);
    for pair in [&of_key[..2], &of_key[2..4]] {
        let ((at, get), (behind, fill)) = (pair[0], pair[1]);
        let stands = (behind, fill.intended_us);
        assert_eq!(stands, (at + 1, get.intended_us), "{}", fill.line);
    }
    // The driver put the key's content three times: its load fill and its two steady fills.
    let puts = rig.puts.iter().filter(|(key, _, _)| *key == again.key);
    let puts: Vec<Vec<u8>> = puts
        .map(|(_, metadata, body)| [&metadata[..], &body[..]].concat())
        .collect();
    let put = content(again.key, again.metadata + again.body);
    assert_eq!(puts, [put.clone(), put.clone(), put]);
    // The failed fill is a row and no acknowledged fill, and holds its tape row's body size.
    let mut fills = file.span("steady").rows.iter();
    let fill = fills.find(|row| row.op == "fill" && row.key == failed);
    let fill = fill.expect("the failed fill has a row");
    let ended = (fill.outcome.as_str(), fill.bytes, fill.compared);
    assert_eq!(
        ended,
        ("error", misses[2].body as u64, None),
        "{}",
        fill.line
    );
    // A fill that ends failed is intended at the tape time of its miss, ahead of its start.
    assert_eq!(
        fill.intended_us,
        tape_time_us(&case, &file, failed),
        "{}",
        fill.line
    );
    assert!(fill.intended_us < fill.start_us, "{}", fill.line);
    // One read-back for each acknowledged fill, in the tape's order of the fills: two of the
    // loaded key, and none of the key whose fill failed.
    let mut planted = 0;
    let mut acked = Vec::new();
    for asked in &case.steady {
        planted += usize::from(asked.key == again.key);
        let missed_twice = asked.key == again.key && planted <= 2;
        let filled = asked.key >= POPULATION && asked.key != failed;
        acked.extend((missed_twice || filled).then_some(asked.key));
    }
    assert_eq!(read_backs(&rig, &file), acked);
    let [_, _, fills, counted] = file.closed();
    let fill_rows = (case.load.len() + acked.len()) as u64;
    assert_eq!((fills, counted), (fill_rows, acked.len() as u64));
}

#[test]
fn a_read_back_the_client_answers_busy_is_offered_again_and_every_fill_is_read_back() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    let acked: Vec<u64> = misses(&case).iter().map(|asked| asked.key).collect();
    assert!(acked.len() > CONCURRENCY, "{acked:?}");
    // The client admits the first loop of read-backs and holds the first one's decision back
    // for two turns. It is busy for those two turns, with that read-back in flight, and hands
    // it over in the turn that ends the busy span. The key's first GET is the steady request
    // that missed, and its second the read-back.
    let ends_us = clean.span("steady").end_us.expect("the phase closed");
    let mut rig = Rig::get(acked[0], 1, Change::Hold(2));
    let busy_us = ends_us + TURN_US..ends_us + 3 * TURN_US;
    rig.busy_us = busy_us.clone();
    let file = case.closes(&mut rig);
    assert_eq!(rig.changed, 1, "the hold reached the driver");
    let flying = rig.flying_in(&(ends_us..busy_us.end));
    assert_eq!(
        flying,
        [CONCURRENCY, 1, 1],
        "the held read-back flies alone"
    );
    // Each busy turn offers the loop's next read-back once, the fourth, and nothing behind it.
    let next = acked[CONCURRENCY];
    let offers = [busy_us.start, busy_us.start + TURN_US].map(|at_us| (at_us, Call::Get, next));
    assert_eq!(rig.busy(), offers);
    // The read-back the client answered `busy` keeps its place behind the loop admitted ahead
    // of it: one read-back for each acknowledged fill, in the fills' order, the fourth from
    // the turn the client has room.
    assert_eq!(read_backs(&rig, &file), acked);
    let admitted = rig.gets().iter().find(|(at_us, _)| *at_us >= busy_us.start);
    assert_eq!(admitted, Some(&(busy_us.end, next)));
    assert_eq!(file.closed()[3], acked.len() as u64);
    // The file holds what a run with no fault holds through the read-back's opening line, found
    // in each file: the two busy turns stand behind that line's reading of the client's
    // counters.
    let (closing, found) = (clean.line_of("read_back", 0), file.line_of("read_back", 0));
    assert_eq!(file.lines[..found], clean.lines[..closing]);
    // The read-back's closing line stands next to its opening line, two turns later than with
    // no fault, and states the two refused offers that the rig counts as its retries.
    let closes = |file: &File| {
        let edge = file
            .edges
            .iter()
            .find(|edge| edge.phase == "read_back" && edge.closes);
        let edge = edge.expect("the read-back closes");
        (
            edge.stamp_us,
            edge.handle["fetch.get_retries"],
            edge.poll_turns,
        )
    };
    let ((clean_us, _, clean_turns), (late_us, retries, turns)) = (closes(&clean), closes(&file));
    assert_eq!((late_us, retries), (clean_us + 2 * TURN_US, 2));
    assert_eq!(turns, clean_turns.map(|turns| turns + 2));
    // No line stands between the read-back's two lines, and the saturation opens directly
    // behind them.
    assert!(file.lines[found].starts_with("{\"phase\":\"read_back\",\"end_us\":"));
    assert_eq!(file.line_of("saturation", 0), found + 2);
}

/// A read-back the client answers `busy` with no request in flight keeps its place, also where
/// it is the loop's last. The fill of the tape's second miss is refused, so the steady phase
/// acknowledges one fill more than a loop's slots and the read-back's second pass offers one
/// GET, the last. The client is busy for the turn of that pass: the loop has nothing in flight
/// and nothing to select behind that GET, takes a turn and offers the GET again, which the
/// client admits. Every acknowledged fill is read back once, in the fills' order, and the
/// closing line counts them. A loop that ends where nothing is in flight and no request stands
/// behind the one the client answered `busy` reads one fill less back and closes the file with
/// the same count.
#[test]
fn the_last_read_back_answered_busy_with_nothing_in_flight_is_offered_again_and_read_back() {
    let case = Case::new();
    let misses = misses(&case);
    let refused = misses[1].key;
    let acked = misses.iter().map(|asked| asked.key);
    let acked: Vec<u64> = acked.filter(|key| *key != refused).collect();
    assert_eq!(acked.len(), CONCURRENCY + 1, "{acked:?}");
    let refusing = || Rig::put(refused, 0, Change::To(Decision::Refused));
    let unhindered = case.closes(&mut refusing());
    let ends_us = unhindered.span("steady").end_us.expect("the phase closed");
    // The client is busy for the second turn behind the steady phase alone.
    let mut rig = refusing();
    let busy_us = ends_us + TURN_US..ends_us + 2 * TURN_US;
    rig.busy_us = busy_us.clone();
    let file = case.closes(&mut rig);
    assert_eq!(rig.changed, 1, "the refusal reached the driver");
    // The first turn decides a full loop, the busy turn starts with nothing in flight, and the
    // third decides the last read-back.
    let flying = rig.flying_in(&(ends_us..busy_us.end + TURN_US));
    assert_eq!(
        flying,
        [CONCURRENCY, 0, 1],
        "the last read-back flies alone"
    );
    let last = acked[CONCURRENCY];
    assert_eq!(rig.busy(), [(busy_us.start, Call::Get, last)]);
    let admitted = rig.gets().iter().find(|(at_us, _)| *at_us >= busy_us.start);
    assert_eq!(admitted, Some(&(busy_us.end, last)));
    assert_eq!(read_backs(&rig, &file), acked);
    assert_eq!(file.closed()[3], acked.len() as u64);
    // The read-back closes behind its third turn, one turn behind the busy span's end.
    let mut edges = file.edges.iter();
    let closes = edges.find(|edge| edge.phase == "read_back" && edge.closes);
    let closes_us = closes.map(|edge| edge.stamp_us);
    assert_eq!(closes_us, Some(busy_us.end + TURN_US));
}

#[test]
fn a_read_back_that_differs_misses_is_refused_or_fails_ends_the_run_behind_the_steady_phase() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    let misses = misses(&case);
    // The first read-back is decided in the first turn behind the steady phase, and the last in
    // a later turn, behind the first loop of read-backs.
    assert!(misses.len() > CONCURRENCY, "{misses:?}");
    // The lines of a run with no fault through the read-back's opening line.
    let ahead = clean.line_of("read_back", 0);
    for asked in [misses[0], misses[misses.len() - 1]] {
        let differ = differences(&asked).into_iter().map(|(change, offset)| {
            let why = format!("\"why\":\"differs\",\"offset\":{offset}");
            (change, Cause::Differs(offset as u64), why)
        });
        let unread = [
            (Decision::Miss, Cause::Miss, "miss"),
            (Decision::Refused, Cause::Refused, "refused"),
            (Decision::Failed, Cause::Error, "error"),
        ]
        .map(|(to, cause, why)| {
            let why = format!("\"why\":\"{why}\",\"offset\":null");
            (Change::To(to), cause, why)
        });
        for (change, cause, why) in differ.chain(unread) {
            // The key's first GET is the steady request that missed, and its second the
            // read-back.
            let mut rig = Rig::get(asked.key, 1, change.clone());
            let (file, ended) = case.run(&mut rig, drive);
            assert_eq!(rig.changed, 1, "{change:?} reached the driver");
            let stopped = matches!(
                ended,
                Err(Stop::Failed { phase: Phase::ReadBack, key, cause: found })
                    if key == asked.key && found == cause
            );
            assert!(stopped, "{change:?}: {ended:?}");
            // The turn that handed the read-back's decision over is the driver's last call of
            // the client: it offers no request and takes no turn behind the turn of its stop.
            assert_eq!(rig.changed_at, Some(rig.calls), "{change:?}");
            // The driver asks the end's bound of the phase that stopped as well: the rig is
            // asked at both bounds of the load, of the steady phase and of the read-back, and
            // at no bound of a saturation.
            let bounds: Vec<(Phase, Bound)> = rig
                .bounds
                .iter()
                .map(|(phase, bound, ..)| (*phase, *bound))
                .collect();
            let expected: Vec<(Phase, Bound)> = [Phase::Load, Phase::Steady, Phase::ReadBack]
                .into_iter()
                .flat_map(|phase| [(phase, Bound::Begin), (phase, Bound::End)])
                .collect();
            assert_eq!(bounds, expected, "{change:?}");
            let key = asked.key;
            let failed = format!("{{\"failed\":{{\"phase\":\"read_back\",\"key\":{key},{why}}}}}");
            // The steady phase closed whole and the read-back opened ahead of the failed line,
            // which stands in the place of the read-back's closing line, and no saturation
            // phase opened.
            let (last, closed) = file.lines.split_last().expect("the file holds a line");
            assert_eq!(
                (last, closed),
                (&failed, &clean.lines[..ahead]),
                "{change:?}"
            );
        }
    }
}

/// A read-back that is no hit yields to every other stop of its turn. The first two read-backs
/// are admitted in one pass and decided in one turn, the first behind the steady phase: one
/// misses and the other comes back with a wrong byte at offset 1. The run's stop and the
/// file's failed line are the wrong byte's, whichever of the two keys holds which fault, in
/// the order of admission and in its reverse. Both planted decisions reach the driver, which
/// takes no turn behind the turn of a stop, so one turn handed both over. A driver that keeps
/// the first stop of a turn ends the run at the miss wherever the client hands the miss over
/// first, and a caller that takes a missed read-back as its exercise's own end then passes
/// over the wrong byte.
#[test]
fn a_read_back_of_other_bytes_outranks_a_read_back_of_its_turn_that_is_no_hit() {
    let case = Case::new();
    let misses = misses(&case);
    assert!(misses.len() >= 2 && CONCURRENCY >= 2, "{misses:?}");
    // A missed key's read-back is its GET behind its GETs of the steady phase.
    let read_back = |asked: &Asked| case.steady_gets_of(asked.key, case.steady.len());
    for (missed, wrong) in [(misses[0], misses[1]), (misses[1], misses[0])] {
        for reversed in [false, true] {
            let unserved = Rig::get(missed.key, read_back(&missed), Change::To(Decision::Miss));
            let mut rig = unserved.and_get(wrong.key, read_back(&wrong), Change::Flip(1));
            rig.reversed = reversed;
            let (file, ended) = case.run(&mut rig, drive);
            let order = format!("a miss of {} reversed {reversed}", missed.key);
            assert_eq!(rig.changed, 2, "{order}: both decisions reached the driver");
            assert_eq!(rig.changed_at, Some(rig.calls), "{order}");
            let stopped = matches!(
                ended,
                Err(Stop::Failed { phase: Phase::ReadBack, key, cause: Cause::Differs(1) })
                    if key == wrong.key
            );
            assert!(stopped, "{order}: {ended:?}");
            stops_at(&file, "read_back", wrong.key, 1);
        }
    }
}

/// Of the read-backs of one turn that were not served, the first that the client hands over
/// is the run's stop. The first read-backs are admitted in one pass and decided in one turn,
/// the first behind the steady phase. Two of them are not served, each for a cause of its own
/// among a miss, a refusal and a failure, in each pairing of two causes and in both orders of
/// the pair; in the last scene the three of the turn are not served, one for each cause. The
/// client hands the turn's decisions over in the order of their admission or in its reverse.
/// The returned stop, its sentence and the file's failed line name the key and the cause of
/// the read-back that was handed over first, and every planted decision reached the driver in
/// the turn of that stop. A driver in which a later read-back that was not served replaces an
/// earlier one ends each of these runs with the key and the cause of the one handed over last.
#[test]
fn the_first_of_the_unserved_read_backs_of_one_turn_is_the_run_s_stop_and_its_failed_line() {
    let case = Case::new();
    let misses = misses(&case);
    assert!(misses.len() >= 3 && CONCURRENCY >= 3, "{misses:?}");
    // A missed key's read-back is its GET behind its GETs of the steady phase.
    let read_back = |asked: &Asked| case.steady_gets_of(asked.key, case.steady.len());
    let unserved = [
        (Decision::Miss, Cause::Miss, "miss"),
        (Decision::Refused, Cause::Refused, "refused"),
        (Decision::Failed, Cause::Error, "error"),
    ];
    // The causes of the turn's first read-backs, in the order of their admission.
    let scenes: [&[usize]; 7] = [
        &[0, 1],
        &[1, 0],
        &[0, 2],
        &[2, 0],
        &[1, 2],
        &[2, 1],
        &[0, 1, 2],
    ];
    for causes in scenes {
        for reversed in [false, true] {
            let mut rig = Rig::default();
            for (asked, cause) in misses.iter().zip(causes) {
                let to = Change::To(unserved[*cause].0.clone());
                rig = rig.and_get(asked.key, read_back(asked), to);
            }
            rig.reversed = reversed;
            let (file, ended) = case.run(&mut rig, drive);
            let order = format!("the causes {causes:?} reversed {reversed}");
            assert_eq!(
                rig.changed,
                causes.len(),
                "{order}: every decision reached the driver"
            );
            assert_eq!(rig.changed_at, Some(rig.calls), "{order}");
            // The first that the client handed over: the first admitted, or the last of the
            // planted ones where the rig hands the turn's decisions over in reverse.
            let first = if reversed { causes.len() - 1 } else { 0 };
            let (key, (_, cause, why)) = (misses[first].key, &unserved[causes[first]]);
            let stop = ended.expect_err(&order);
            let stopped = matches!(
                &stop,
                Stop::Failed { phase: Phase::ReadBack, key: at, cause: found }
                    if *at == key && found == cause
            );
            assert!(stopped, "{order}: {stop:?}");
            assert_eq!(
                stop.to_string(),
                format!("the run stopped in read_back at the GET of key {key}: {why}"),
                "{order}"
            );
            let failed = format!(
                "{{\"failed\":{{\"phase\":\"read_back\",\"key\":{key},\"why\":\"{why}\",\"offset\":null}}}}"
            );
            assert_eq!(file.last(), failed, "{order}");
        }
    }
}

/// A read-back is compared with its key's content also where the driver holds that content from
/// the hit it compared last. The client answers the first two GETs of one loaded key as misses,
/// ahead of the tape's first new key, so the key is filled twice and its two read-backs follow
/// each other: the driver compares the second with the content it holds from the first. That
/// second read-back comes back with one wrong byte, and the run stops there with the failed
/// line of the read-back. A driver that takes a read-back of the key it compared last as
/// compared closes the file.
#[test]
fn a_read_back_of_the_key_the_driver_compared_last_is_held_to_that_key_s_content() {
    let case = Case::new();
    let fresh = case.steady.iter().position(|asked| asked.key >= POPULATION);
    let fresh = fresh.expect("a steady request misses");
    let twice = |asked: &Asked| case.steady_gets_of(asked.key, fresh) >= 2;
    let again = case.steady[..fresh].iter().copied().find(twice);
    let again = again.expect("a loaded key read twice ahead of the first new key");
    let missed_twice = || {
        let missed = Rig::get(again.key, 0, Change::To(Decision::Miss));
        missed.and_get(again.key, 1, Change::To(Decision::Miss))
    };
    let mut reference = missed_twice();
    let clean = case.closes(&mut reference);
    let keys = read_backs(&reference, &clean);
    assert_eq!(keys[..2], [again.key, again.key], "{keys:?}");
    // The key's GETs of the steady phase stand ahead of its two read-backs: the second
    // read-back is the key's GET behind those and behind the first read-back.
    let second = case.steady_gets_of(again.key, case.steady.len()) + 1;
    let mut rig = missed_twice().and_get(again.key, second, Change::Flip(1));
    let (file, ended) = case.run(&mut rig, drive);
    assert_eq!(
        rig.changed, 3,
        "the two misses and the wrong byte reached the driver"
    );
    let stopped = matches!(
        ended,
        Err(Stop::Failed { phase: Phase::ReadBack, key, cause: Cause::Differs(1) })
            if key == again.key
    );
    assert!(stopped, "{ended:?}");
    stops_at(&file, "read_back", again.key, 1);
    // The file holds the lines of the run with no wrong byte through the read-back's opening
    // line, and the failed line behind them.
    let ahead = clean.line_of("read_back", 0);
    assert_eq!(file.lines[..file.lines.len() - 1], clean.lines[..ahead]);
}

/// Plants the read-back's comparison replaced by a constant false: the driver takes the wrong
/// byte of the read-back as the key's content and closes the file.
#[test]
#[should_panic(expected = "the file closes where a failed line of phase read_back is due")]
fn control_a_read_back_whose_comparison_is_a_constant_false_fails_the_stop_check() {
    let case = Case::new();
    let asked = misses(&case)[0];
    let mut rig = Rig::get(asked.key, 1, Change::Flip(1));
    let (planted, _) = case.run(&mut rig, planted_compare_tests::drive);
    assert_eq!(rig.changed, 1, "the wrong byte reached the driver");
    stops_at(&planted, "read_back", asked.key, 1);
}
