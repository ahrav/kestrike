//! The observation of a driver's steady phase on runs built by hand, each figure worked from
//! the rows' stamps, and the command's print of it behind its notes.

use super::super::fixtures::{self, Desk, driver, gate};
use super::super::run::{Form, Phase, Request, Run, Stage};
use super::observed;
use crate::measure::samples::Outcome;

/// The reading's sentence on what holds the volume, as the cases state it.
const BESIDE: &str = "beside is read from requests and not from commands: a hit, or a fill that \
                      was acknowledged or failed, is taken to hold the volume from its start to \
                      its end, so a large hit counts as holding between two of its commands. The \
                      reading is an observation: it enters no target, no noise reading and no \
                      row's computation.";

/// The reading's sentence on a fill's wait, as the cases state it.
const COPY: &str = "the first attempt of a steady fill less its miss's end includes the work \
                    ahead of the offer and does not isolate the copy; it is an observation and \
                    no member of a target.";

/// The body sizes of the two classes of the runs built here.
const SMALL: u64 = 8_192;
const LARGE: u64 = 241_011;

/// A steady GET of a body of `bytes` that starts `lag` microseconds behind its intended send
/// and ends at `end`.
fn get(start: u64, end: u64, lag: u64, bytes: u64, outcome: Outcome) -> Request {
    Request {
        stage: Stage::Steady,
        fill: false,
        absent: outcome != Outcome::Hit,
        outcome,
        owner: Some(0),
        bytes,
        latency_us: end - start + lag,
        lag_us: lag,
        start_us: start,
        end_us: end,
    }
}

/// The steady fill behind `miss`, first tried `waited` microseconds behind the miss's end,
/// started there and ended at `end`.
fn fill(miss: &Request, waited: u64, end: u64, outcome: Outcome) -> Request {
    let intended = miss.end_us - miss.latency_us;
    let attempted = miss.end_us + waited;
    Request {
        stage: Stage::Steady,
        fill: true,
        absent: true,
        outcome,
        owner: Some(0),
        bytes: miss.bytes,
        latency_us: end - intended,
        lag_us: attempted - intended,
        start_us: attempted,
        end_us: end,
    }
}

/// A driver's run of `requests`, with the header's word on its build.
fn run(debug_assertions: bool, requests: Vec<Request>) -> Run {
    Run {
        form: Form::Driven {
            name: String::new(),
            debug_assertions,
            caller: None,
        },
        seed: 1,
        zero_unix_us: 0,
        members: Vec::new(),
        mark: None,
        phases: [
            (Stage::Load, 0, 0),
            (Stage::Steady, 0, 100_000),
            (Stage::Saturation, 100_000, 100_000),
        ]
        .map(|(stage, begin_us, end_us)| Phase {
            stage,
            begin_us,
            end_us,
            in_flight: 1,
            counters: None,
        })
        .to_vec(),
        requests,
    }
}

/// The steady rows of the case, in the file's order, which is not the order of their starts:
/// the first miss's fill stands directly behind it, ahead of a hit that starts between the two.
///
/// Small hits: one at 1,000 with nothing ahead of it, first; one at 5,000 under the large hit
/// that ends at 7,200, beside; one at 7,300, 100 microseconds behind that end, a short gap;
/// one at 14,050, 250 behind the end at 13,800, idle; one at 27,000, 200 behind the end at
/// 26,800, a short gap; and two at 27,100 and 27,200 under the hits ahead of them, beside.
/// Large hits: one at 1,200 under the first small hit, beside; one at 7,800, 150 behind the
/// end at 7,650, a short gap; one at 15,000, 500 behind the end at 14,500, idle; one at
/// 20,800, 300 behind the end at 20,500, idle, though a miss is in flight from 20,600 to
/// 20,900, since a miss holds nothing; and 196 more from 27,400 on, ten microseconds apart
/// and 6,000 long, each beside, hit `j` of them started `j` microseconds behind its intended
/// send. Behind them stand a small miss whose acknowledged fill is first tried 5 microseconds
/// behind its end and a large miss whose refused fill is first tried 12 behind its own.
fn rows() -> Vec<Request> {
    let hit = |start, end, lag, bytes| get(start, end, lag, bytes, Outcome::Hit);
    let miss = get(20_600, 20_900, 0, SMALL, Outcome::Miss);
    let mut rows = vec![
        hit(1_000, 1_400, 0, SMALL),
        hit(1_200, 7_200, 2, LARGE),
        hit(5_000, 5_300, 1, SMALL),
        hit(7_300, 7_650, 3, SMALL),
        hit(7_800, 13_800, 5, LARGE),
        hit(14_050, 14_500, 7, SMALL),
        hit(15_000, 20_500, 40, LARGE),
        miss,
        fill(&miss, 30, 21_500, Outcome::Acked),
        hit(20_800, 26_800, 9, LARGE),
        hit(27_000, 27_300, 0, SMALL),
        hit(27_100, 27_420, 2, SMALL),
        hit(27_200, 27_560, 1, SMALL),
    ];
    rows.extend((0..196).map(|j| hit(27_400 + 10 * j, 33_400 + 10 * j, j, LARGE)));
    for (start, bytes, waited, outcome) in [
        (50_000, SMALL, 5, Outcome::Acked),
        (51_000, LARGE, 12, Outcome::Refused),
    ] {
        let miss = get(start, start + 200, 0, bytes, Outcome::Miss);
        rows.extend([miss, fill(&miss, waited, start + 900, outcome)]);
    }
    rows
}

/// The reading of [`rows`], each figure worked by hand from the stamps its text gives. The
/// small class holds one first hit, three beside, two behind a short gap and one idle: an
/// idle share of a sixth of its six hits of a known form, which reads 0.166, rounded down, and
/// its two misses stand in neither count. The large class holds no first hit,
/// 197 beside, one behind a short gap and two idle, a share of 0.010 of 200, and its lags, 0 to 195
/// beside 2, 5, 9 and 40, stand at 95, 193 and 195. The small fills were first tried 30 and 5
/// microseconds behind their misses' ends and the large one 12.
///
/// The case rejects a reading that counts a miss as a request in flight, under which the
/// large hit at 20,800 arrives beside; one that reads the rows in the file's order, under
/// which that hit stands behind its neighbour's fill; one that rounds the share to the
/// nearest thousandth, 0.167; one that counts a miss among the successful reads of the
/// share, 8 for the small class; and one that gives a greatest value as the 99th percentile.
#[test]
fn the_reading_gives_each_class_s_arrivals_by_form_with_their_share_medians_and_lags() {
    let lines = observed(&run(false, rows()));
    let hits = |size: u64, counts: [u64; 4], share: &str, medians: [&str; 4], lag: &str| {
        let [beside, short, idle, first] = counts;
        let [beside_us, short_us, idle_us, first_us] = medians;
        format!(
            "steady hits of {size} bytes: {beside} arrived beside a request in flight, {short} \
             behind a gap shorter than 250 microseconds with none in flight, {idle} idle behind \
             250 microseconds or more with none in flight, {first} first or with an unknown \
             predecessor; {share}; median of end less start in microseconds: beside \
             {beside_us}, short gap {short_us}, idle {idle_us}, first or unknown {first_us}; \
             lag of a start behind its intended time in microseconds: {lag}"
        )
    };
    let fills = |size: u64, count: u64, waited: &str| {
        format!(
            "steady fills of {size} bytes behind a miss: {count}; first attempt less the \
             miss's end in microseconds: {waited}"
        )
    };
    let expected = [
        hits(
            SMALL,
            [3, 2, 1, 1],
            "idle share 0.166 of the 6 successful reads whose form is known",
            ["320", "300", "450", "400"],
            "median 1, 99th percentile 7, greatest 7",
        ),
        hits(
            LARGE,
            [197, 1, 2, 0],
            "idle share 0.010 of the 200 successful reads whose form is known",
            ["6000", "6000", "5500", "none"],
            "median 95, 99th percentile 193, greatest 195",
        ),
        BESIDE.to_owned(),
        fills(SMALL, 2, "median 5, 99th percentile 30, greatest 30"),
        fills(LARGE, 1, "median 12, 99th percentile 12, greatest 12"),
        COPY.to_owned(),
    ];
    assert_eq!(lines, expected);
    let words = [
        "beside is read from requests and not from commands",
        "a hit, or a fill that was acknowledged or failed, is taken to hold the volume from its \
         start to its end",
    ];
    assert!(
        words.iter().all(|words| lines[2].contains(words)),
        "{}",
        lines[2]
    );
    assert!(
        lines[5].contains("does not isolate the copy"),
        "{}",
        lines[5]
    );
}

/// A steady row of the small class with each of its four stamps: its intended send, its first
/// attempt, its start and its end.
fn stamped(fill: bool, stamps: [u64; 4], outcome: Outcome) -> Request {
    let [intended, attempted, start, end] = stamps;
    Request {
        stage: Stage::Steady,
        fill,
        absent: fill || outcome != Outcome::Hit,
        outcome,
        owner: Some(0),
        bytes: SMALL,
        latency_us: end - intended,
        lag_us: attempted - intended,
        start_us: start,
        end_us: end,
    }
}

/// Which rows hold the volume, how two equal stamps are read and which stamps the two
/// intervals take, on rows whose every figure is worked by hand from the stamps below.
///
/// The fills alone decide three hits. The hit at 2,000 starts at the microsecond at which an
/// acknowledged fill ends, the only row that holds ahead of it: that fill has ended, so the
/// hit arrives behind a gap of 0, a short gap, as the raw tool's reader counts it; it holds to
/// 2,300. The
/// hit at 4,100 stands 100 microseconds behind the end of a fill that failed at 4,000, a
/// short gap, and holds to 4,500. The hit at 6,100 stands 100 behind the end of a refused
/// fill, which holds nothing, and 1,600 behind 4,500: idle, to 6,350. The hit at 7,000 starts
/// inside a GET that failed, from 6,400 to 7,500, which holds nothing, 650 behind 6,350: idle,
/// to 7,200. Two hits start at 8,000: the one the file holds first, which ends at 8,300,
/// stands 800 behind 7,200, idle, and the other, which ends at 8,100, starts under it,
/// beside. So one arrives beside, with an end less its start of 100, two behind a short
/// gap, with 300 and 400, and three idle, with 250, 200 and 300: an idle share of 0.500 of
/// six, and medians of 100, 300 and 250.
///
/// The hit at 2,000 was intended at 1,990 and first tried at 1,995, so its start stands 10
/// behind its intended send, the greatest lag of six, the others 0. The acknowledged fill
/// was first tried at 1,110, 10 behind its miss's end at 1,100, and started at 1,150; the
/// two other fills were first tried 20 and 10 behind their misses' ends.
///
/// The hit at 4,100 is of a key outside the population, which a fill has made a hit, and the
/// miss at 5,000 is of a key of the population, as is the fill that answers it: a row's
/// outcome alone says whether it is a hit.
///
/// The case rejects a reading in which no fill holds, one in which a refused fill holds,
/// one in which a failed fill does not, one in which a failed GET holds, one that takes
/// every GET of a key of the population for a hit, one in which a
/// start at the greatest holding end arrives beside that request, one that walks two rows of
/// one start in
/// another order than the file's, one that takes a hit's lag from its first attempt and one
/// that takes a fill's wait from its start.
#[test]
fn the_reading_holds_the_volume_by_outcome_and_reads_equal_stamps_and_first_attempts() {
    let hit = |stamps| stamped(false, stamps, Outcome::Hit);
    let miss = |at: u64| stamped(false, [at, at, at, at + 100], Outcome::Miss);
    let outside = Request {
        absent: true,
        ..hit([4_100, 4_100, 4_100, 4_500])
    };
    let inside = Request {
        absent: false,
        ..miss(5_000)
    };
    let refilled = Request {
        absent: false,
        ..stamped(true, [5_000, 5_110, 5_110, 6_000], Outcome::Refused)
    };
    let rows = vec![
        miss(1_000),
        stamped(true, [1_000, 1_110, 1_150, 2_000], Outcome::Acked),
        hit([1_990, 1_995, 2_000, 2_300]),
        miss(3_000),
        stamped(true, [3_000, 3_120, 3_120, 4_000], Outcome::Error),
        outside,
        inside,
        refilled,
        hit([6_100, 6_100, 6_100, 6_350]),
        stamped(false, [6_400, 6_400, 6_400, 7_500], Outcome::Error),
        hit([7_000, 7_000, 7_000, 7_200]),
        hit([8_000, 8_000, 8_000, 8_300]),
        hit([8_000, 8_000, 8_000, 8_100]),
    ];
    let hits = "steady hits of 8192 bytes: 1 arrived beside a request in flight, 2 behind a gap \
                shorter than 250 microseconds with none in flight, 3 idle behind 250 \
                microseconds or more with none in flight, 0 first or with an unknown \
                predecessor; idle share 0.500 of the 6 successful reads whose form is known; \
                median of end less start in microseconds: beside 100, short gap 300, idle 250, \
                first or unknown none; lag of a start behind its intended time in \
                microseconds: median 0, 99th percentile 10, greatest 10";
    let fills = "steady fills of 8192 bytes behind a miss: 3; first attempt less the miss's end \
                 in microseconds: median 10, 99th percentile 20, greatest 20";
    let expected = [hits, BESIDE, fills, COPY];
    assert_eq!(observed(&run(false, rows)), expected);
}

/// A phase whose one hit stands behind a miss alone has no arrival of a known form: the miss
/// holds nothing, so the hit's predecessor is unknown, and its line gives the words that no
/// form is known in the share's place and no share. A phase with no hit and no fill gives no
/// line, and neither does a run built with debug assertions or one of the hit gate's form.
#[test]
fn a_phase_whose_every_arrival_is_first_or_unknown_prints_no_share() {
    let miss = get(1_000, 1_100, 0, SMALL, Outcome::Refused);
    let hit = get(1_050, 1_450, 4, SMALL, Outcome::Hit);
    let lines = observed(&run(false, vec![miss, hit]));
    let line = "steady hits of 8192 bytes: 0 arrived beside a request in flight, 0 behind a gap \
                shorter than 250 microseconds with none in flight, 0 idle behind 250 \
                microseconds or more with none in flight, 1 first or with an unknown \
                predecessor; no successful read's form is known, so no idle share is given; \
                median of end less start in microseconds: beside none, short gap none, idle \
                none, first or unknown 400; lag of a start behind its intended time in \
                microseconds: median 4, 99th percentile 4, greatest 4";
    assert_eq!(lines, [line.to_owned(), BESIDE.to_owned()]);

    let none: Vec<String> = Vec::new();
    assert_eq!(observed(&run(false, vec![miss])), none);
    assert_eq!(observed(&run(true, rows())), none);
    let mut gated = run(false, rows());
    gated.form = Form::Gate { slots: 2 };
    assert_eq!(observed(&gated), none);
}

/// The command prints the reading behind its notes and apart from them: the driver's fixture
/// gives one line for each of its four body sizes among the hits and the fills, opened with
/// the tool's name and `observed: `, with the two sentences, and the counts of the four
/// forms on the hits' lines sum to the fixture's steady hits. The ending is the one the
/// command gives without the reading: no note holds it. The fixture under a header that
/// states a debug build, the hit gate's file and a file refused at its first line give no
/// line of it.
#[test]
fn the_command_prints_the_reading_of_a_driver_s_file_behind_its_notes() {
    let desk = Desk::new();
    let driver = driver();
    let (ended, reading) = desk.observed(&driver);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(
        ended,
        desk.lines(&driver, &[]),
        "the ending holds no reading"
    );
    assert!(ended.err.iter().all(|note| !note.contains("observed")));
    let opened = |line: &String| line.starts_with("measure-pair: observed: ");
    assert!(reading.iter().all(opened), "{reading:#?}");
    let of = |what: &str| {
        let lines = reading.iter().filter(|line| line.contains(what));
        lines.cloned().collect::<Vec<String>>()
    };
    let hits = of("observed: steady hits of ");
    let fills = of("observed: steady fills of ");
    assert_eq!((hits.len(), fills.len()), (4, 4), "{reading:#?}");
    assert_eq!(reading.len(), 10, "{reading:#?}");
    // The count ahead of each form's words, summed over the four lines.
    let counted = |line: &String| -> u64 {
        let counts = line.split([':', ',', ';']).skip(3).take(4);
        let counts = counts.map(|part| part.split_whitespace().next().expect("a count"));
        counts
            .map(|count| count.parse::<u64>().expect("a number"))
            .sum()
    };
    let steady = &driver[fixtures::rows(&driver, "steady")];
    let steady = steady.iter().filter(|line| line.contains("\"get\""));
    let steady = steady.filter(|line| line.contains("\"hit\"")).count() as u64;
    assert_eq!(hits.iter().map(counted).sum::<u64>(), steady);

    let mut debug = driver.clone();
    let stated = "\"debug_assertions\":false}";
    debug[0] = driver[0].replace(stated, "\"debug_assertions\":true}");
    assert_ne!(debug[0], driver[0]);
    let (rehearsed, reading) = desk.observed(&debug);
    assert_eq!((rehearsed.code, reading.len()), (0, 0), "{reading:#?}");
    let (gated, reading) = desk.observed(&gate());
    assert_eq!((gated.code, reading.len()), (0, 0), "{reading:#?}");
    let (refused, reading) = desk.observed(&driver[1..]);
    assert_eq!((refused.code, reading.len()), (1, 0), "{reading:#?}");
}
