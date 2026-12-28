//! Every acknowledged steady fill is read back once behind the steady phase and
//! compared as a hit, and the closing line's `read_back` is their count. A read-back whose bytes
//! differ, that misses, is refused or fails ends the run with a failed line of the phase
//! `read_back`, and a read-back the client answers `busy` is offered again in its place. The
//! control runs the driver compiled beside a comparison that is a constant false
//! and shows the check fire.

use super::support_tests::{
    Asked, CONCURRENCY, Call, Case, Change, File, POPULATION, Rig, content, differences, drive,
    stops_at,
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
        let differ = differences(&asked).map(|(change, offset)| {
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
        for (change, cause, why) in differ.into_iter().chain(unread) {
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
