//! `record` uses the overlap of the owners' staggered steady phases to compute per-owner and aggregate figures.

use serde_json::{Value, json};

use super::super::cell::ops::{Op, Outcome};
use super::super::cell::phases::Busy;
use super::super::cell::timed::{Sample, Turns};
use super::owners::{Range, Void};
use super::record::{FILL_LEAD_US, LEAD_US, Served, Stated, lead_us, record};
use super::window::Span;
use super::window_tests::{SECOND, first, row, second, text};

const GIB: u64 = 1 << 30;
const LEADS: [u64; 2] = [2 * SECOND, SECOND];

pub(super) fn stated() -> Stated {
    Stated {
        commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        binary_sha256: "ab".repeat(32),
        serial: "S1".to_owned(),
        boot: "boot-1".to_owned(),
        condition: "written once in order".to_owned(),
        population: 8,
        sizes: vec![4096, 68_000],
        in_flight: 96,
        hugepages: json!({ "2048kB": 1024 }),
        journal: "closed".to_owned(),
    }
}

fn busy(thread_ns: Option<u64>, busy_us: u64, span: Span) -> Option<Busy> {
    Some(Busy {
        turns: Turns {
            busy_us,
            ..Turns::default()
        },
        span_us: span.end_us - span.begin_us,
        cpu_ns: None,
        owner_cpu_ns: thread_ns,
    })
}

fn closed(begin_us: u64, every_us: u64, rows: u64) -> (Span, Vec<Sample>) {
    let span = Span {
        begin_us,
        end_us: begin_us + 4 * SECOND,
    };
    let hit = |at| row(begin_us + at * every_us, 40, Op::Get, 4096, Outcome::Hit);
    (span, (0..rows).map(hit).collect())
}

fn served(at: u64, thread_ns: Option<u64>, steady: Option<(Span, Vec<Sample>)>) -> Served {
    let saturation = match at {
        0 => closed(20 * SECOND, 100_000, 40),
        _ => closed(20 * SECOND + 500_000, 200_000, 20),
    };
    let mut phases = Vec::new();
    let mut texts = Vec::new();
    if let Some((span, rows)) = steady {
        phases.push(("steady", span, busy(thread_ns, 3 * SECOND, span)));
        texts.push(("steady", span, rows));
    }
    phases.push(("saturation", saturation.0, busy(Some(4), 1, saturation.0)));
    texts.push(("saturation", saturation.0, saturation.1));
    Served {
        range: Range {
            name: format!("vol-0123456789abcde2{at}"),
            base: at * GIB,
            length: GIB,
        },
        processor: Some(at as usize + 2),
        phases,
        samples: text(&texts),
    }
}

fn figures(count: u64, per_second: u64, ranks: [u64; 3]) -> Value {
    json!({
        "count": count,
        "per_second": per_second,
        "p50_us": ranks[0],
        "p90_us": ranks[1],
        "p99_us": ranks[2],
    })
}

#[test]
fn a_record_holds_each_owner_s_part_over_the_shared_window_and_their_sum() {
    let two = [
        served(0, Some(9_000_000_000), Some(first())),
        served(1, Some(8_000_000_000), Some(second())),
    ];
    let record = record(&stated(), &two, LEADS).unwrap();
    let stated = json!({
        "form": 1,
        "commit": "0123456789abcdef0123456789abcdef01234567",
        "binary_sha256": "ab".repeat(32),
        "serial": "S1",
        "boot": "boot-1",
        "condition": "written once in order",
        "population": 8,
        "sizes": [4096, 68_000],
        "in_flight": 96,
        "hugepages": { "2048kB": 1024 },
        "journal": "closed",
        "network": "none",
        "owners": [
            { "range": "vol-0123456789abcde20", "base": 0, "length": GIB, "processor": 2 },
            { "range": "vol-0123456789abcde21", "base": GIB, "length": GIB, "processor": 3 },
        ],
    });
    for (name, value) in stated.as_object().unwrap() {
        assert_eq!(&record[name], value, "{name}");
    }
    assert_eq!(record.as_object().unwrap().len(), 14);
    let steady = &record["phases"][0];
    assert_eq!(steady["phase"], "steady");
    assert_eq!(steady["lead_us"], 2 * SECOND);
    let window = json!({ "begin_us": 5 * SECOND, "end_us": 11 * SECOND });
    assert_eq!(steady["window"], window);
    let one = &steady["owners"][0];
    assert_eq!(one["hits"], figures(24, 4, [100, 100, 100]));
    let span = json!({ "begin_us": SECOND, "end_us": 11 * SECOND });
    assert_eq!(one["span"], span);
    assert_eq!(one["thread_ns"], 9_000_000_000u64);
    assert_eq!(one["busy_us"], 3 * SECOND);
    let other = &steady["owners"][1];
    assert_eq!(other["hits"], figures(12, 2, [300, 300, 900]));
    assert_eq!(other["largest_hits"], other["hits"]);
    let sum = &steady["sum"];
    assert_eq!(sum["hits"], figures(36, 6, [100, 300, 900]));
    assert_eq!(sum["largest_hits"], other["hits"]);
    assert_eq!(sum["thread_ns"], 17_000_000_000u64);
    assert_eq!(sum["busy_us"], 6 * SECOND);
    let saturation = &record["phases"][1];
    let window = json!({ "begin_us": 21 * SECOND + 500_000, "end_us": 24 * SECOND });
    assert_eq!(saturation["window"], window);
    let hits = |at: usize| &saturation["owners"][at]["hits"];
    assert_eq!(hits(0), &figures(25, 10, [40, 40, 40]));
    assert_eq!(hits(1), &figures(13, 5, [40, 40, 40]));
    assert_eq!(saturation["sum"]["hits"], figures(38, 15, [40, 40, 40]));
    assert_eq!(record["phases"].as_array().unwrap().len(), 2);
}

const ZERO: &str = "a missing owner read as zero";

fn missing(as_zero: bool) -> Result<Value, Void> {
    let absent = match as_zero {
        true => Some((second().0, Vec::new())),
        false => None,
    };
    let two = [
        served(0, Some(9_000_000_000), Some(first())),
        served(1, None, absent),
    ];
    record(&stated(), &two, LEADS)
}

fn unserved() -> Void {
    Void::Owner {
        owner: 1,
        range: "vol-0123456789abcde21".to_owned(),
        what: "holds no steady phase".to_owned(),
        unproven: false,
    }
}

#[test]
fn an_owner_without_its_phase_voids_the_record_by_name() {
    assert_eq!(missing(false), Err(unserved()), "{ZERO}");
}

#[test]
#[should_panic(expected = "a missing owner read as zero")]
fn negative_control_a_missing_owner_that_reads_as_zero_gives_a_sum() {
    assert_eq!(missing(true), Err(unserved()), "{ZERO}");
}

#[test]
fn a_thread_time_that_one_owner_lacks_leaves_the_sum_without_one() {
    let two = [
        served(0, Some(9_000_000_000), Some(first())),
        served(1, None, Some(second())),
    ];
    let record = record(&stated(), &two, LEADS).unwrap();
    let steady = &record["phases"][0];
    assert_eq!(steady["owners"][1]["thread_ns"], Value::Null);
    assert_eq!(steady["sum"]["thread_ns"], Value::Null);
    assert_eq!(steady["sum"]["busy_us"], 6 * SECOND);
}

#[test]
fn a_record_refuses_owners_that_share_no_window_and_rows_it_cannot_read() {
    let late = Span {
        begin_us: 11 * SECOND,
        end_us: 12 * SECOND,
    };
    let apart = [
        served(0, None, Some(first())),
        served(1, None, Some((late, Vec::new()))),
    ];
    assert_eq!(
        record(&stated(), &apart, LEADS),
        Err(Void::Window("steady"))
    );
    let mut torn = [
        served(0, None, Some(first())),
        served(1, None, Some(second())),
    ];
    torn[1].samples.push_str("[1,2\n");
    let line = torn[1].samples.lines().count();
    let Err(Void::Owner { owner, what, .. }) = record(&stated(), &torn, LEADS) else {
        panic!("a torn row passed");
    };
    assert_eq!(
        (owner, what),
        (1, format!("samples: line {line} is no row"))
    );
    let none = Void::Ranges("a drive takes one to 4 owners".to_owned());
    assert_eq!(record(&stated(), &[], LEADS), Err(none));
}

#[test]
fn a_phase_whose_rows_hold_a_fill_leaves_out_fifteen_seconds() {
    let tape = include_str!("../cell/fixtures/tape.jsonl");
    let tape = super::super::cell::tape::Tape::parse(tape).unwrap();
    assert_eq!((LEAD_US, FILL_LEAD_US), (5_000_000, 15_000_000));
    assert_eq!(lead_us(tape.saturation()), LEAD_US);
    assert_eq!(lead_us(tape.open()), LEAD_US);
    assert_eq!(lead_us(tape.load()), FILL_LEAD_US);
    let mixed: Vec<_> = tape
        .open()
        .iter()
        .chain(&tape.load()[..1])
        .copied()
        .collect();
    assert_eq!(lead_us(&mixed), FILL_LEAD_US);
    assert_eq!(lead_us(&[]), LEAD_US);
}
