//! The load's stop. The driver counts the fills the tape plans for each body size and, in the
//! load, the fills of each size that end refused or failed. Of each 1,000 fills planned for a
//! size one may end so, and is a row; the fill that takes a size past that share ends the run as
//! failed in the load, with that fill's key and cause, no steady phase and no closing line. The
//! line of the load's progress states the load's counts over every size.

use super::support_tests::{CONCURRENCY, Case, Change, Rig, drive};
use super::{Cause, Decision, Phase, Stop, driver};

/// A workload of `population` keys over classes of the body sizes `bodies`, drawn with one
/// weight, with three requests in flight, 30 steady requests that all hit and one second of
/// saturation.
fn sized(bodies: &[u64], population: usize) -> String {
    let list = |values: Vec<u64>| format!("{values:?}");
    let (objects, largest) = (list(bodies.to_vec()), bodies.iter().max().expect("a class"));
    let (metadata, weights) = (list(vec![48; bodies.len()]), list(vec![1; bodies.len()]));
    format!(
        "{{\n \"kind\": \"io2-served\",\n \"inputs\": [],\n \"sizes\": {{\"object_bytes\": \
         {objects}, \"metadata_bytes\": {metadata}, \"weights\": {weights}, \
         \"large_object_bytes\": {largest}, \"volume_gib\": 1, \"population_objects\": \
         {population}, \"keys\": \"uniform\"}},\n \"rates\": {{\"concurrency\": 3, \
         \"requests_per_second\": 30, \"miss_share\": 0, \"raw_flush\": false}},\n \
         \"durations\": {{\"steady_s\": 1, \"saturation_s\": 1, \"restart_span_s\": 1, \
         \"refill_cap_s\": 1}},\n \"seeds\": [1, 2]\n}}\n"
    )
}

/// The failed line of a run that stopped in the load at the fill of `key`.
fn failed_line(key: u64, why: &str) -> String {
    format!("{{\"failed\":{{\"phase\":\"load\",\"key\":{key},\"why\":\"{why}\",\"offset\":null}}}}")
}

/// A load whose every fill fails, or is refused, ends the run in the load. The first turn
/// decides the load's first three fills, each of a size the tape plans fewer than 1,000 fills
/// for, so each takes its size past the allowance: the run stops with the first, by its key and
/// its cause, and none of the three is a row. The file holds the header, the load's opening
/// line and the failed line, so neither the load's closing line nor a later phase, and the
/// driver offers nothing and takes no turn behind that one.
#[test]
fn a_load_whose_fills_all_fail_or_are_all_refused_ends_the_run_as_failed_in_the_load() {
    let case = Case::new();
    let first = case.load[0].key;
    for (decision, cause, why) in [
        (Decision::Failed, Cause::Error, "error"),
        (Decision::Refused, Cause::Refused, "refused"),
    ] {
        let fails = |rig: Rig, key: u64| rig.and_put(key, 0, Change::To(decision.clone()));
        let keys = case.load.iter().map(|asked| asked.key);
        let mut rig = keys.fold(Rig::default(), fails);
        let (file, ended) = case.run(&mut rig, drive);
        let stop = ended.expect_err("the run stops");
        assert!(
            matches!(&stop, Stop::Failed { phase: Phase::Load, key, cause: found }
                if (*key, *found) == (first, cause)),
            "{stop:?}"
        );
        let line = format!("the run stopped in load at the fill of key {first}: {why}");
        assert_eq!(stop.to_string(), line);
        assert_eq!(file.lines.len(), 3, "{:#?}", file.lines);
        assert_eq!(file.last(), failed_line(first, why));
        let load = file.span("load");
        assert_eq!(
            (file.spans.len(), load.end_us, load.rows.len()),
            (1, None, 0)
        );
        let asked = (rig.puts.len(), rig.gets().len(), rig.turn_ends().len());
        assert_eq!(asked, (CONCURRENCY, 0, 1), "the client's calls");
    }
}

/// One run at the allowance's edge.
struct Edge {
    /// The body sizes of the workload's classes and the count of its keys.
    bodies: &'static [u64],
    population: usize,
    /// The fills that fail, each as a class and its place among the load's fills of that class.
    failed: &'static [(usize, usize)],
    /// Whether the run stops, at the last of them in the load's order.
    stops: bool,
}

/// The allowance is one failed fill for each 1,000 the tape plans for its body size, and both
/// counts are the size's own. One failed fill among 1,000 of one size is a row of the outcome
/// `error`, tried once, and the run closes with every other line as a run with no fault writes
/// it; so do two among 2,000 of one size, and one of each of two sizes that hold 1,000 fills
/// or more each. One failed fill among 999 stops the run, and so do the second among 1,000 and
/// one among 1,500 fills of two sizes, of which neither holds 1,000. A run stops at the fill
/// that takes its size past the allowance: the file holds a row for each fill decided ahead of
/// that turn and in it, but for that fill, then the failed line, and the client is asked for
/// no GET.
#[test]
fn one_failed_fill_in_1_000_planned_of_its_size_is_a_row_and_one_past_that_share_ends_the_run() {
    let edge = |bodies, population, failed, stops| Edge {
        bodies,
        population,
        failed,
        stops,
    };
    let edges = [
        edge(&[64], 1_000, &[(0, 500)], false),
        edge(&[64], 999, &[(0, 500)], true),
        edge(&[64], 1_000, &[(0, 500), (0, 700)], true),
        edge(&[64], 2_000, &[(0, 500), (0, 700)], false),
        edge(&[64, 123], 1_500, &[(0, 250)], true),
        edge(&[64, 123], 2_400, &[(0, 250), (1, 250)], false),
    ];
    for (at, edge) in edges.into_iter().enumerate() {
        let case = Case::of(&sized(edge.bodies, edge.population));
        assert_eq!(case.load.len(), edge.population);
        // The keys of a class's fills in the load's order, and the keys that fail.
        let bodies = edge.bodies;
        let of_class = |class: usize| {
            let fills = case.load.iter();
            let fills = fills.filter(|asked| asked.body as u64 == bodies[class]);
            fills.map(|asked| asked.key).collect::<Vec<u64>>()
        };
        let failed = edge.failed.iter();
        let mut failed: Vec<u64> = failed.map(|(class, nth)| of_class(*class)[*nth]).collect();
        failed.sort_unstable();
        // The table's end by hand, on the counts the tape drew: a class stops the run where its
        // failed fills, times 1,000, pass its planned ones.
        let passed = |class: usize| {
            let fails = edge.failed.iter().filter(|(of, _)| *of == class).count();
            fails * 1_000 > of_class(class).len()
        };
        let by_hand = (0..edge.bodies.len()).any(passed);
        assert_eq!(by_hand, edge.stops, "edge {at}: the tape's draw");
        let fails = |rig: Rig, key: &u64| rig.and_put(*key, 0, Change::To(Decision::Failed));
        let mut rig = failed.iter().fold(Rig::default(), fails);
        let (file, ended) = case.run(&mut rig, drive);
        let rows = &file.span("load").rows;
        let errors = rows.iter().filter(|row| row.outcome == "error");
        let errors: Vec<u64> = errors.map(|row| row.key).collect();
        if !edge.stops {
            assert!(ended.is_ok(), "edge {at}: {ended:?}");
            let mut reference = Rig::default();
            let clean = case.closes(&mut reference);
            let asked = (rig.puts.len(), rig.gets());
            assert_eq!(asked, (edge.population, reference.gets()), "edge {at}");
            assert_eq!((rows.len(), &errors), (edge.population, &failed));
            let outcome = |line: &String| line.replacen("\"error\"", "\"acked\"", 1);
            let written: Vec<String> = file.lines.iter().map(outcome).collect();
            let (last, lines) = written.split_last().expect("a last line");
            assert_eq!(lines, &clean.lines[..clean.lines.len() - 1], "edge {at}");
            // The closing line counts the fills the client acknowledged.
            let all = format!("\"fills\":{}", edge.population);
            let acked = format!("\"fills\":{}", edge.population - failed.len());
            assert_eq!(*last, clean.last().replacen(&all, &acked, 1), "edge {at}");
            continue;
        }
        let stop = *failed.last().expect("a failed fill");
        assert!(
            matches!(&ended, Err(Stop::Failed { phase: Phase::Load, key, cause: Cause::Error })
                if *key == stop),
            "edge {at}: {ended:?}"
        );
        assert_eq!(file.last(), failed_line(stop, "error"));
        assert_eq!((file.spans.len(), file.span("load").end_us), (1, None));
        // The turn that decides the fill decides the three fills of its turn, in the load's
        // order from a multiple of three.
        let decided = stop / 3 * 3 + 3;
        let written: Vec<u64> = rows.iter().map(|row| row.key).collect();
        let expected: Vec<u64> = (0..decided).filter(|key| *key != stop).collect();
        assert_eq!(written, expected, "edge {at}");
        assert_eq!(errors, failed[..failed.len() - 1], "edge {at}");
        assert_eq!((rig.puts.len() as u64, rig.gets().len()), (decided, 0));
    }
}

/// The line of the load's progress is due behind each 65,536 fills that have ended, and states
/// that count, the fills the tape plans and the fills that ended refused or failed, each over
/// every size. A load of 70,000 fills of two sizes, of which the first fill of each size fails,
/// gives one line, behind its 65,536th fill, that counts both failures and both sizes' planned
/// fills. A line of the ended fill's own size alone states fewer of either.
#[test]
fn the_load_s_progress_line_counts_the_fills_of_every_size_behind_each_65_536_that_ended() {
    let case = Case::of(&sized(&[64, 123], 70_000));
    let fills = case.tape.load();
    let mut load = driver::Load::planned(fills);
    let (mut failed, mut lines) = (Vec::new(), Vec::new());
    for (ended, request) in (1..).zip(fills) {
        let first = !failed.contains(&request.body());
        let cause = first.then_some(Cause::Error);
        failed.extend(first.then_some(request.body()));
        let passed = load.ended(request.body(), cause);
        assert_eq!(
            passed, None,
            "each failure stands inside its size's allowance"
        );
        lines.extend(load.progress().map(|line| (ended, line)));
    }
    assert_eq!(failed.len(), 2, "the load holds fills of two sizes");
    let line = "load: 65536 of 70000 fills ended, 2 refused or failed\n".to_owned();
    assert_eq!(lines, [(65_536, line)]);
}
