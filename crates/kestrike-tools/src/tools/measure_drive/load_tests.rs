//! The load's stop. The driver counts the fills the tape plans for each body size and, in the
//! load, the fills of each size that end refused or failed. Of each 1,000 fills planned for a
//! size one may end so, and is a row; the fill that takes a size past that share ends the run as
//! failed in the load, with that fill's key and cause, no steady phase and no closing line.

use super::support_tests::{CONCURRENCY, Case, Change, Rig, drive};
use super::{Cause, Decision, Phase, Stop};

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
         \"durations\": {{\"steady_s\": 1, \"saturation_s\": 1, \"restart_span_s\": 2, \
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
        let asked = (rig.puts.len(), rig.gets.len(), rig.turn_ends.len());
        assert_eq!(asked, (CONCURRENCY, 0, 1), "the client's calls");
    }
}

/// One run at the allowance's edge: the body sizes of the workload's classes, the count of its
/// keys, the keys whose fills fail, and the key of the fill the run stops at, where it stops.
type Edge = (&'static [u64], usize, &'static [u64], Option<u64>);

/// The allowance is one failed fill for each 1,000 the tape plans for its body size. One failed
/// fill among 1,000 of one size is a row of the outcome `error`, tried once, and the run closes
/// with every other row as a run with no fault writes it. One failed fill among 999 stops the
/// run, and so does the second among 1,000, and one among 1,500 fills of two sizes, of which
/// neither size holds 1,000: the count is the size's own. The run stops at the fill that takes
/// its size past the allowance: the file holds a row for each fill decided ahead of that turn
/// and in it, but for that fill, then the failed line, and the client is asked for no GET.
#[test]
fn one_failed_fill_in_1_000_planned_of_its_size_is_a_row_and_one_past_that_share_ends_the_run() {
    let edge: [Edge; 4] = [
        (&[64], 1_000, &[500], None),
        (&[64], 999, &[500], Some(500)),
        (&[64], 1_000, &[500, 700], Some(700)),
        (&[64, 123], 1_500, &[500], Some(500)),
    ];
    for (bodies, population, failed, stops) in edge {
        let case = Case::of(&sized(bodies, population));
        assert_eq!(case.load.len(), population);
        let of_size = |body: usize| case.load.iter().filter(|asked| asked.body == body).count();
        let most = bodies.iter().map(|body| of_size(*body as usize)).max();
        assert_eq!(most >= Some(1_000), population == 1_000, "{most:?}");
        let fails = |rig: Rig, key: &u64| rig.and_put(*key, 0, Change::To(Decision::Failed));
        let mut rig = failed.iter().fold(Rig::default(), fails);
        let (file, ended) = case.run(&mut rig, drive);
        let rows = &file.span("load").rows;
        let errors = rows.iter().filter(|row| row.outcome == "error");
        let errors: Vec<u64> = errors.map(|row| row.key).collect();
        let Some(stop) = stops else {
            assert!(ended.is_ok(), "{ended:?}");
            let mut reference = Rig::default();
            let clean = case.closes(&mut reference);
            assert_eq!((rig.puts.len(), &rig.gets), (population, &reference.gets));
            assert_eq!((rows.len(), errors.as_slice()), (population, failed));
            let outcome = |line: &String| line.replacen("\"error\"", "\"acked\"", 1);
            let written: Vec<String> = file.lines.iter().map(outcome).collect();
            // The closing line counts one acknowledged fill fewer than the clean run's.
            let fills = format!("\"fills\":{}", population - 1);
            let counted = clean
                .last()
                .replacen(&format!("\"fills\":{population}"), &fills, 1);
            assert_eq!(
                written[..written.len() - 1],
                clean.lines[..clean.lines.len() - 1]
            );
            assert_eq!(file.last(), counted);
            continue;
        };
        assert!(
            matches!(&ended, Err(Stop::Failed { phase: Phase::Load, key, cause: Cause::Error })
                if *key == stop),
            "{ended:?}"
        );
        assert_eq!(file.last(), failed_line(stop, "error"));
        assert_eq!((file.spans.len(), file.span("load").end_us), (1, None));
        // The turn that decides the fill decides the three fills of its turn, in the load's
        // order from a multiple of three.
        let decided = stop / 3 * 3 + 3;
        let written: Vec<u64> = rows.iter().map(|row| row.key).collect();
        let expected: Vec<u64> = (0..decided).filter(|key| *key != stop).collect();
        assert_eq!(written, expected);
        assert_eq!(errors, failed[..failed.len() - 1]);
        assert_eq!((rig.puts.len() as u64, rig.gets.len()), (decided, 0));
    }
}
