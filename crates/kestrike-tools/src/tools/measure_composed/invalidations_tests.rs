use std::path::Path;

use super::super::command::{Held, held};
use super::super::record::Record;
use super::super::record::tests::recorded;
use super::super::third::{ACKED, Composed, Phase, Row};
use super::{
    Beside, Covered, Found, JUDGED_NONE, REFUSED, beside, covered, found, line, paired, served,
    unjudged, unshared as zeroed, unshown,
};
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
    let gets = Covered::default();
    let line = |phase: &Phase| line(phase, "open", &gets);
    assert_eq!(
        line(&phase),
        "INVALIDATIONS {\"phase\": \"steady\", \"issued\": 43, \"acked\": 40, \"refused\": 2, \"error\": 1, \"held\": 37, \"absent\": 2, \"acked_a_second\": 12.500000, \"p50_ms\": 20.020, \"p90_ms\": 36.036, \"p99_ms\": 40.040, \"longest_ms\": 40.040, \"refusals\": {\"invalidate\": 2, \"reserve RetiredPressure\": 5}, \"history\": 0, \"evicted\": 17, \"journal\": \"open\", \"covered\": 0, \"judged\": 0, \"served\": 0, \"unjudged\": 0, \"unjudged_share\": null}\n",
        "the acknowledgments span 975,000 microseconds from the first to the last, which would read 41.025641 a second"
    );
    let one = steady(vec![mutation(false, [5, 6, 2_505], ACKED)]);
    let none = steady(Vec::new());
    let times = "\"p50_ms\": 2.500, \"p90_ms\": 2.500, \"p99_ms\": 2.500, \"longest_ms\": 2.500";
    assert!(line(&one).contains(times), "{}", line(&one));
    let nulls = "\"acked_a_second\": null, \"p50_ms\": null, \"p90_ms\": null, \"p99_ms\": null, \"longest_ms\": null";
    assert!(line(&none).contains(nulls), "{}", line(&none));
    let gets = Covered {
        judged: 4,
        served: 1,
        unjudged: 2,
        ..Covered::default()
    };
    let shared = "\"journal\": \"closed\", \"covered\": 7, \"judged\": 4, \"served\": 1, \"unjudged\": 2, \"unjudged_share\": 0.285714}\n";
    let stated = super::line(&none, "closed", &gets);
    assert!(stated.ends_with(shared), "{stated}");
}

fn phase_line(name: &str, rows: usize) -> String {
    let outcomes = "{\"hit\":0,\"miss\":0,\"acked\":0,\"refused\":0,\"error\":0,\"mismatched\":0}";
    format!(
        "{{\"phase\":\"{name}\",\"open\":0,\"rows\":{rows},\"issued\":{{\"get\":0,\"fill\":0,\"invalidate\":0,\"replace\":0}},\"ended\":{{\"get\":{outcomes},\"fill\":{outcomes},\"invalidate\":{outcomes},\"replace\":{outcomes}}},\"refused\":{{}},\"history\":0,\"held\":0,\"absent\":0,\"restarted\":0,\"evicted\":0,\"writes_failed\":0,\"maintained\":{{}},\"elapsed_us\":0}}\n"
    )
}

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

type Said = (Option<String>, Option<String>);

fn covers(steady: &[&str], mutations: &[&str], restart: &[&str]) -> Said {
    let (sampled, third) = made(steady, mutations, restart);
    let gets = covered(&sampled, &third);
    (served(&gets), unjudged(&gets))
}

fn counts(steady: &[&str], mutations: &[&str], restart: &[&str]) -> [u64; 5] {
    let (sampled, third) = made(steady, mutations, restart);
    let gets = covered(&sampled, &third);
    [
        gets.judged,
        gets.served,
        gets.unjudged,
        gets.stale,
        gets.uncovered,
    ]
}

fn first(
    [served, covered, stale]: [u64; 3],
    get: (usize, u64, u64),
    invalidation: (usize, u64),
) -> Option<String> {
    let (line, key, start_us) = get;
    let (of, end_us) = invalidation;
    let hits = served - stale;
    Some(format!(
        "{served} of the {covered} covered gets are served: {stale} ended mismatched, and {hits} ended hit where no acknowledged fill or replace of the key started from the invalidation's start to the get's end; the first is line {line} of the samples file, a get of key {key} that started at {start_us}, behind the acknowledgment at {end_us} of the invalidation of line {of} of the composed file"
    ))
}

fn open([unjudged, covered]: [u64; 2], line: usize) -> Option<String> {
    Some(format!(
        "{unjudged} of the {covered} covered gets are unjudged: each ended hit and started in the microsecond of the acknowledgment, and no acknowledged fill or replace of the key started from that invalidation's start to the get's end, so the files do not order the get and the acknowledgment; the first is line {line} of the samples file"
    ))
}

const INVALIDATED: &str = "[1800,1900,2000,\"invalidate\",1,4096,\"acked\"]";

#[test]
fn a_hit_a_microsecond_behind_the_acknowledgment_is_served_one_in_its_microsecond_unjudged_a_miss_judged_and_a_mismatched_get_served()
 {
    let behind = "[2001,2001,2100,\"get\",1,4096,\"hit\"]";
    assert_eq!(
        covers(&[behind], &[INVALIDATED], &[]),
        (first([1, 1, 0], (5, 1, 2001), (3, 2000)), None)
    );
    let ahead = "[1999,1999,2100,\"get\",1,4096,\"hit\"]";
    assert_eq!(
        covers(&[ahead], &[INVALIDATED], &[]),
        (None, None),
        "the get started at 1999, ahead of the acknowledgment at 2000, and ended behind it"
    );
    assert_eq!(counts(&[ahead], &[INVALIDATED], &[]), [0; 5]);
    let at = "[2000,2000,2100,\"get\",1,4096,\"hit\"]";
    assert_eq!(
        covers(&[at], &[INVALIDATED], &[]),
        (None, open([1, 1], 5)),
        "the rows do not order a get and an acknowledgment of one microsecond, and no write of the key stands between them"
    );
    let miss = "[2001,2001,2100,\"get\",1,4096,\"miss\"]";
    assert_eq!(covers(&[miss], &[INVALIDATED], &[]), (None, None));
    assert_eq!(
        counts(&[miss], &[INVALIDATED], &[]),
        [1, 0, 0, 0, 0],
        "a miss behind the acknowledgment is judged"
    );
    let tied = miss.replace("[2001,2001,", "[2000,2000,");
    assert_eq!(
        counts(&[&tied], &[INVALIDATED], &[]),
        [1, 0, 0, 0, 0],
        "a miss is right on either side of the acknowledgment"
    );
    let failed = miss.replace("miss", "error");
    assert_eq!(
        counts(&[&failed], &[INVALIDATED], &[]),
        [0; 5],
        "a get that ended error returned no object"
    );
    let stale = miss.replace("miss", "mismatched");
    assert_eq!(
        covers(&[&stale], &[INVALIDATED], &[]),
        (first([1, 1, 1], (5, 1, 2001), (3, 2000)), None),
        "the runner held the get to its key's version and it returned another"
    );
    assert_eq!(counts(&[&stale], &[INVALIDATED], &[]), [0, 1, 0, 1, 0]);
    let early = stale.replace("[2001,2001,", "[1999,1999,");
    assert_eq!(
        counts(&[&early], &[INVALIDATED], &[]),
        [0, 0, 0, 0, 1],
        "a mismatched get ahead of the acknowledgment is no covered get, and the judge refuses its run"
    );
    let other = "[2001,2001,2100,\"get\",2,4096,\"hit\"]";
    assert_eq!(covers(&[other], &[INVALIDATED], &[]), (None, None), "key 2");
    assert_eq!(counts(&[other], &[INVALIDATED], &[]), [0; 5], "key 2");
    let refused = INVALIDATED.replace("acked", "refused");
    assert_eq!(covers(&[behind], &[&refused], &[]), (None, None));
    assert_eq!(counts(&[behind], &[&refused], &[]), [0; 5]);
    let four = [ahead, behind, at, behind];
    assert_eq!(
        covers(&four, &[INVALIDATED], &[]),
        (first([2, 3, 0], (6, 1, 2001), (3, 2000)), open([1, 3], 7)),
        "rows 2 and 4 of steady are served and row 3 is unjudged"
    );
    assert_eq!(counts(&four, &[INVALIDATED], &[]), [0, 2, 1, 0, 0]);
}

#[test]
fn a_hit_beside_a_write_that_started_from_the_invalidation_s_start_to_the_get_s_end_is_judged_and_one_beside_another_write_is_served()
 {
    let get = "[2060,2060,2100,\"get\",1,4096,\"hit\"]";
    let served = (first([1, 1, 0], (5, 1, 2060), (3, 2000)), None);
    let judged = [1, 0, 0, 0, 0];
    let replace = |start_us: u64, outcome: &str| {
        let end_us = start_us + 40;
        format!("[{start_us},{start_us},{end_us},\"replace\",1,4096,\"{outcome}\"]")
    };
    let beside = |written: &str| covers(&[get], &[INVALIDATED, written], &[]);
    let counted = |written: &str| counts(&[get], &[INVALIDATED, written], &[]);
    for (start_us, why) in [
        (
            1950,
            "the runner held the hit to the replace's version, which stands apart from the one the invalidation ended",
        ),
        (1900, "the invalidation's start"),
        (
            2100,
            "a replace that starts at the get's end is in flight at it",
        ),
    ] {
        let written = replace(start_us, "acked");
        assert_eq!(beside(&written), (None, None), "{why}");
        assert_eq!(counted(&written), judged, "{why}");
    }
    assert_eq!(
        beside(&replace(1899, "acked")),
        served,
        "the replace started ahead of the invalidation, which ended its mapping"
    );
    assert_eq!(
        beside(&replace(2101, "acked")),
        served,
        "behind the get's end"
    );
    assert_eq!(beside(&replace(1950, "refused")), served);
    assert_eq!(beside(&replace(1950, "error")), served);
    let of_another_key = replace(1950, "acked").replace("\"replace\",1,", "\"replace\",2,");
    assert_eq!(beside(&of_another_key), served, "a check of the key");

    let missed = "[2001,2001,2010,\"get\",1,4096,\"miss\"]";
    let filled = "[2001,2011,2030,\"fill\",1,4096,\"acked\"]";
    assert_eq!(
        covers(&[missed, filled, get], &[INVALIDATED], &[]),
        (None, None)
    );
    assert_eq!(
        counts(&[missed, filled, get], &[INVALIDATED], &[]),
        [2, 0, 0, 0, 0],
        "the miss and the hit behind the fill that the miss started"
    );
    let spanning = "[2001,2050,2150,\"fill\",1,4096,\"acked\"]";
    assert_eq!(
        counts(&[missed, get, spanning], &[INVALIDATED], &[]),
        [2, 0, 0, 0, 0],
        "a get over a fill in flight is right at the fill's version"
    );
    let unfilled = filled.replace("acked", "refused");
    assert_eq!(
        covers(&[missed, &unfilled, get], &[INVALIDATED], &[]),
        (first([1, 2, 0], (7, 1, 2060), (3, 2000)), None)
    );
    let stale = get.replace("hit", "mismatched");
    assert_eq!(
        covers(&[missed, filled, &stale], &[INVALIDATED], &[]),
        (first([1, 2, 1], (7, 1, 2060), (3, 2000)), None),
        "a key filled, invalidated and filled again, and the first fill's object served: the runner ends the get mismatched"
    );
    assert_eq!(
        counts(&[missed, filled, &stale], &[INVALIDATED], &[]),
        [1, 1, 0, 1, 0]
    );
}

#[test]
fn a_hit_of_the_restart_behind_an_invalidation_of_steady_is_served_and_the_latest_started_invalidation_is_named()
 {
    let recovered = "[10500,10500,10600,\"get\",1,4096,\"hit\"]";
    assert_eq!(
        covers(&[], &[INVALIDATED], &[recovered]),
        (first([1, 1, 0], (9, 1, 10500), (3, 2000)), None),
        "the restart's first row is line 9 of a samples file with no steady row"
    );
    let stale = recovered.replace("hit", "mismatched");
    assert_eq!(
        covers(&[], &[INVALIDATED], &[&stale]),
        (first([1, 1, 1], (9, 1, 10500), (3, 2000)), None),
        "the first fill's object served behind the restart"
    );
    let refilled = "[10500,10700,10800,\"get\",1,4096,\"hit\"]";
    let missed = "[10100,10100,10200,\"get\",1,4096,\"miss\"]";
    let filled = "[10100,10300,10400,\"fill\",1,4096,\"acked\"]";
    let restart = [missed, filled, refilled];
    assert_eq!(covers(&[], &[INVALIDATED], &restart), (None, None));
    assert_eq!(
        counts(&[], &[INVALIDATED], &restart),
        [2, 0, 0, 0, 0],
        "the miss of the restart and the hit behind its fill"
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
    let counted = |start_us: u64| counts(&[&hit(start_us)], &mutations, &[]);
    assert_eq!(
        of(1300),
        (first([1, 1, 0], (5, 1, 1300), (3, 1200)), None),
        "no write from 1100 to 1350"
    );
    assert_eq!(of(1700), (None, None));
    assert_eq!(
        counted(1700),
        [1, 0, 0, 0, 0],
        "the replace started at 1500"
    );
    assert_eq!(
        of(2001),
        (first([1, 1, 0], (5, 1, 2001), (5, 2000)), None),
        "no write from 1900 to 2051"
    );
    assert_eq!(
        of(2000),
        (None, open([1, 1], 5)),
        "the get started in the microsecond of the acknowledgment of line 5 with no write between them; the replace explains it against the invalidation of line 3 alone"
    );
    let within = "[1950,1950,1990,\"replace\",1,4096,\"acked\"]";
    let tied = [early, between, INVALIDATED, within];
    assert_eq!(
        counts(&[&hit(2000)], &tied, &[]),
        [1, 0, 0, 0, 0],
        "a get in the acknowledgment's microsecond with a write of the key between the invalidation's start and its own end"
    );
    let long = "[1050,1050,2500,\"invalidate\",1,4096,\"acked\"]";
    assert_eq!(
        covers(&[&hit(2600)], &[long, between, INVALIDATED], &[]),
        (first([1, 1, 0], (5, 1, 2600), (5, 2000)), None),
        "the invalidation of line 5 started at 1900, behind the replace, and the one of line 3 at 1050"
    );
}

const GOLDEN_LINE: &str = "INVALIDATIONS {\"phase\": \"steady\", \"issued\": 3, \"acked\": 3, \"refused\": 0, \"error\": 0, \"held\": 3, \"absent\": 0, \"acked_a_second\": 1.633319, \"p50_ms\": 2.417, \"p90_ms\": 2.750, \"p99_ms\": 2.750, \"longest_ms\": 2.750, \"refusals\": {}, \"history\": 0, \"evicted\": 0, \"journal\": \"open\", \"covered\": 109, \"judged\": 109, \"served\": 0, \"unjudged\": 0, \"unjudged_share\": 0.000000}\n";
const GOLDEN_GETS: &str = "\"covered\": 109, \"judged\": 109, \"served\": 0, \"unjudged\": 0, \"unjudged_share\": 0.000000}";
const SERVED_GETS: &str = "\"covered\": 109, \"judged\": 108, \"served\": 1, \"unjudged\": 0, \"unjudged_share\": 0.000000}";
const UNEVICTED: &str = "steady evicted nothing";
const UNHELD: &str = "steady acknowledged no invalidation of a held key";
const CLOSED: &str = "the run's record states the journal \"closed\", and the line counts for a run whose journal stood open alone";

fn held_of(workload: &str, samples: &str, composed: &str) -> Held {
    let mut bytes = samples.as_bytes().to_vec();
    let composed = sealed(composed, samples);
    let held = held(workload.as_bytes(), &mut bytes, composed.as_bytes(), false);
    held.unwrap_or_else(|refused| panic!("{refused}"))
}

fn record_of(held: &Held, journal: &str) -> Record {
    let text = recorded(&held.third, journal);
    Record::read(text.as_bytes(), &held.third).unwrap_or_else(|refused| panic!("{refused}"))
}

fn found_in(samples: &str, composed: &str) -> Result<Found, String> {
    let held = held_of(&golden("workload.json"), samples, composed);
    found(&held, &record_of(&held, "open"))
}

fn said(samples: &str, composed: &str) -> Vec<String> {
    found_in(samples, composed).unwrap().short
}

#[test]
fn the_golden_run_gives_its_line_judges_each_covered_get_and_names_each_shortfall_of_steady_on_its_own()
 {
    let (samples, composed) = (golden("samples.jsonl"), golden("composed.jsonl"));
    let Found { lines, short } = found_in(&samples, &composed).unwrap();
    assert_eq!(
        (lines.as_str(), short),
        (GOLDEN_LINE, vec![UNEVICTED.to_owned()]),
        "each covered get of the golden run is a miss, or a hit behind the fill that its key's miss started"
    );

    let evicting = changed(
        &composed,
        "\"evicted\":0,\"held\":3",
        "\"evicted\":5,\"held\":3",
    );
    let Found { lines, short, .. } = found_in(&samples, &evicting).unwrap();
    assert_eq!(
        lines,
        GOLDEN_LINE.replace("\"evicted\": 0", "\"evicted\": 5")
    );
    assert_eq!(short, Vec::<String>::new());

    let absent = "\"absent\":0,\"elapsed_us\":1836750";
    let unheld = changed(&evicting, absent, "\"absent\":3,\"elapsed_us\":1836750");
    let unheld = changed(
        &unheld,
        "\"evicted\":5,\"held\":3",
        "\"evicted\":5,\"held\":0",
    );
    assert_eq!(said(&samples, &unheld), [UNHELD]);
    let neither = changed(
        &unheld,
        "\"evicted\":5,\"held\":0",
        "\"evicted\":0,\"held\":0",
    );
    assert_eq!(said(&samples, &neither), [UNHELD, UNEVICTED]);
}

#[test]
fn a_record_whose_journal_is_another_word_than_open_is_a_shortfall_and_the_line_states_the_word() {
    let (samples, composed) = (golden("samples.jsonl"), golden("composed.jsonl"));
    let evicting = changed(
        &composed,
        "\"evicted\":0,\"held\":3",
        "\"evicted\":5,\"held\":3",
    );
    let held = held_of(&golden("workload.json"), &samples, &evicting);
    let open = found(&held, &record_of(&held, "open")).unwrap();
    assert_eq!(open.short, Vec::<String>::new(), "the control");
    let Found { lines, short, .. } = found(&held, &record_of(&held, "closed")).unwrap();
    assert_eq!(short, [CLOSED]);
    let stated = GOLDEN_LINE.replace("\"evicted\": 0", "\"evicted\": 5");
    let stated = stated.replace("\"journal\": \"open\"", "\"journal\": \"closed\"");
    assert_eq!(lines, stated);
    let other = found(&held, &record_of(&held, "on")).unwrap();
    assert_eq!(other.short, [CLOSED.replace("\"closed\"", "\"on\"")]);
}

#[test]
fn a_phase_whose_held_and_absent_keys_sum_to_another_count_than_its_acknowledged_invalidations_is_refused()
 {
    let (samples, composed) = (golden("samples.jsonl"), golden("composed.jsonl"));
    let refusal = |composed: &str| found_in(&samples, composed).err();
    let counted = |held: u64, absent: u64, phase: &str, acked: u64| {
        Some(format!(
            "the composed file counts {held} held and {absent} absent keys in phase {phase} beside {acked} acknowledged invalidations, and a phase line states no count of an acknowledged invalidation whose lookup gave neither"
        ))
    };
    assert_eq!(refusal(&composed), None, "the control");
    let fewer = changed(
        &composed,
        "\"evicted\":0,\"held\":3",
        "\"evicted\":0,\"held\":2",
    );
    assert_eq!(
        refusal(&fewer),
        counted(2, 0, "steady", 3),
        "the judge takes the file: 2 keys are no more than 3 acknowledged invalidations"
    );
    let absent = "\"absent\":1,\"elapsed_us\":2838500";
    let unlooked = changed(&composed, absent, "\"absent\":0,\"elapsed_us\":2838500");
    assert_eq!(refusal(&unlooked), counted(0, 0, "restart", 1));
}

#[test]
fn a_refusal_that_names_the_journal_is_printed_as_written_and_names_no_shortfall() {
    let (samples, composed) = (golden("samples.jsonl"), golden("composed.jsonl"));
    let evicting = changed(
        &composed,
        "\"evicted\":0,\"held\":3",
        "\"evicted\":5,\"held\":3",
    );
    let mut held = held_of(&golden("workload.json"), &samples, &evicting);
    let steady = &mut held.third.phases[1];
    steady.ended[1][REFUSED] = 1;
    steady.ended[2][REFUSED] = 2;
    steady.ended[3][REFUSED] = 1;
    steady.history = 2;
    steady.causes = vec![
        ("journal queue".to_owned(), 1),
        ("reserve RetiredPressure".to_owned(), 1),
    ];
    let Found { lines, short, .. } = found(&held, &record_of(&held, "open")).unwrap();
    assert_eq!(
        short,
        Vec::<String>::new(),
        "steady refused a fill, two invalidations and a replace: two for its history, one for the journal's queue and one for pressure, and a phase line counts a cause over the four words together"
    );
    let stated = "\"refused\": 2, \"error\": 0, \"held\": 3, \"absent\": 0, \"acked_a_second\": 1.633319, \"p50_ms\": 2.417, \"p90_ms\": 2.750, \"p99_ms\": 2.750, \"longest_ms\": 2.750, \"refusals\": {\"journal queue\": 1, \"reserve RetiredPressure\": 1}, \"history\": 2, \"evicted\": 5,";
    assert!(lines.contains(stated), "{lines}");
}

#[test]
fn a_hit_of_an_invalidated_key_in_the_judged_files_is_served_and_named_by_its_line_beside_the_other_shortfalls()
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
    let Found { lines, short } = found_in(&samples, &composed).unwrap();
    assert_eq!(lines, GOLDEN_LINE.replace(GOLDEN_GETS, SERVED_GETS));
    let served = first([1, 109, 0], (243, 7, 9_873_000), (17, 9_374_500));
    assert_eq!(
        short,
        [served.unwrap(), UNEVICTED.to_owned()],
        "the restart's get of key 7, line 243 of the samples file, reads hit behind the restart's invalidation of the key, line 17 of the composed file, and no fill of the key is acknowledged behind it"
    );

    let stale = changed(
        &golden("samples.jsonl"),
        "[9538416,9539250,9555000,\"get\",5,200000,\"hit\"]",
        "[9538416,9539250,9555000,\"get\",5,200000,\"mismatched\"]",
    );
    let restart = "\"hit\":8,\"mismatched\":0,\"miss\":2,";
    let counted = changed(
        &golden("composed.jsonl"),
        restart,
        "\"hit\":7,\"mismatched\":1,\"miss\":2,",
    );
    let Found { lines, short } = found_in(&stale, &counted).unwrap();
    assert_eq!(lines, GOLDEN_LINE.replace(GOLDEN_GETS, SERVED_GETS));
    assert_eq!(
        short[0],
        first([1, 109, 1], (242, 5, 9_539_250), (4, 5_192_250)).unwrap(),
        "a hit of key 5 behind the restart, where the key was filled by the load, invalidated in steady and filled again: the runner ends it mismatched, and the line counts it as served"
    );
    let uncovered = changed(
        &golden("samples.jsonl"),
        "[10038416,10039250,10055000,\"get\",1,200000,\"hit\"]",
        "[10038416,10039250,10055000,\"get\",1,200000,\"mismatched\"]",
    );
    assert_eq!(
        found_in(&uncovered, &counted).err().unwrap(),
        "the samples file: 1 of the gets of phase restart ended mismatched: a read that handed its caller a key, a version, a split or bytes other than its key's",
        "key 1 is never invalidated, so the judge's refusal stands"
    );
}

#[test]
fn a_run_in_which_no_covered_get_is_judged_says_judged_0_and_is_short() {
    let unshown = |steady: &[&str]| {
        let (sampled, third) = made(steady, &[INVALIDATED], &[]);
        unshown(&covered(&sampled, &third))
    };
    assert!(JUDGED_NONE.starts_with("judged 0: "));
    assert_eq!(unshown(&[]), [JUDGED_NONE], "a run with no covered get");
    let at = "[2000,2000,2100,\"get\",1,4096,\"hit\"]";
    assert_eq!(
        unshown(&[at]),
        [open([1, 1], 5).unwrap(), JUDGED_NONE.to_owned()],
        "its one covered get is unjudged"
    );
    let behind = "[2001,2001,2100,\"get\",1,4096,\"hit\"]";
    let served = first([1, 1, 0], (5, 1, 2001), (3, 2000)).unwrap();
    assert_eq!(unshown(&[behind]), [served.clone(), JUDGED_NONE.to_owned()]);
    let miss = "[2001,2001,2100,\"get\",1,4096,\"miss\"]";
    assert_eq!(unshown(&[miss]), Vec::<String>::new(), "one judged get");
    let both = first([1, 2, 0], (6, 1, 2001), (3, 2000)).unwrap();
    assert_eq!(unshown(&[miss, behind]), [both]);
}

const SHARED: &str = "\"invalidate_share\": 0.25";
const SECOND: &str = "crates/kestrike-tools/src/tools/measure_composed/fixtures";
const BESIDE_LINE: &str = "BESIDE {\"phase\": \"steady\", \"run\": \"made-run-1\", \"beside_run\": \"made-run-2\", \"hit_bytes_a_second\": 111118, \"beside_hit_bytes_a_second\": 331123, \"hit_ratio\": 0.335578, \"fill_bytes_a_second\": 113348, \"beside_fill_bytes_a_second\": 4460, \"fill_ratio\": 25.414062}\n";

fn second(name: &str) -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = top.join(SECOND).join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn unshared(workload: &str, zero: &str) -> String {
    let share = format!("\"invalidate_share\": {zero}");
    sha256::hex(changed(workload, SHARED, &share).as_bytes())
}

fn own() -> Held {
    let (samples, composed) = (golden("samples.jsonl"), golden("composed.jsonl"));
    held_of(&golden("workload.json"), &samples, &composed)
}

fn beside_as(
    own: &Held,
    [samples, composed]: [&str; 2],
    record: impl Fn(String) -> String,
) -> Result<String, String> {
    let composed = sealed(composed, samples);
    let third = Composed::read(composed.as_bytes()).unwrap_or_else(|refused| panic!("{refused}"));
    let record = record(recorded(&third, "open"));
    let files = Beside {
        samples: &mut samples.as_bytes().to_vec(),
        composed: composed.as_bytes(),
        record: record.as_bytes(),
    };
    let workload = golden("workload.json");
    beside(own, &record_of(own, "open"), workload.as_bytes(), files)
}

fn refused_beside(files: [&str; 2], record: impl Fn(String) -> String) -> String {
    let refused = beside_as(&own(), files, record).expect_err("the pair is refused");
    let said = refused.strip_prefix("the run beside: ");
    said.unwrap_or_else(|| panic!("{refused}")).to_owned()
}

fn kept(record: String) -> String {
    record
}

#[test]
fn two_runs_of_one_seed_that_differ_in_the_share_alone_give_both_rates_and_their_ratio() {
    let files = [
        second("beside-samples.jsonl"),
        second("beside-composed.jsonl"),
    ];
    assert_eq!(
        beside_as(&own(), [&files[0], &files[1]], kept).as_deref(),
        Ok(BESIDE_LINE),
        "steady's hits hold 204,096 bytes beside 608,192 and its acknowledged fills 208,192 beside 8,192, each over 1,836,750 microseconds"
    );
}

const OTHER_WORKLOAD: &str = "its samples name a workload_sha256 that is not the SHA-256 of this workload file with invalidate_share at 0: it is a run of another workload, or of another share than 0";
const UNTAPED: &str = "the files depart from the tape, where a line past ";

#[test]
fn a_run_beside_that_its_own_tape_does_not_hold_or_that_names_another_workload_is_refused() {
    let workload = golden("workload.json");
    let (own, zero) = (
        sha256::hex(workload.as_bytes()),
        unshared(&workload, "0.00"),
    );
    let zero_digest = || zero.clone();
    let files = [
        second("beside-samples.jsonl"),
        second("beside-composed.jsonl"),
    ];
    let renamed = |text: &str, from: &str, to: &str| {
        assert!(text.contains(from), "{from}");
        text.replace(from, to)
    };
    let copy = [golden("samples.jsonl"), golden("composed.jsonl")].map(|text| {
        let text = changed(&text, &own, &zero);
        changed(&text, "\"run\":\"made-run-1\"", "\"run\":\"made-run-3\"")
    });
    let untaped = refused_beside([&copy[0], &copy[1]], kept);
    assert!(
        untaped.starts_with(UNTAPED),
        "this run's rows under another run name and the digest of the share at 0.00 hold invalidate rows, which that workload's tape draws none of: {untaped}"
    );
    let scaled = |zero: &str, scale: u64| {
        let spelled = files
            .clone()
            .map(|text| renamed(&text, &zero_digest(), &unshared(&workload, zero)));
        assert_eq!(
            refused_beside([&spelled[0], &spelled[1]], kept),
            format!(
                "its workload file writes invalidate_share so that its tape draws a row's word at a scale of {scale}, and this run's tape at 100: a share at 0 keeps this run's scale where it holds no more decimals than the longer of this run's two shares, and as many where invalidate_share is the longer"
            ),
            "this run's shares are 0.25 and 0.3, so its tape draws against hundredths, and the share written as {zero} draws against another scale and replaces at other rows"
        );
    };
    scaled("0", 10);
    scaled("0.0", 10);
    scaled("0.000", 1000);
    let ten = files
        .clone()
        .map(|text| renamed(&text, &zero, &unshared(&workload, "0.0000000000")));
    assert_eq!(refused_beside([&ten[0], &ten[1]], kept), OTHER_WORKLOAD);
    let longer = changed(&workload, "\"steady_s\": 2", "\"steady_s\": 3");
    let shape = files
        .clone()
        .map(|text| renamed(&text, &zero, &unshared(&longer, "0.00")));
    assert_eq!(refused_beside([&shape[0], &shape[1]], kept), OTHER_WORKLOAD);
    assert_eq!(
        refused_beside([&golden("samples.jsonl"), &golden("composed.jsonl")], kept),
        OTHER_WORKLOAD,
        "this run's own samples name the share 0.25"
    );
    let cut = &files[0][..files[0].len() - 1];
    assert_eq!(
        refused_beside([cut, &files[1]], kept),
        "the samples file: line 261: ends with no line feed"
    );
    let mismatched = changed(
        &files[0],
        "[5523500,5524250,5540000,\"get\",4,200000,\"hit\"]",
        "[5523500,5524250,5540000,\"get\",4,200000,\"mismatched\"]",
    );
    assert_eq!(
        refused_beside([&mismatched, &files[1]], kept),
        "the composed file counts the rows of phase steady otherwise than the files hold them"
    );
}

#[test]
fn a_run_beside_of_another_seed_build_shape_or_journal_or_with_another_run_s_record_is_refused_by_name()
 {
    let files = [
        second("beside-samples.jsonl"),
        second("beside-composed.jsonl"),
    ];
    let files = [files[0].as_str(), files[1].as_str()];
    let apart = |from: &'static str, to: &'static str| {
        refused_beside(files, move |record| changed(&record, from, to))
    };
    let another =
        |member: &str| format!("its record states another {member} than this run's record");
    assert_eq!(
        apart("\"0123456789abcdef", "\"1123456789abcdef"),
        another("commit")
    );
    assert_eq!(apart("5e1f0000", "5e1f0001"), another("executable_sha256"));
    assert_eq!(
        apart(
            "\"shape\":{\"queue_pairs\":2}",
            "\"shape\":{\"queue_pairs\":4}"
        ),
        another("shape")
    );
    assert_eq!(
        apart("\"shape_selected\":true", "\"shape_selected\":false"),
        another("shape_selected")
    );
    assert_eq!(
        apart(
            "\"shape_run\":{\"units\":64}",
            "\"shape_run\":{\"units\":65}"
        ),
        another("shape_run")
    );
    assert_eq!(
        apart("\"journal\":\"open\"", "\"journal\":\"closed\""),
        another("journal")
    );
    assert_eq!(
        apart("\"run\":\"made-run-2\"", "\"run\":\"made-run-1\""),
        "the record states another run than the composed file's run line"
    );
    assert_eq!(apart("\"exit\":0", "\"exit\":1"), "the record reads exit 1");
    let unstated = |whose: &str, member: &str| {
        format!("{whose} record states no {member}, so the two runs' attach is not shown to be one")
    };
    let nulls = [
        ("shape", "\"shape\":{\"queue_pairs\":2}", "\"shape\":null"),
        (
            "shape_selected",
            "\"shape_selected\":true",
            "\"shape_selected\":null",
        ),
        (
            "shape_run",
            "\"shape_run\":{\"units\":64}",
            "\"shape_run\":null",
        ),
    ];
    let this = own();
    for (member, from, to) in nulls {
        assert_eq!(apart(from, to), unstated("its", member));
        let text = changed(&recorded(&this.third, "open"), from, to);
        let nulled = Record::read(text.as_bytes(), &this.third).unwrap();
        let sealed = sealed(files[1], files[0]);
        let third = Composed::read(sealed.as_bytes()).unwrap();
        let second = changed(&recorded(&third, "open"), from, to);
        let pair = Beside {
            samples: &mut files[0].as_bytes().to_vec(),
            composed: sealed.as_bytes(),
            record: second.as_bytes(),
        };
        let workload = golden("workload.json");
        assert_eq!(
            beside(&this, &nulled, workload.as_bytes(), pair).unwrap_err(),
            format!("the run beside: {}", unstated("this run's", member)),
            "two records that both state null for {member} state no equal attach"
        );
    }
    let units = |from: &str, to: &str| {
        let composed = changed(files[1], from, to);
        refused_beside([files[0], &composed], kept)
    };
    assert_eq!(
        units("\"low_units\":249", "\"low_units\":248"),
        "its composed file states low_units 248, and this run's 249"
    );
    assert_eq!(
        units("\"reserve_units\":1", "\"reserve_units\":2"),
        "its composed file states reserve_units 2, and this run's 1"
    );
    let mut other = own();
    other.third.run.seed = 35;
    assert_eq!(
        beside_as(&other, files, kept).unwrap_err(),
        "the run beside: it names seed 34, and this run seed 35"
    );
}

#[test]
fn a_workload_whose_own_share_is_zero_takes_no_run_beside_it() {
    let files = [
        second("beside-samples.jsonl"),
        second("beside-composed.jsonl"),
    ];
    let mut held = own();
    held.member.invalidate_share = (0, 1);
    assert_eq!(
        beside_as(&held, [&files[0], &files[1]], kept).unwrap_err(),
        "the workload's invalidate_share is 0, so no run of it stands beside this one with the share alone at 0"
    );
}

#[test]
fn a_rate_of_a_span_of_no_time_and_a_ratio_over_it_or_over_no_bytes_read_null() {
    let own = [204_096, 208_192, 1_836_750];
    let rates = "\"hit_bytes_a_second\": 111118, \"beside_hit_bytes_a_second\": ";
    let fills = "\"fill_bytes_a_second\": 113348, \"beside_fill_bytes_a_second\": ";
    let line = |hits: &str, ratio: &str, filled: &str| {
        format!(
            "BESIDE {{\"phase\": \"steady\", \"run\": \"one\", \"beside_run\": \"two\", {rates}{hits}, \"hit_ratio\": {ratio}, {fills}{filled}, \"fill_ratio\": null}}\n"
        )
    };
    let beside = |other: [u128; 3]| paired(["one", "two"], own, other);
    assert_eq!(
        beside([4096, 0, 0]),
        line("null", "null", "null"),
        "the phase beside holds a hit of 4,096 bytes and spans no time"
    );
    assert_eq!(
        beside([0, 0, 10]),
        line("0", "null", "0"),
        "the phase beside spans 10 microseconds and holds no hit and no fill"
    );
    assert_eq!(
        beside([4096, 0, 10]),
        line("409600000", "0.000271", "0"),
        "204,096 bytes over 1,836,750 microseconds beside 4,096 over 10: 111,118.007 over 409,600,000"
    );
    let unspanned = paired(["one", "two"], [204_096, 208_192, 0], [4096, 8192, 10]);
    let nulls = "\"hit_bytes_a_second\": null, \"beside_hit_bytes_a_second\": 409600000, \"hit_ratio\": null, \"fill_bytes_a_second\": null, \"beside_fill_bytes_a_second\": 819200000, \"fill_ratio\": null}\n";
    assert!(unspanned.ends_with(nulls), "{unspanned}");
}

#[test]
fn the_share_s_token_of_the_full_volume_file_is_found_and_written_as_zero_in_ten_forms() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = top.join("verification/measurement/targets/workload-ebs-full.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{error}"));
    let member = super::super::member::split(text.as_bytes()).unwrap().member;
    assert_eq!(member.invalidate_share, (1, 100));
    let texts = zeroed(&member, text.as_bytes()).unwrap();
    let spelled = |zero: &str| {
        let share = format!("\"invalidate_share\": {zero}");
        changed(&text, "\"invalidate_share\": 0.01", &share)
    };
    let zeros = ["0", "0.0", "0.00", "0.000", "0.0000", "0.00000", "0.000000"];
    let longer = ["0.0000000", "0.00000000", "0.000000000"];
    let forms: Vec<String> = (zeros.iter().chain(&longer))
        .map(|zero| spelled(zero))
        .collect();
    assert_eq!(texts, forms);
    assert!(!texts.contains(&text));
}
