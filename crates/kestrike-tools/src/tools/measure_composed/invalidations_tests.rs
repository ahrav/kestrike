use std::path::Path;

use super::super::command::held;
use super::super::third::{ACKED, Composed, Phase, REFUSED, Row};
use super::{Found, beside, covered, found, line, unroomed, unshared as zeroed};
use crate::measure::samples::{PhaseName, Samples};
use crate::measure::sha256;

const FIXTURES: &str =
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures";
const ZEROS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn golden(name: &str) -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = top.join(FIXTURES).join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn changed(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

fn sealed(composed: &str, samples: &str) -> String {
    format!(
        "{composed}{{\"composed_sha256\":\"{}\",\"samples_sha256\":\"{}\"}}\n",
        sha256::hex(composed.as_bytes()),
        sha256::hex(samples.as_bytes())
    )
}

fn steady(rows: Vec<Row>) -> Phase {
    Phase {
        name: PhaseName::Steady,
        open: 0,
        rows,
        issued: [0; 4],
        ended: [[0; 6]; 4],
        history: 0,
        held: 0,
        absent: 0,
        evicted: 0,
        writes_failed: 0,
        restarted: 0,
        refused: 0,
        causes: Vec::new(),
        revoked: 0,
        maintain_us: 0,
        elapsed_us: Some(0),
    }
}

fn mutation(replace: bool, [intended_us, start_us, end_us]: [u64; 3], outcome: usize) -> Row {
    Row {
        line: 0,
        intended_us,
        start_us,
        end_us,
        replace,
        key: 0,
        bytes: 4096,
        outcome,
    }
}

/// Only acknowledged invalidations contribute latency samples (`end_us - intended_us`). Their rows descend by latency; ascending nearest ranks 20, 36 and 40 yield p50, p90 and p99 of 20.020, 36.036 and 40.040 ms. The rate uses the full phase duration: 40 acknowledgments in 3.2 seconds yield 12.5 per second.
#[test]
fn forty_invalidations_give_the_rate_over_the_phase_s_span_and_each_percentile_at_its_nearest_rank()
{
    let acked = (0..40u64).map(|k| {
        let (end_us, took) = (10_000_000 + 25_000 * k, (40 - k) * 1_001);
        mutation(false, [end_us - took, end_us - took + 1, end_us], ACKED)
    });
    let others = [
        mutation(false, [10_000_000, 10_000_001, 10_900_000], REFUSED),
        mutation(false, [10_000_000, 10_000_001, 10_950_000], 4),
        mutation(true, [10_100_000, 10_100_001, 10_900_000], ACKED),
    ];
    let mut phase = steady(acked.chain(others).collect());
    phase.issued[2] = 43;
    phase.ended[2][ACKED] = 40;
    phase.ended[2][REFUSED] = 2;
    phase.ended[2][4] = 1;
    (phase.held, phase.absent, phase.evicted) = (37, 2, 17);
    phase.elapsed_us = Some(3_200_000);
    phase.causes = vec![
        ("invalidate".to_owned(), 2),
        ("reserve RetiredPressure".to_owned(), 5),
    ];
    assert_eq!(
        line(&phase),
        "INVALIDATIONS {\"phase\": \"steady\", \"issued\": 43, \"acked\": 40, \"refused\": 2, \"error\": 1, \"held\": 37, \"absent\": 2, \"acked_a_second\": 12.500000, \"p50_ms\": 20.020, \"p90_ms\": 36.036, \"p99_ms\": 40.040, \"longest_ms\": 40.040, \"refusals\": {\"invalidate\": 2, \"reserve RetiredPressure\": 5}, \"history\": 0, \"evicted\": 17}\n",
        "the acknowledgments span 975,000 microseconds from the first to the last, which would read 41.025641 a second"
    );
    let one = steady(vec![mutation(false, [5, 6, 2_505], ACKED)]);
    let none = steady(Vec::new());
    let times = "\"p50_ms\": 2.500, \"p90_ms\": 2.500, \"p99_ms\": 2.500, \"longest_ms\": 2.500";
    assert!(line(&one).contains(times), "{}", line(&one));
    let nulls = "\"acked_a_second\": null, \"p50_ms\": null, \"p90_ms\": null, \"p99_ms\": null, \"longest_ms\": null";
    assert!(line(&none).contains(nulls), "{}", line(&none));
}

fn phase_line(name: &str, rows: usize) -> String {
    let outcomes = "{\"hit\":0,\"miss\":0,\"acked\":0,\"refused\":0,\"error\":0,\"mismatched\":0}";
    format!(
        "{{\"phase\":\"{name}\",\"open\":0,\"rows\":{rows},\"issued\":{{\"get\":0,\"fill\":0,\"invalidate\":0,\"replace\":0}},\"ended\":{{\"get\":{outcomes},\"fill\":{outcomes},\"invalidate\":{outcomes},\"replace\":{outcomes}}},\"refused\":{{}},\"history\":0,\"held\":0,\"absent\":0,\"restarted\":0,\"evicted\":0,\"writes_failed\":0,\"maintained\":{{}},\"elapsed_us\":0}}\n"
    )
}

/// For zero-based `i`, `steady[i]` and `restart[i]` appear on samples lines `5 + i` and `9 + steady.len() + i`, respectively. `mutations[i]` appears on composed line `3 + i`.
fn made(steady: &[&str], mutations: &[&str], restart: &[&str]) -> (Samples, Composed) {
    let lines = |rows: &[&str]| {
        rows.iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>()
    };
    let samples = format!(
        "{{\"form\":1,\"kind\":\"made\",\"seed\":1,\"workload_sha256\":\"{ZEROS}\",\"run\":\"made-run\"}}\n{{\"phase\":\"load\",\"begin_us\":0}}\n{{\"phase\":\"load\",\"end_us\":900}}\n{{\"phase\":\"steady\",\"begin_us\":1000}}\n{}{{\"phase\":\"steady\",\"end_us\":9000}}\n{{\"phase\":\"saturation\",\"begin_us\":9000}}\n{{\"phase\":\"saturation\",\"end_us\":9000}}\n{{\"phase\":\"restart\",\"begin_us\":10000,\"command_us\":10000}}\n{}{{\"phase\":\"restart\",\"end_us\":20000}}\n",
        lines(steady),
        lines(restart)
    );
    let composed = format!(
        "{{\"form\":1,\"run\":\"made-run\",\"kind\":\"made\",\"seed\":1,\"workload_sha256\":\"{ZEROS}\",\"retired_units\":1,\"reserve_units\":1,\"low_units\":1,\"attach_budget_bytes\":268435456}}\n{}{}{}",
        phase_line("load", 0),
        lines(mutations),
        phase_line("steady", mutations.len())
    );
    let sampled = Samples::read(samples.as_bytes()).unwrap_or_else(|refused| panic!("{refused}"));
    let third = Composed::read(sealed(&composed, &samples).as_bytes());
    (sampled, third.unwrap_or_else(|refused| panic!("{refused}")))
}

fn covers(steady: &[&str], mutations: &[&str], restart: &[&str]) -> Option<String> {
    let (sampled, third) = made(steady, mutations, restart);
    covered(&sampled, &third)
}

fn first(count: u64, get: (usize, u64, u64), invalidation: (usize, u64)) -> Option<String> {
    let (line, key, start_us) = get;
    let (of, end_us) = invalidation;
    Some(format!(
        "{count} of the gets that ended hit started behind an acknowledged invalidation of their key, with no acknowledged fill or replace of the key started from the invalidation's start to the get's end; the first is line {line} of the samples file, a get of key {key} that started at {start_us}, behind the acknowledgment at {end_us} of the invalidation of line {of} of the composed file"
    ))
}

const INVALIDATED: &str = "[1800,1900,2000,\"invalidate\",1,4096,\"acked\"]";

#[test]
fn a_hit_that_starts_a_microsecond_behind_the_acknowledgment_is_covered_and_one_at_or_ahead_of_it_is_not()
 {
    let behind = "[2001,2001,2100,\"get\",1,4096,\"hit\"]";
    assert_eq!(
        covers(&[behind], &[INVALIDATED], &[]),
        first(1, (5, 1, 2001), (3, 2000))
    );
    let ahead = "[1999,1999,2100,\"get\",1,4096,\"hit\"]";
    assert_eq!(
        covers(&[ahead], &[INVALIDATED], &[]),
        None,
        "the get started at 1999, ahead of the acknowledgment at 2000, and ended behind it"
    );
    let at = "[2000,2000,2100,\"get\",1,4096,\"hit\"]";
    assert_eq!(
        covers(&[at], &[INVALIDATED], &[]),
        None,
        "a get that started in the acknowledgment's microsecond is not counted"
    );
    let miss = "[2001,2001,2100,\"get\",1,4096,\"miss\"]";
    assert_eq!(covers(&[miss], &[INVALIDATED], &[]), None);
    let other = "[2001,2001,2100,\"get\",2,4096,\"hit\"]";
    assert_eq!(covers(&[other], &[INVALIDATED], &[]), None, "key 2");
    let refused = INVALIDATED.replace("acked", "refused");
    assert_eq!(covers(&[behind], &[&refused], &[]), None);
    let three = [ahead, behind, at, behind];
    assert_eq!(
        covers(&three, &[INVALIDATED], &[]),
        first(2, (6, 1, 2001), (3, 2000)),
        "rows 2 and 4 of steady"
    );
}

#[test]
fn a_hit_behind_a_write_that_started_at_or_behind_the_invalidation_is_right_and_one_behind_an_earlier_write_is_covered()
 {
    let get = "[2060,2060,2100,\"get\",1,4096,\"hit\"]";
    let covered = first(1, (5, 1, 2060), (3, 2000));
    let replace = |start_us: u64, outcome: &str| {
        let end_us = start_us + 40;
        format!("[{start_us},{start_us},{end_us},\"replace\",1,4096,\"{outcome}\"]")
    };
    let beside = |written: &str| covers(&[get], &[INVALIDATED, written], &[]);
    assert_eq!(beside(&replace(1950, "acked")), None, "a newer version");
    assert_eq!(
        beside(&replace(1900, "acked")),
        None,
        "the invalidation's start"
    );
    assert_eq!(beside(&replace(2100, "acked")), None, "the get's end");
    assert_eq!(
        beside(&replace(1899, "acked")),
        covered,
        "the replace started ahead of the invalidation, which ended its mapping"
    );
    assert_eq!(
        beside(&replace(2101, "acked")),
        covered,
        "behind the get's end"
    );
    assert_eq!(beside(&replace(1950, "refused")), covered);
    assert_eq!(beside(&replace(1950, "error")), covered);
    let of_another_key = replace(1950, "acked").replace("\"replace\",1,", "\"replace\",2,");
    assert_eq!(beside(&of_another_key), covered, "a check of the key");

    let missed = "[2001,2001,2010,\"get\",1,4096,\"miss\"]";
    let filled = "[2001,2011,2030,\"fill\",1,4096,\"acked\"]";
    assert_eq!(covers(&[missed, filled, get], &[INVALIDATED], &[]), None);
    let unfilled = filled.replace("acked", "refused");
    assert_eq!(
        covers(&[missed, &unfilled, get], &[INVALIDATED], &[]),
        first(1, (7, 1, 2060), (3, 2000))
    );
}

#[test]
fn a_hit_of_the_restart_behind_an_invalidation_of_steady_is_covered_and_the_latest_started_invalidation_is_named()
 {
    let recovered = "[10500,10500,10600,\"get\",1,4096,\"hit\"]";
    assert_eq!(
        covers(&[], &[INVALIDATED], &[recovered]),
        first(1, (9, 1, 10500), (3, 2000)),
        "the restart's first row is line 9 of a samples file with no steady row"
    );
    let refilled = "[10500,10700,10800,\"get\",1,4096,\"hit\"]";
    let missed = "[10100,10100,10200,\"get\",1,4096,\"miss\"]";
    let filled = "[10100,10300,10400,\"fill\",1,4096,\"acked\"]";
    assert_eq!(
        covers(&[], &[INVALIDATED], &[missed, filled, refilled]),
        None
    );

    let early = "[1100,1100,1200,\"invalidate\",1,4096,\"acked\"]";
    let between = "[1500,1500,1600,\"replace\",1,4096,\"acked\"]";
    let mutations = [early, between, INVALIDATED];
    let hit = |start_us: u64| {
        format!(
            "[{start_us},{start_us},{},\"get\",1,4096,\"hit\"]",
            start_us + 50
        )
    };
    let of = |start_us: u64| covers(&[&hit(start_us)], &mutations, &[]);
    assert_eq!(
        of(1300),
        first(1, (5, 1, 1300), (3, 1200)),
        "no write from 1100 to 1350"
    );
    assert_eq!(of(1700), None, "the replace started at 1500");
    assert_eq!(
        of(2001),
        first(1, (5, 1, 2001), (5, 2000)),
        "no write from 1900 to 2051"
    );
    let long = "[1050,1050,2500,\"invalidate\",1,4096,\"acked\"]";
    assert_eq!(
        covers(&[&hit(2600)], &[long, between, INVALIDATED], &[]),
        first(1, (5, 1, 2600), (5, 2000)),
        "the invalidation of line 5 started at 1900, behind the replace, and the one of line 3 at 1050"
    );
}

fn refusing(ended: [u64; 4], history: u64, causes: &[(&str, u64)]) -> Phase {
    let mut phase = steady(Vec::new());
    for (word, refused) in ended.into_iter().enumerate() {
        phase.ended[word][REFUSED] = refused;
    }
    phase.history = history;
    phase.causes = (causes.iter())
        .map(|(cause, times)| ((*cause).to_owned(), *times))
        .collect();
    phase
}

fn unroomed_as(
    refused: u64,
    journal: u64,
    causes: &str,
    [least, most]: [u64; 2],
) -> Option<String> {
    Some(format!(
        "steady refused {refused} invalidations and counts {journal} refusals for want of journal room ({causes}); a phase line counts a cause over the four words together, so at least {least} and at most {most} of those refusals are invalidations"
    ))
}

#[test]
fn an_invalidation_refused_for_want_of_journal_room_is_named_by_its_cause_and_a_refusal_by_pressure_is_not()
 {
    let journal = refusing([0, 0, 1, 0], 0, &[("journal queue", 1)]);
    assert_eq!(
        unroomed(&journal),
        unroomed_as(1, 1, "\"journal queue\": 1", [1, 1])
    );
    let pressure = refusing([0, 1, 0, 0], 0, &[("reserve RetiredPressure", 1)]);
    assert_eq!(unroomed(&pressure), None);
    let contended = refusing(
        [0, 1, 1, 0],
        0,
        &[("reserve RetiredPressure", 1), ("invalidate", 1)],
    );
    assert_eq!(unroomed(&contended), None, "no cause names the journal");
    let filled = refusing([0, 2, 0, 0], 0, &[("journal capacity", 2)]);
    assert_eq!(unroomed(&filled), None, "steady refused no invalidation");

    let two = refusing(
        [1, 0, 3, 0],
        0,
        &[
            ("journal unread", 1),
            ("read", 1),
            ("journal certificate", 2),
        ],
    );
    assert_eq!(
        unroomed(&two),
        unroomed_as(
            3,
            3,
            "\"journal unread\": 1, \"journal certificate\": 2",
            [2, 3]
        ),
        "one refused get may hold one of the three"
    );
    let either = refusing([0, 1, 1, 0], 0, &[("journal queue", 1), ("invalidate", 1)]);
    assert_eq!(
        unroomed(&either),
        unroomed_as(1, 1, "\"journal queue\": 1", [0, 1]),
        "the line does not say whether the fill or the invalidation met the queue"
    );
    let history = refusing([0, 1, 2, 1], 3, &[("journal queue", 1)]);
    assert_eq!(
        unroomed(&history),
        unroomed_as(2, 4, "history: 3, \"journal queue\": 1", [2, 2])
    );
}

const GOLDEN_LINE: &str = "INVALIDATIONS {\"phase\": \"steady\", \"issued\": 3, \"acked\": 3, \"refused\": 0, \"error\": 0, \"held\": 3, \"absent\": 0, \"acked_a_second\": 1.633319, \"p50_ms\": 2.417, \"p90_ms\": 2.750, \"p99_ms\": 2.750, \"longest_ms\": 2.750, \"refusals\": {}, \"history\": 0, \"evicted\": 0}\n";
const UNEVICTED: &str = "steady evicted nothing";
const UNHELD: &str = "steady acknowledged no invalidation of a held key";

fn found_in(samples: &str, composed: &str) -> Found {
    let mut bytes = samples.as_bytes().to_vec();
    let composed = sealed(composed, samples);
    let workload = golden("workload.json");
    let held = held(workload.as_bytes(), &mut bytes, composed.as_bytes());
    found(&held.unwrap_or_else(|refused| panic!("{refused}")))
}

/// For three acknowledgments, nearest rank selects the second latency for p50 (2.417 ms) and the third for both p90 and p99 (2.750 ms). The steady phase spans 1,836,750 µs, giving 1.633319 acknowledgments per second.
#[test]
fn the_golden_run_gives_its_line_and_each_shortfall_of_steady_is_named_on_its_own() {
    let (samples, composed) = (golden("samples.jsonl"), golden("composed.jsonl"));
    let Found { lines, short } = found_in(&samples, &composed);
    assert_eq!(
        (lines.as_str(), short),
        (GOLDEN_LINE, vec![UNEVICTED.to_owned()])
    );

    let evicting = changed(
        &composed,
        "\"evicted\":0,\"held\":3",
        "\"evicted\":5,\"held\":3",
    );
    let Found { lines, short } = found_in(&samples, &evicting);
    assert_eq!(
        lines,
        GOLDEN_LINE.replace("\"evicted\": 0", "\"evicted\": 5")
    );
    assert_eq!(short, Vec::<String>::new());

    let unheld = changed(
        &evicting,
        "\"evicted\":5,\"held\":3",
        "\"evicted\":5,\"held\":0",
    );
    assert_eq!(found_in(&samples, &unheld).short, [UNHELD]);
    let neither = changed(
        &composed,
        "\"evicted\":0,\"held\":3",
        "\"evicted\":0,\"held\":0",
    );
    assert_eq!(found_in(&samples, &neither).short, [UNHELD, UNEVICTED]);
}

#[test]
fn a_hit_of_an_invalidated_key_in_the_judged_files_is_named_by_its_line_beside_the_other_shortfalls()
 {
    let samples = changed(
        &golden("samples.jsonl"),
        "[9871750,9873000,9873250,\"get\",7,200000,\"miss\"]\n[9871750,9873750,9877000,\"fill\",7,200000,\"refused\"]\n",
        "[9871750,9873000,9873250,\"get\",7,200000,\"hit\"]\n",
    );
    let mut composed = golden("composed.jsonl");
    for (from, to) in [
        (
            "\"fill\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":2}",
            "\"fill\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":1}",
        ),
        (
            "\"hit\":8,\"mismatched\":0,\"miss\":2,",
            "\"hit\":9,\"mismatched\":0,\"miss\":1,",
        ),
        ("\"held\":0,\"history\":9", "\"held\":0,\"history\":8"),
        (
            "\"issued\":{\"fill\":2,\"get\":10,\"invalidate\":3,\"replace\":5}",
            "\"issued\":{\"fill\":1,\"get\":10,\"invalidate\":3,\"replace\":5}",
        ),
    ] {
        composed = changed(&composed, from, to);
    }
    let Found { lines, short } = found_in(&samples, &composed);
    assert_eq!(lines, GOLDEN_LINE);
    let covered = first(1, (243, 7, 9_873_000), (17, 9_374_500));
    assert_eq!(
        short,
        [covered.unwrap(), UNEVICTED.to_owned()],
        "the restart's get of key 7, line 243 of the samples file, reads hit behind the restart's invalidation of the key, line 17 of the composed file"
    );
}

const SHARED: &str = "\"invalidate_share\": 0.25";
const BESIDE_LINE: &str = "BESIDE {\"phase\": \"steady\", \"run\": \"made-run-1\", \"beside_run\": \"made-run-2\", \"hit_bytes_a_second\": 111118, \"beside_hit_bytes_a_second\": 219976, \"hit_ratio\": 0.505136, \"fill_bytes_a_second\": 113348, \"beside_fill_bytes_a_second\": 4459, \"fill_ratio\": 25.417521}\n";

fn unshared(workload: &str, zero: &str) -> String {
    let share = format!("\"invalidate_share\": {zero}");
    sha256::hex(changed(workload, SHARED, &share).as_bytes())
}

fn run_beside(workload: &str) -> String {
    let own = sha256::hex(golden("workload.json").as_bytes());
    let mut samples = changed(&golden("samples.jsonl"), &own, &unshared(workload, "0"));
    for (from, to) in [
        ("\"run\":\"made-run-1\"", "\"run\":\"made-run-2\""),
        (
            "[6690166,6691000,6691250,\"get\",5,200000,\"miss\"]\n[6690166,6691750,6695000,\"fill\",5,200000,\"acked\"]\n",
            "[6690166,6691000,6695000,\"get\",5,200000,\"hit\"]\n",
        ),
        (
            "{\"phase\":\"steady\",\"end_us\":6860250}",
            "{\"phase\":\"steady\",\"end_us\":6860500}",
        ),
    ] {
        samples = changed(&samples, from, to);
    }
    samples
}

fn beside_of(other: &str) -> Result<String, String> {
    let (workload, samples) = (golden("workload.json"), golden("samples.jsonl"));
    let composed = sealed(&golden("composed.jsonl"), &samples);
    let mut bytes = samples.into_bytes();
    let held = held(workload.as_bytes(), &mut bytes, composed.as_bytes());
    let held = held.unwrap_or_else(|refused| panic!("{refused}"));
    beside(&held, workload.as_bytes(), &mut other.as_bytes().to_vec())
}

fn refused_beside(other: &str) -> String {
    let refused = beside_of(other).expect_err("the pair is refused");
    let said = refused.strip_prefix("the samples file beside: ");
    said.unwrap_or_else(|| panic!("{refused}")).to_owned()
}

const OTHER_SHAPE: &str = "its workload_sha256 is not the SHA-256 of this workload file with invalidate_share at 0: it is a run of another shape, or of another share than 0";

#[test]
fn two_runs_of_one_seed_that_differ_in_the_share_alone_give_both_rates_and_their_ratio() {
    let workload = golden("workload.json");
    let other = run_beside(&workload);
    assert_eq!(
        beside_of(&other).as_deref(),
        Ok(BESIDE_LINE),
        "steady's hits hold 204,096 bytes over 1,836,750 microseconds beside 404,096 over 1,837,000, and its acknowledged fills 208,192 beside 8,192"
    );
    let named = unshared(&workload, "0");
    for zeros in 1..=9 {
        let zero = format!("0.{}", "0".repeat(zeros));
        let spelled = changed(&other, &named, &unshared(&workload, &zero));
        assert_eq!(beside_of(&spelled).as_deref(), Ok(BESIDE_LINE), "{zero}");
    }
    let ten = changed(&other, &named, &unshared(&workload, "0.0000000000"));
    assert_eq!(refused_beside(&ten), OTHER_SHAPE);
}

#[test]
fn a_run_beside_of_another_seed_shape_or_share_is_refused_by_its_name() {
    let workload = golden("workload.json");
    let other = run_beside(&workload);
    let seed = changed(&other, "\"seed\":34", "\"seed\":35");
    assert_eq!(
        refused_beside(&seed),
        "it names seed 35, and this run seed 34"
    );
    let longer = changed(&workload, "\"steady_s\": 2", "\"steady_s\": 3");
    let named = unshared(&workload, "0");
    let shape = changed(&other, &named, &unshared(&longer, "0"));
    assert_eq!(refused_beside(&shape), OTHER_SHAPE);
    assert_eq!(
        refused_beside(&golden("samples.jsonl")),
        OTHER_SHAPE,
        "this run's own samples name the share 0.25"
    );
    let kind = changed(&other, "\"kind\":\"made-composed\"", "\"kind\":\"made\"");
    assert_eq!(refused_beside(&kind), "the samples file names another kind");
    let cut = &other[..other.find("{\"phase\":\"saturation\"").unwrap()];
    assert_eq!(
        refused_beside(cut),
        "the samples file lacks the phase saturation"
    );
    let mismatched = changed(
        &other,
        "[6690166,6691000,6695000,\"get\",5,200000,\"hit\"]",
        "[6690166,6691000,6695000,\"get\",5,200000,\"mismatched\"]",
    );
    assert!(
        refused_beside(&mismatched).starts_with("1 of the gets of phase steady ended mismatched"),
        "{}",
        refused_beside(&mismatched)
    );
    assert_eq!(
        refused_beside(&other[..other.len() - 1]),
        "line 259: ends with no line feed",
        "the file beside holds one row fewer than the 260 lines of this run's"
    );
}

#[test]
fn a_workload_whose_own_share_is_zero_takes_no_run_beside_it() {
    let (workload, samples) = (golden("workload.json"), golden("samples.jsonl"));
    let composed = sealed(&golden("composed.jsonl"), &samples);
    let mut bytes = samples.into_bytes();
    let held = held(workload.as_bytes(), &mut bytes, composed.as_bytes());
    let mut held = held.unwrap_or_else(|refused| panic!("{refused}"));
    held.member.invalidate_share = (0, 1);
    let mut other = run_beside(&workload).into_bytes();
    assert_eq!(
        beside(&held, workload.as_bytes(), &mut other).unwrap_err(),
        "the workload's invalidate_share is 0, so no run of it stands beside this one with the share alone at 0"
    );
}

#[test]
fn a_rate_of_a_span_of_no_time_and_a_ratio_over_it_or_over_no_bytes_read_null() {
    let workload = golden("workload.json");
    let named = unshared(&workload, "0");
    let tiny = |steady: &str, end_us: u64| {
        format!(
            "{{\"form\":1,\"kind\":\"made-composed\",\"seed\":34,\"workload_sha256\":\"{named}\",\"run\":\"made-run-3\"}}\n{{\"phase\":\"load\",\"begin_us\":10}}\n{{\"phase\":\"load\",\"end_us\":10}}\n{{\"phase\":\"steady\",\"begin_us\":20}}\n{steady}{{\"phase\":\"steady\",\"end_us\":{end_us}}}\n{{\"phase\":\"saturation\",\"begin_us\":30}}\n{{\"phase\":\"saturation\",\"end_us\":30}}\n{{\"phase\":\"restart\",\"begin_us\":40,\"command_us\":40}}\n{{\"phase\":\"restart\",\"end_us\":40}}\n{{\"phase\":\"refill\",\"begin_us\":50,\"command_us\":50}}\n{{\"phase\":\"refill\",\"end_us\":50}}\n"
        )
    };
    let own = "\"hit_bytes_a_second\": 111118, \"beside_hit_bytes_a_second\": ";
    let fills = "\"fill_bytes_a_second\": 113348, \"beside_fill_bytes_a_second\": ";
    let line = |hits: &str, ratio: &str, filled: &str| {
        format!(
            "BESIDE {{\"phase\": \"steady\", \"run\": \"made-run-1\", \"beside_run\": \"made-run-3\", {own}{hits}, \"hit_ratio\": {ratio}, {fills}{filled}, \"fill_ratio\": null}}\n"
        )
    };
    let instant = tiny("[20,20,20,\"get\",0,4096,\"hit\"]\n", 20);
    assert_eq!(
        beside_of(&instant),
        Ok(line("null", "null", "null")),
        "the phase beside holds a hit of 4,096 bytes and spans no time"
    );
    let hitless = tiny("[20,20,25,\"get\",0,4096,\"miss\"]\n", 30);
    assert_eq!(
        beside_of(&hitless),
        Ok(line("0", "null", "0")),
        "the phase beside spans 10 microseconds and holds no hit and no fill"
    );
    let one = tiny("[20,20,25,\"get\",0,4096,\"hit\"]\n", 30);
    assert_eq!(
        beside_of(&one),
        Ok(line("409600000", "0.000271", "0")),
        "204,096 bytes over 1,836,750 microseconds beside 4,096 over 10: 111,118.007 over 409,600,000"
    );
}

#[test]
fn the_share_s_token_of_the_full_volume_file_is_found_and_written_as_zero_in_ten_forms() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = top.join("verification/measurement/targets/workload-ebs-full.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{error}"));
    let member = super::super::member::split(text.as_bytes()).unwrap().member;
    assert_eq!(member.invalidate_share, (1, 100));
    let digests = zeroed(&member, text.as_bytes()).unwrap();
    let spelled = |zero: &str| {
        let share = format!("\"invalidate_share\": {zero}");
        sha256::hex(changed(&text, "\"invalidate_share\": 0.01", &share).as_bytes())
    };
    let zeros = ["0", "0.0", "0.00", "0.000", "0.0000", "0.00000", "0.000000"];
    let longer = ["0.0000000", "0.00000000", "0.000000000"];
    let forms: Vec<String> = (zeros.iter().chain(&longer))
        .map(|zero| spelled(zero))
        .collect();
    assert_eq!(digests, forms);
    assert!(!digests.contains(&sha256::hex(text.as_bytes())));
}
