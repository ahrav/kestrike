use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::sha256;

use super::{BINARY, package};
use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const OBJECT: u64 = 65_536;
const CEILING: u64 = 100_000 * OBJECT;
const SPAN: u64 = 64 << 30;
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const NEXT: &str = "89abcdef0123456789abcdef0123456789abcdef";
const SPREAD: [f64; 10] = [0.90, 0.92, 0.94, 0.91, 0.95, 0.93, 0.89, 0.96, 0.92, 0.94];

type Edit = fn(&str, String) -> String;

#[derive(Clone)]
struct Made {
    metric: &'static str,
    load: &'static str,
    commit: &'static str,
    drives: u64,
    rates: Vec<f64>,
    latencies: Vec<f64>,
    point_share: Option<f64>,
    edit: Edit,
}

fn same(_: &str, text: String) -> String {
    text
}

fn made(metric: &'static str, load: &'static str) -> Made {
    Made {
        metric,
        load,
        commit: COMMIT,
        drives: 1,
        rates: vec![1.0; 10],
        latencies: vec![1.0; 10],
        point_share: None,
        edit: same,
    }
}

struct Case {
    scratch: Scratch,
    named: Vec<PathBuf>,
}

fn swapped(text: String, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from}: {text}");
    text.replace(from, to)
}

impl Made {
    fn requests_per_s(&self) -> u64 {
        match (self.metric, self.load) {
            ("mixed", "saturation") => 110_000,
            (_, "half") => 50_000,
            (_, "ninety") => 90_000,
            _ => 1_000,
        }
    }

    fn workload(&self, rate: u64) -> String {
        let miss = match self.metric {
            "hit" => "0",
            "fill" => "0.999999",
            _ => "0.05",
        };
        format!(
            "{{\"kind\": \"nvme\", \"inputs\": [], \"sizes\": {{\"object_bytes\": [{OBJECT}], \
             \"metadata_bytes\": [48], \"weights\": [1], \"large_object_bytes\": {OBJECT}, \
             \"volume_gib\": 64, \"population_objects\": 1000, \"keys\": \"uniform\"}}, \
             \"rates\": {{\"concurrency\": 64, \"requests_per_second\": {rate}, \
             \"miss_share\": {miss}, \"raw_flush\": false}}, \"durations\": {{\"steady_s\": 30, \
             \"saturation_s\": 40, \"restart_span_s\": 1, \"refill_cap_s\": 60}}, \"seeds\": [6]}}"
        )
    }

    fn pattern(&self) -> &'static str {
        match self.metric {
            "hit" => "random-read",
            "fill" => "sequential-write",
            _ => "mixed-95-5",
        }
    }

    fn machine(&self) -> String {
        let drives = (0..self.drives).map(|at| {
            format!(
                "{{\"serial\": \"DRIVE{at}\", \"nsid\": 1, \"write_cache\": \"write through\", \
                 \"span_bytes\": {SPAN}}}"
            )
        });
        let drives = drives.collect::<Vec<_>>().join(", ");
        format!(
            "\"form\": 1, \"instance_type\": \"i9g.24xlarge\", \"boot_id\": \"boot-1\", \
             \"drives\": [{drives}], \"refusal\": null, \"exit\": 0"
        )
    }

    fn sweep(&self, drive: u64, sizes: &str) -> String {
        let machine = Made {
            drives: 1,
            ..self.clone()
        }
        .machine();
        let machine = machine.replace("DRIVE0", &format!("DRIVE{drive}"));
        let digest = sha256::hex(sizes.as_bytes());
        let rung = |depth: u64, queues: u64, rate: u64| {
            format!(
                "{{\"road\": \"kernel\", \"depth\": {depth}, \"queues\": {queues}, \
                 \"payload_bytes_per_s\": {rate}}}"
            )
        };
        let rungs = [
            rung(16, 1, 4_000_000_000),
            rung(32, 1, 4_500_000_000),
            rung(32, 2, CEILING),
        ];
        format!(
            "{{{machine}, \"split\": {{\"workload_sha256\": \"{digest}\"}}, \
             \"condition\": {{\"name\": \"fresh\"}}, \"climbs\": [{{\"load\": \"{}\", \
             \"size\": \"workload\", \"bound\": \"drive\", \
             \"ceiling\": {{\"payload_bytes_per_s\": {CEILING}}}, \"held_rung\": 2, \
             \"least_in_flight\": 64, \"rungs\": [{}]}}]}}",
            self.pattern(),
            rungs.join(", ")
        )
    }

    fn settled(&self, bytes_per_s: u64) -> String {
        let share = self.point_share.unwrap_or(1.0);
        let ceiling = (CEILING as f64 * share).round() as u64 * self.drives;
        let burst = match (self.metric, self.load) {
            ("fill", "saturation") => {
                format!("\"burst_s\": null, \"burst_bytes\": {}", 20 * ceiling)
            }
            _ => "\"burst_s\": 20, \"burst_bytes\": null".to_owned(),
        };
        format!(
            "\"settled\": {{{burst}, \"begin_us\": 25000000, \"payload_bytes_per_s\": {bytes_per_s}, \
             \"bytes_per_s\": {bytes_per_s}}}"
        )
    }

    fn length(&self) -> String {
        match (self.metric, self.load) {
            ("fill", "saturation") => format!("{{\"bytes\": {}}}", 1000 * OBJECT),
            ("hit", "saturation") => "{\"seconds\": 40}".to_owned(),
            _ => "{\"seconds\": 30}".to_owned(),
        }
    }

    fn point(&self, share: f64, sizes: &str, paced: bool) -> String {
        let digest = sha256::hex(sizes.as_bytes());
        let rate = self.requests_per_s();
        let (pacing, payload) = match paced {
            true => (format!("{{\"asked_per_s\": {rate}}}"), rate * OBJECT),
            false => ("null".to_owned(), (CEILING as f64 * share).round() as u64),
        };
        let requests = payload / OBJECT;
        let side = "{\"p90_ns\": 500000, \"p99_ns\": 1000000}";
        let rungs = (0..self.drives).map(|at| {
            format!(
                "{{\"road\": \"kernel\", \"serial\": \"DRIVE{at}\", \"load\": \"{}\", \
                 \"depth\": 32, \"queues\": 2, \"pacing\": {pacing}, \
                 \"requests_per_s\": {requests}, \"bytes_per_s\": {payload}, \
                 \"payload_bytes_per_s\": {payload}, \"read\": {side}, \"write\": {side}, \
                 \"parts\": [{{\"size\": {OBJECT}, \"read\": {side}, \"write\": {side}}}]}}",
                self.pattern()
            )
        });
        let rungs = rungs.collect::<Vec<_>>().join(", ");
        format!(
            "{{{}, \"split\": {{\"workload_sha256\": \"{digest}\"}}, \"length\": {}, {}, \
             \"rungs\": [{rungs}]}}",
            self.machine(),
            self.length(),
            self.settled(payload * self.drives)
        )
    }

    fn host(&self, at: usize, workload: &str) -> String {
        let digest = sha256::hex(workload.as_bytes());
        let total = (CEILING as f64 * self.rates[at]).round() as u64;
        let owners = (0..self.drives).map(|at| {
            format!(
                "{{\"serial\": \"DRIVE{at}\", \"namespace\": \"nvme{at}n1\", \
                 \"shape_selected\": true, \"queue\": {{\"pairs_requested\": 2, \"pairs\": 2}}}}"
            )
        });
        let shares = (0..self.drives)
            .map(|at| format!("{{\"serial\": \"DRIVE{at}\", \"bytes_per_s\": {total}}}"));
        let shares = shares.collect::<Vec<_>>().join(", ");
        let us = |base: f64| (base * self.latencies[at]).round() as u64;
        let ranks = format!(
            "{{\"p90\": {{\"value\": {}}}, \"p99\": {{\"value\": {}}}}}",
            us(500.0),
            us(1000.0)
        );
        let split = format!("{{\"submit_us\": {ranks}, \"intended_us\": {ranks}}}");
        let split = format!(
            "\"latency\": {{\"hits\": {split}, \"large_hits\": {split}, \"fills\": {split}}}, "
        );
        let phase = |name: &str, more: &str| {
            format!(
                "{{\"phase\": \"{name}\", \"begin_us\": 5000000, \"end_us\": 35000000, {more}\
                 \"owners\": [{shares}], \"requests\": {{\"all\": 100000, \"refused\": 0, \
                 \"failed\": 0}}, {}}}",
                self.settled(total * self.drives)
            )
        };
        let phases = [
            phase("load", ""),
            phase("steady", &split),
            phase("saturation", ""),
        ];
        let rate = (self.requests_per_s() * self.drives * 30) as f64;
        format!(
            "{{\"form\": 1, \"instance_type\": \"i9g.24xlarge\", \"boot_id\": \"boot-1\", \
             \"seed\": 6, \"bytes\": {SPAN}, \"commit\": \"{}\", \"executable_sha256\": \"{}\", \
             \"workload_sha256\": \"{digest}\", \"shape\": {{\"read_ops\": 64}}, \
             \"compare\": \"edges\", \"clock\": \"trusted\", \"journal\": \"closed\", \
             \"run_phases\": [\"load\", \"steady\", \"saturation\"], \
             \"owners\": [{}], \"phases\": [{}], \"latency\": {{\"count\": {}}}, \
             \"refusal\": null, \"exit\": 0}}",
            self.commit,
            sha256::hex(self.commit.as_bytes()),
            owners.collect::<Vec<_>>().join(", "),
            phases.join(", "),
            (rate * self.rates[at]).round() as u64
        )
    }
}

impl Case {
    fn new(series: &[Made]) -> Case {
        let scratch = Scratch::within(scratch_root(), "measure-share");
        let named = series.iter().enumerate();
        let named = named.map(|(at, made)| {
            let dir = scratch.0.join(format!("series-{at}"));
            fs::create_dir(&dir).expect("the series' directory is made");
            let file = |name: &str, text: String| {
                let text = (made.edit)(name, text);
                fs::write(dir.join(name), &text).expect("the record is written");
                let digest = sha256::hex(text.as_bytes());
                let named = format!("{{\"file\": \"{name}\", \"sha256\": \"{digest}\"}}");
                (text, named)
            };
            let (sizes, sizes_file) = file("sizes", made.workload(1_200));
            let (workload, workload_file) = file("workload", made.workload(made.requests_per_s()));
            let sweeps =
                (0..made.drives).map(|at| file(&format!("sweep-{at}"), made.sweep(at, &sizes)).1);
            let sweeps = sweeps.collect::<Vec<_>>().join(", ");
            let mut clock = 1_000_000_u64;
            let mut side = |record: String, condition: String, more: &str| {
                let (made, released) = (clock, clock + 60_000_000);
                clock += 200_000_000;
                format!(
                    "{{\"record\": {record}, \"condition\": {condition}, \
                     \"conditioned_us\": {made}, \"released_us\": {released}, \
                     \"first_us\": {}{more}}}",
                    released + 900
                )
            };
            let state = || {
                format!(
                    "{{{}, \"condition\": {{\"name\": \"fresh\"}}}}",
                    made.machine()
                )
            };
            let point = made.point_share.map(|share| {
                let record = file("ceiling-point", made.point(share, &sizes, false)).1;
                side(record, file("ceiling-state", state()).1, "")
            });
            let paced = made.load != "saturation";
            let raw_share = made.point_share.unwrap_or(1.0);
            let pairs = (0..made.rates.len()).map(|at| {
                let raw = made.point(raw_share, &sizes, paced);
                let raw = file(&format!("raw-{at}"), raw).1;
                let raw_state = file(&format!("raw-state-{at}"), state()).1;
                let host = file(&format!("cache-{at}"), made.host(at, &workload)).1;
                let host_state = file(&format!("cache-state-{at}"), state()).1;
                let (word, phase) = match made.metric {
                    "fill" => ("FILL-BUSY", "load"),
                    _ => ("BUSY", "saturation"),
                };
                let busy = format!(
                    ", \"busy\": [\"{word} {{\\\"phase\\\":\\\"{phase}\\\",\
                     \\\"busy_ns\\\":36000000000,\\\"span_us\\\":40000000}}\"]"
                );
                let first = if at % 2 == 0 { "raw" } else { "cache" };
                let (raw, cache) = if at % 2 == 0 {
                    let raw = side(raw, raw_state, "");
                    (raw, side(host, host_state, &busy))
                } else {
                    let cache = side(host, host_state, &busy);
                    (side(raw, raw_state, ""), cache)
                };
                format!("{{\"first\": \"{first}\", \"raw\": {raw}, \"cache\": {cache}}}")
            });
            let pairs = pairs.collect::<Vec<_>>();
            let text = format!(
                "{{\"form\": 1, \"metric\": \"{}\", \"load\": \"{}\", \"burst_s\": 20, \
                 \"condition\": \"fresh\", \
                 \"build\": {{\"commit\": \"{}\", \"executable_sha256\": \"{}\"}}, \
                 \"workload\": {workload_file}, \"sizes\": {sizes_file}, \
                 \"ceiling\": {{\"sweeps\": [{sweeps}], \"point\": {}}}, \"pairs_set\": {}, \
                 \"pairs\": [{}]}}",
                made.metric,
                made.load,
                made.commit,
                sha256::hex(made.commit.as_bytes()),
                point.unwrap_or("null".to_owned()),
                pairs.len(),
                pairs.join(", ")
            );
            let path = dir.join("series");
            fs::write(&path, (made.edit)("series", text)).expect("the series is written");
            path
        });
        let named = named.collect();
        Case { scratch, named }
    }

    fn run(&self) -> (Option<i32>, String, String, Value) {
        let record = self.scratch.0.join("share-record");
        let mut command = Command::new(BINARY);
        command.arg(package().join("../.."));
        command.args(["measure-host", "share"]);
        for path in &self.named {
            command.arg("--series").arg(path);
        }
        command.arg("--record").arg(&record);
        let output = crate::restart::bounded(command, Duration::from_secs(120));
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
        let record = fs::read(record).expect("the record stands");
        let record = parse(&record).expect("the record is one JSON value");
        let (out, err) = (text(output.stdout), text(output.stderr));
        (output.status.code(), out, err, record)
    }
}

fn at<'v>(value: &'v Value, path: &str) -> &'v Value {
    path.split('.').fold(value, |value, key| match value {
        Value::Object(held) => {
            let found = held.iter().find(|(name, _)| name == key);
            &found.unwrap_or_else(|| panic!("no {key} of {path}")).1
        }
        Value::Array(items) => &items[key.parse::<usize>().expect("an index")],
        _ => panic!("{path} leads through no container"),
    })
}

fn said(value: &Value, path: &str) -> String {
    match at(value, path) {
        Value::Text(text) | Value::Decimal(text) => text.clone(),
        Value::Integer(number) => number.to_string(),
        Value::Null => "null".to_owned(),
        other => panic!("{path} is {other:?}"),
    }
}

fn judged(series: &[Made]) -> (String, Value) {
    let (code, out, err, record) = Case::new(series).run();
    assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
    let Value::Array(rows) = at(&record, "rows") else {
        panic!("the rows are no list");
    };
    let lines: Vec<_> = out
        .lines()
        .map(|line| line.strip_prefix("SHARE "))
        .collect();
    let lines = lines
        .into_iter()
        .map(|line| parse(line.expect("a SHARE line").as_bytes()));
    let lines: Vec<_> = lines.map(|line| line.expect("one object")).collect();
    assert_eq!(&lines, rows);
    (out, record)
}

fn stated(record: &Value, rows: &[(&str, &str)]) {
    for (path, text) in rows {
        assert_eq!(said(record, path), *text, "{path}");
    }
}

fn refused(word: &str, reasons: &[&str], series: &[Made]) {
    let (code, out, err, record) = Case::new(series).run();
    assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
    assert!(
        err.starts_with(&format!("measure-host: {word}: ")),
        "{word}: {err}"
    );
    for reason in reasons {
        assert!(err.contains(reason), "{reason}: {err}");
    }
    assert_eq!(said(&record, "refusal.word"), word);
    assert_eq!(*at(&record, "rows"), Value::Array(Vec::new()));
}

fn edited(metric: &'static str, load: &'static str, edit: Edit) -> [Made; 1] {
    [Made {
        edit,
        ..made(metric, load)
    }]
}

fn states(record: &Value, row: usize, build: usize) -> Vec<String> {
    match at(record, &format!("rows.{row}.builds.{build}.states")) {
        Value::Object(held) => held
            .iter()
            .map(|(_, state)| match state {
                Value::Text(state) => state.clone(),
                other => panic!("a state is {other:?}"),
            })
            .collect(),
        other => panic!("the states are {other:?}"),
    }
}

#[test]
fn ten_pairs_give_the_ratio_the_bound_and_the_share_worked_by_hand() {
    let series = Made {
        rates: SPREAD.to_vec(),
        ..made("hit", "saturation")
    };
    let (_, record) = judged(&[series]);
    let row = "rows.0.builds.0";
    for (name, digits) in [
        ("ratio", "0.9258"),
        ("bound", "0.9130"),
        ("share", "0.9258"),
    ] {
        let value = said(&record, &format!("{row}.{name}"));
        let value: f64 = value.parse().expect("a number");
        assert_eq!(format!("{value:.4}"), digits, "{name}");
    }
    assert_eq!(states(&record, 0, 0), ["met", "missed"]);
    stated(
        &record,
        &[
            ("rows.0.row", "hit.saturation.rate"),
            ("rows.0.builds.0.limit", "owner-thread"),
            ("rows.0.builds.0.one_queue_bytes_per_s", "4500000000"),
            ("rows.0.builds.0.journal", "closed"),
            ("series.0.compare", "edges"),
            ("series.0.clock", "trusted"),
            ("series.0.run_phases", "[load, steady, saturation]"),
            ("series.0.population", "1000"),
            ("series.0.burst_s", "20"),
            ("series.0.rung", "depth 32 on 2 queues"),
            ("series.0.pairs", "10"),
        ],
    );
}

#[test]
fn a_cache_at_a_third_of_the_raw_rate_reads_missed_in_rate_and_delivered_with_no_void() {
    let third = |load| Made {
        rates: vec![1.0 / 3.0; 10],
        ..made("hit", load)
    };
    let (_, record) = judged(&[third("saturation"), third("half")]);
    assert_eq!(states(&record, 0, 0), ["missed", "missed"]);
    assert_eq!(states(&record, 1, 0), ["missed", "missed"]);
    stated(
        &record,
        &[
            ("rows.0.builds.0.voids", "0"),
            ("rows.1.row", "hit.half.delivered"),
            ("rows.1.builds.0.ratio", "0.333333"),
            ("rows.1.builds.0.voids", "0"),
            ("rows.1.builds.0.limit", "owner-thread"),
            ("rows.2.row", "hit.half.p90"),
            ("rows.4.row", "hit.half.large-p99"),
        ],
    );
}

#[test]
fn a_rate_at_its_bar_is_met_and_one_part_in_ten_thousand_below_is_not() {
    let level = |rate: f64| {
        let series = Made {
            rates: vec![rate; 10],
            ..made("hit", "saturation")
        };
        states(&judged(&[series]).1, 0, 0)
    };
    assert_eq!(level(0.90), ["met", "missed"]);
    assert_eq!(level(0.8999), ["missed", "missed"]);
    assert_eq!(level(0.95), ["met", "met"]);
}

#[test]
fn a_p99_of_ratio_1_05_whose_upper_bound_is_1_12_reads_undecided() {
    let series = Made {
        latencies: [1.167, 0.945].repeat(5),
        ..made("fill", "half")
    };
    let (_, record) = judged(&[series]);
    stated(
        &record,
        &[
            ("rows.1.row", "fill.half.p99"),
            ("rows.1.builds.0.ratio", "1.050150"),
            ("rows.1.builds.0.bound", "1.120079"),
            ("rows.1.builds.0.limit", "unknown"),
        ],
    );
    assert_eq!(states(&record, 1, 0), ["undecided"]);
}

#[test]
fn two_builds_stand_side_by_side_in_each_row_in_the_order_of_the_call() {
    let next = Made {
        commit: NEXT,
        rates: vec![0.96; 10],
        ..made("mixed", "ninety")
    };
    let first = Made {
        rates: vec![0.80; 10],
        ..made("mixed", "ninety")
    };
    let (out, record) = judged(&[first, next]);
    assert_eq!(out.lines().count(), 3);
    stated(
        &record,
        &[
            ("rows.0.row", "mixed.ninety.delivered"),
            ("rows.0.builds.0.commit", COMMIT),
            ("rows.0.builds.0.ratio", "0.800000"),
            ("rows.0.builds.1.commit", NEXT),
            ("rows.0.builds.1.ratio", "0.960000"),
            ("rows.1.row", "mixed.ninety.hit-p99"),
            ("rows.2.row", "mixed.ninety.fill-p99"),
        ],
    );
    assert_eq!(states(&record, 0, 1), ["met", "met"]);
}

#[test]
fn two_drives_at_0_95_of_their_summed_sweeps_are_judged_against_the_point_over_both() {
    let series = Made {
        drives: 2,
        point_share: Some(0.95),
        rates: vec![0.95; 10],
        ..made("hit", "saturation")
    };
    let (_, record) = judged(std::slice::from_ref(&series));
    stated(
        &record,
        &[
            ("rows.0.builds.0.ratio", "1.000000"),
            ("rows.0.builds.0.share", "1.000000"),
            ("rows.0.builds.0.limit", "drive"),
            ("series.0.ceiling_bytes_per_s", "12451840000"),
        ],
    );
    let alone = Made {
        point_share: None,
        ..series
    };
    refused("ceiling", &["no raw point over them all"], &[alone]);
}

#[test]
fn nine_whole_pairs_give_no_verdict_and_name_the_void() {
    let absent = edited("hit", "saturation", |name, text| {
        let Some((ahead, _)) = text
            .rsplit_once("\"cache\": {")
            .filter(|_| name == "series")
        else {
            return text;
        };
        format!("{ahead}\"cache\": null}}]}}")
    });
    let (_, record) = judged(&absent);
    assert_eq!(states(&record, 0, 0), ["no verdict", "no verdict"]);
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "9"),
            ("rows.0.builds.0.ratio", "null"),
            ("rows.0.builds.0.unjudged", "9 whole pairs, under 10"),
            ("series.0.voids.0.pair", "10"),
            ("series.0.voids.0.word", "absent"),
        ],
    );
}

type Unequal = (&'static str, &'static str, &'static str, Edit);

#[test]
fn each_unequal_setting_of_a_pair_is_refused_with_both_sides_printed() {
    let rows: [Unequal; 11] = [
        ("instance", "i9g.24xlarge", "i9g.8xlarge", |name, text| {
            let own = name == "cache-3" || name == "cache-state-3";
            if own {
                swapped(text, "i9g.24xlarge", "i9g.8xlarge")
            } else {
                text
            }
        }),
        ("boot", "boot-1", "boot-2", |name, text| {
            let own = name == "cache-3" || name == "cache-state-3";
            if own {
                swapped(text, "boot-1", "boot-2")
            } else {
                text
            }
        }),
        (
            "drives",
            "DRIVE0 namespace 1",
            "DRIVE9 namespace 1",
            |name, text| {
                let own = name == "cache-3" || name == "cache-state-3";
                if own {
                    swapped(text, "DRIVE0", "DRIVE9")
                } else {
                    text
                }
            },
        ),
        (
            "drives",
            "DRIVE0 namespace 1",
            "DRIVE0 namespace 2",
            |name, text| {
                if name == "cache-3" {
                    swapped(text, "nvme0n1", "nvme0n2")
                } else {
                    text
                }
            },
        ),
        ("span", "68719476736", "4096", |name, text| {
            if name == "cache-3" {
                swapped(text, "\"bytes\": 68719476736", "\"bytes\": 4096")
            } else {
                text
            }
        }),
        (
            "condition",
            "condition: fresh",
            "condition: preconditioned",
            |name, text| {
                if name == "cache-state-3" {
                    swapped(text, "fresh", "preconditioned")
                } else {
                    text
                }
            },
        ),
        (
            "mix and pattern",
            "sequential-write",
            "a miss share of 0.5",
            |name, text| {
                if name == "workload" {
                    swapped(text, "0.999999", "0.5")
                } else {
                    text
                }
            },
        ),
        (
            "mix and pattern",
            "sequential-write",
            "random-write",
            |name, text| {
                if name == "raw-3" {
                    swapped(text, "sequential-write", "random-write")
                } else {
                    text
                }
            },
        ),
        (
            "sizes",
            "objects of [65536] bytes",
            "objects of [65536] bytes at weights [2]",
            |name, text| {
                if name == "workload" {
                    swapped(text, "\"weights\": [1]", "\"weights\": [2]")
                } else {
                    text
                }
            },
        ),
        (
            "offered rate",
            "50000 requests a second",
            "49000 requests a second",
            |name, text| {
                if name == "raw-3" {
                    swapped(text, "\"asked_per_s\": 50000", "\"asked_per_s\": 49000")
                } else {
                    text
                }
            },
        ),
        (
            "planned length",
            "30 seconds",
            "31 seconds",
            |name, text| {
                if name == "raw-3" {
                    swapped(text, "\"seconds\": 30", "\"seconds\": 31")
                } else {
                    text
                }
            },
        ),
    ];
    for (name, one, other, edit) in rows {
        let differ = format!("the settings differ in {name}: ");
        refused(
            "unlike",
            &[&differ, one, other],
            &edited("fill", "half", edit),
        );
    }
    let bytes = edited("fill", "saturation", |name, text| match name {
        "raw-3" => swapped(text, "\"bytes\": 65536000}", "\"bytes\": 65536001}"),
        _ => text,
    });
    let reasons = ["planned length", "65536000 bytes", "65536001 bytes"];
    refused("unlike", &reasons, &bytes);
    let ahead = edited("hit", "saturation", |name, text| match name {
        "raw-3" => swapped(text, "\"burst_s\": 20", "\"burst_s\": 5"),
        _ => text,
    });
    let reasons = [
        "burst left out",
        "burst left out: 20 seconds",
        "burst left out: 5 seconds",
    ];
    refused("unlike", &reasons, &ahead);
    let shape = edited("hit", "saturation", |name, text| match name {
        "raw-3" => swapped(text, "\"queues\": 2", "\"queues\": 4"),
        _ => text,
    });
    let reasons = ["rung", "depth 32 on 2 queues", "depth 32 on 4 queues"];
    refused("unlike", &reasons, &shape);
}

#[test]
fn a_drive_more_on_one_side_two_roads_and_a_second_build_or_shape_in_one_series_are_refused() {
    let one = Made {
        drives: 2,
        point_share: Some(1.0),
        edit: |name, text| match name {
            "cache-3" => {
                let (ahead, behind) = text
                    .split_once(", {\"serial\": \"DRIVE1\", \"namespace\"")
                    .expect("two owners");
                let (_, behind) = behind.split_once("}}").expect("the owner's end");
                format!("{ahead}{behind}")
            }
            _ => text,
        },
        ..made("hit", "saturation")
    };
    let reasons = ["count of drives: 2", "count of drives: 1"];
    refused("unlike", &reasons, &[one]);
    let road: Edit = |name, text| match name {
        "raw-3" => swapped(text, "\"road\": \"kernel\"", "\"road\": \"spdk\""),
        _ => text,
    };
    refused(
        "unlike",
        &["road: kernel", "road: spdk"],
        &edited("hit", "half", road),
    );
    let roads = Made {
        drives: 2,
        point_share: Some(1.0),
        edit: |name, text| match name {
            "sweep-1" => swapped(text, "\"road\": \"kernel\"", "\"road\": \"spdk\""),
            _ => text,
        },
        ..made("hit", "saturation")
    };
    refused("unlike", &["road: kernel", "road: spdk"], &[roads]);
    let build: Edit = |name, text| match name {
        "cache-3" => swapped(text, COMMIT, NEXT),
        _ => text,
    };
    refused("unlike", &[COMMIT, NEXT], &edited("hit", "half", build));
    for (name, edit) in [
        (
            "shape",
            (|name, text| match name {
                "cache-3" => swapped(text, "\"read_ops\": 64", "\"read_ops\": 32"),
                _ => text,
            }) as Edit,
        ),
        ("compare", |name, text| match name {
            "cache-3" => swapped(text, "\"edges\"", "\"whole\""),
            _ => text,
        }),
        ("queue pairs", |name, text| match name {
            "cache-3" => swapped(text, "\"pairs\": 2", "\"pairs\": 1"),
            _ => text,
        }),
        ("shape selected", |name, text| match name {
            "cache-3" => swapped(
                text,
                "\"shape_selected\": true",
                "\"shape_selected\": false",
            ),
            _ => text,
        }),
        ("clock", |name, text| match name {
            "cache-3" => swapped(text, "\"trusted\"", "\"shipped\""),
            _ => text,
        }),
        ("journal", |name, text| match name {
            "cache-3" => swapped(text, "\"closed\"", "\"open\""),
            _ => text,
        }),
        ("phases", |name, text| match name {
            "cache-3" => swapped(text, "[\"load\", \"steady\"", "[\"load\", \"refill\""),
            _ => text,
        }),
    ] {
        let differ = format!("the settings differ in {name}: ");
        refused("unlike", &[&differ], &edited("hit", "half", edit));
    }
}

#[test]
fn a_ceiling_of_another_boot_unsettled_or_of_other_drives_is_refused() {
    let boot: Edit = |name, text| match name {
        "sweep-0" => swapped(text, "boot-1", "boot-0"),
        _ => text,
    };
    refused(
        "unlike",
        &["boot-0", "boot-1"],
        &edited("hit", "half", boot),
    );
    let later = Made {
        point_share: Some(1.0),
        edit: boot,
        ..made("hit", "saturation")
    };
    judged(&[later]);
    let open: Edit = |name, text| match name {
        "sweep-0" => swapped(text, "\"bound\": \"drive\"", "\"bound\": \"unsettled\""),
        _ => text,
    };
    refused(
        "ceiling",
        &["reads unsettled"],
        &edited("hit", "half", open),
    );
    let other = Made {
        drives: 2,
        point_share: Some(1.0),
        edit: |name, text| match name {
            "sweep-1" => swapped(text, "DRIVE1", "DRIVE7"),
            _ => text,
        },
        ..made("hit", "saturation")
    };
    refused("ceiling", &["DRIVE7", "DRIVE1"], &[other]);
    let offered: Edit = |name, text| match name.split_once('-') {
        Some(("raw", at)) if !at.starts_with("state") => {
            swapped(text, "\"asked_per_s\": 50000", "\"asked_per_s\": 60000")
        }
        _ if name == "workload" => swapped(text, "50000", "60000"),
        _ => text,
    };
    refused(
        "unlike",
        &["3932160000", "3276800000"],
        &edited("hit", "half", offered),
    );
}

#[test]
fn a_condition_a_count_an_order_a_digest_and_a_volatile_write_cache_are_refused_by_their_words() {
    let sustained: Edit = |name, text| match name {
        "series" => swapped(
            text,
            "\"condition\": \"fresh\"",
            "\"condition\": \"sustained\"",
        ),
        _ => text,
    };
    refused(
        "condition",
        &["sustained"],
        &edited("hit", "half", sustained),
    );
    let set: Edit = |name, text| match name {
        "series" => swapped(text, "\"pairs_set\": 10", "\"pairs_set\": 12"),
        _ => text,
    };
    refused(
        "count",
        &["10 pairs", "12 were set"],
        &edited("hit", "half", set),
    );
    let nine = Made {
        rates: vec![1.0; 9],
        ..made("hit", "half")
    };
    refused("count", &["9 pairs"], &[nine]);
    let first: Edit = |name, text| match name {
        "series" => swapped(text, "\"first\": \"cache\"", "\"first\": \"raw\""),
        _ => text,
    };
    refused("order", &["pair 2"], &edited("hit", "half", first));
    let early: Edit = |name, text| match name {
        "series" => swapped(
            text,
            "\"released_us\": 661000000",
            "\"released_us\": 600000000",
        ),
        _ => text,
    };
    refused(
        "order",
        &["pair 2", "[601000000, 600000000, 661000900]"],
        &edited("hit", "half", early),
    );
    let volatile: Edit = |_, text| text.replace("write through", "write back");
    refused(
        "volatile",
        &["write back"],
        &edited("fill", "half", volatile),
    );
    judged(&edited("hit", "half", volatile));
    let digest: Edit = |name, text| match name {
        "series" => {
            let (ahead, behind) = text.split_once("raw-3\", \"sha256\": \"").expect("raw-3");
            format!(
                "{ahead}raw-3\", \"sha256\": \"{}{}",
                "0".repeat(64),
                &behind[64..]
            )
        }
        _ => text,
    };
    refused(
        "unread",
        &["raw-3", "SHA-256"],
        &edited("hit", "half", digest),
    );
    let outside: Edit = |name, text| match name {
        "series" => swapped(
            text,
            "\"file\": \"raw-3\"",
            "\"file\": \"../series-0/raw-3\"",
        ),
        _ => text,
    };
    refused("unread", &["outside"], &edited("hit", "half", outside));
}

#[test]
fn each_planted_fault_of_a_run_voids_its_pair_by_name() {
    let rows: [(&str, Edit); 9] = [
        ("idle", |name, text| match name {
            "raw-3" => swapped(
                text,
                "\"load\": \"random-read\"",
                "\"load\": \"random-read\"",
            )
            .replacen("\"bytes_per_s\": 6553600000", "\"bytes_per_s\": 1000", 1),
            _ => text,
        }),
        ("generator", |name, text| match name {
            "cache-3" => refusal(text, "generator"),
            _ => text,
        }),
        ("doubled", |name, text| match name {
            "cache-3" => refusal(text, "doubled"),
            _ => text,
        }),
        ("stale", |name, text| match name {
            "cache-3" => refusal(text, "stale"),
            _ => text,
        }),
        ("cut", |name, text| match name {
            "raw-3" => {
                let text = swapped(text, "\"exit\": 0", "\"exit\": 1");
                swapped(text, "\"refusal\": null", "\"refusal\": \"the limit\"")
            }
            _ => text,
        }),
        ("failed", |name, text| match name {
            "cache-3" => swapped(
                text,
                "\"refused\": 0, \"failed\": 0",
                "\"refused\": 60, \"failed\": 41",
            ),
            _ => text,
        }),
        ("short", |name, text| match name {
            "cache-3" => {
                let (ahead, _) = text.rsplit_once("\"settled\"").expect("the settled rate");
                let (_, behind) = text
                    .rsplit_once("}], \"latency\"")
                    .expect("the phases' end");
                format!("{ahead}\"settled\": null}}], \"latency\"{behind}")
            }
            _ => text,
        }),
        ("band", |name, text| match name {
            "raw-3" => swapped(
                text,
                "\"payload_bytes_per_s\": 13107200000",
                "\"payload_bytes_per_s\": 15204352000",
            ),
            _ => text,
        }),
        ("late", |name, text| match name {
            "series" => {
                let own = "\"released_us\": 661000000";
                swapped(text, own, "\"released_us\": 662000001")
                    .replace("\"first_us\": 661000900", "\"first_us\": 662000901")
            }
            _ => text,
        }),
    ];
    for (word, edit) in rows {
        let series = Made {
            drives: 2,
            point_share: Some(1.0),
            edit,
            ..made("hit", "saturation")
        };
        let (_, record) = judged(&[series]);
        let voids = at(&record, "series.0.voids");
        assert!(
            matches!(voids, Value::Array(voids) if voids.len() == 1),
            "{word}: {voids:?}"
        );
        assert_eq!(said(&record, "series.0.voids.0.word"), word);
    }
}

fn refusal(text: String, word: &str) -> String {
    let text = swapped(text, "\"exit\": 0", "\"exit\": 1");
    let stated = format!("\"refusal\": {{\"word\": \"{word}\", \"reason\": \"made\"}}");
    swapped(text, "\"refusal\": null", &stated)
}

#[test]
fn two_pairs_void_by_the_cache_s_own_failures_or_a_raw_mean_off_the_ceiling_give_no_verdict() {
    let failing: Edit = |name, text| match name {
        "cache-3" | "cache-4" => swapped(text, "\"failed\": 0", "\"failed\": 101"),
        _ => text,
    };
    let one: Edit = |name, text| match name {
        "cache-3" => swapped(text, "\"failed\": 0", "\"failed\": 101"),
        _ => text,
    };
    let twelve = |edit| Made {
        rates: vec![1.0; 12],
        latencies: vec![1.0; 12],
        edit,
        ..made("hit", "half")
    };
    assert_eq!(states(&judged(&[twelve(one)]).1, 0, 0), ["met", "met"]);
    let (_, record) = judged(&[twelve(failing)]);
    assert_eq!(states(&record, 0, 0), ["no verdict", "no verdict"]);
    let why = said(&record, "rows.0.builds.0.unjudged");
    assert!(why.contains("the cache's own refusals"), "{why}");
    let low: Edit = |name, text| match name.split_once('-') {
        Some(("raw", at)) if !at.starts_with("state") => swapped(
            text,
            "\"payload_bytes_per_s\": 6553600000",
            "\"payload_bytes_per_s\": 6291456000",
        ),
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "saturation", low));
    let why = said(&record, "rows.0.builds.0.unjudged");
    assert!(why.contains("mean is 0.9600 of the ceiling"), "{why}");
}

#[test]
fn a_raw_side_whose_first_seconds_are_faster_reads_as_an_even_one_does() {
    let fast: Edit = |name, text| match name.split_once('-') {
        Some(("raw", at)) if !at.starts_with("state") => {
            let (ahead, behind) = text.split_once("\"rungs\"").expect("the rungs");
            let behind = swapped(behind.to_owned(), "6553600000", "9830400000");
            format!("{ahead}\"rungs\"{behind}")
        }
        _ => text,
    };
    for metric in ["hit", "fill", "mixed"] {
        let even = Made {
            rates: SPREAD.to_vec(),
            ..made(metric, "saturation")
        };
        let burst = Made {
            edit: fast,
            ..even.clone()
        };
        assert_eq!(judged(&[burst]).0, judged(&[even]).0, "{metric}");
    }
}

#[test]
fn a_fill_leaves_out_the_bytes_that_the_ceiling_moves_in_the_burst_s_seconds() {
    judged(&[made("fill", "saturation")]);
    let less: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"burst_bytes\": 131072000000",
            "\"burst_bytes\": 65536000000",
        ),
        _ => text,
    };
    let reasons = ["131072000000 bytes", "65536000000 bytes"];
    refused("unlike", &reasons, &edited("fill", "saturation", less));
    let short: Edit = |name, text| match name {
        "series" => swapped(text, "\"burst_s\": 20", "\"burst_s\": 4"),
        _ => text,
    };
    refused("unread", &["under 5"], &edited("hit", "saturation", short));
}

#[test]
fn a_call_holds_the_loads_of_two_builds_once_each_and_the_record_names_what_a_series_ran() {
    let next = Made {
        commit: NEXT,
        ..made("mixed", "ninety")
    };
    let (_, record) = judged(&[
        made("mixed", "ninety"),
        next.clone(),
        made("mixed", "saturation"),
    ]);
    for (path, text) in [
        ("series.0.commit", COMMIT),
        ("series.1.commit", NEXT),
        ("series.2.load", "saturation"),
        ("series.0.population", "1000"),
        ("series.0.shape", "(read_ops 64)"),
        ("series.0.compare", "edges"),
        ("series.0.journal", "closed"),
        ("series.0.queue_pairs", "2"),
        ("series.0.shape_selected", "true"),
        ("series.0.run_phases", "[load, steady, saturation]"),
        ("series.0.pairs_set", "10"),
    ] {
        assert_eq!(said(&record, path), text, "{path}");
    }
    refused("doubled", &["load and build"], &[next.clone(), next]);
    let third = Made {
        commit: "0000000000000000000000000000000000000000",
        ..made("mixed", "half")
    };
    let calls = [
        made("mixed", "half"),
        Made {
            commit: NEXT,
            ..made("mixed", "half")
        },
        third,
    ];
    refused("doubled", &["third build"], &calls);
}

#[test]
fn a_side_that_was_cut_is_compared_with_none() {
    judged(&edited("hit", "half", |name, text| match name {
        "raw-3" => {
            let text = swapped(text, "\"exit\": 0", "\"exit\": 1");
            swapped(text, "boot-1", "boot-2")
        }
        _ => text,
    }));
}

#[test]
fn a_pair_whose_clock_alone_reads_untrusted_does_not_refuse_the_series() {
    judged(&edited("hit", "half", |name, text| match name {
        "cache-0" => swapped(text, "\"trusted\"", "\"segment-untrusted\""),
        _ => text,
    }));
    judged(&edited("hit", "half", |_, text| {
        text.replace("\"trusted\"", "\"segment-untrusted\"")
    }));
}

#[test]
fn a_met_bar_of_a_scripted_clock_or_an_unselected_shape_reads_of_a_trial() {
    let clock: Edit = |_, text| text.replace("\"trusted\"", "\"scripted\"");
    let shape: Edit =
        |_, text| text.replace("\"shape_selected\": true", "\"shape_selected\": false");
    for edit in [clock, shape] {
        let (_, record) = judged(&edited("hit", "saturation", edit));
        assert_eq!(states(&record, 0, 0), ["met, of a trial"; 2]);
    }
    let slow = Made {
        rates: vec![0.5; 10],
        edit: clock,
        ..made("hit", "saturation")
    };
    assert_eq!(states(&judged(&[slow]).1, 0, 0), ["missed", "missed"]);
}

#[test]
fn a_row_states_its_queue_pairs_its_counted_seconds_and_a_busy_line_that_no_owner_printed() {
    let (_, record) = judged(&[made("hit", "saturation")]);
    stated(
        &record,
        &[
            ("rows.0.builds.0.queue_pairs", "2"),
            ("rows.0.builds.0.queue_pairs_requested", "2"),
            ("rows.0.builds.0.shape_selected", "true"),
            ("rows.0.builds.0.clock", "trusted"),
            ("rows.0.builds.0.counted_s", "10.000000"),
            ("rows.0.builds.0.population", "1000"),
        ],
    );
    let quiet: Edit = |name, text| match name {
        "series" => {
            let (ahead, behind) = text.split_once("\"busy\": [").expect("a line");
            let (_, behind) = behind.split_once("\"]").expect("its end");
            format!(
                "{ahead}\"busy\": [{behind}",
                behind = format_args!("]{behind}")
            )
        }
        _ => text,
    };
    let slow = Made {
        rates: vec![0.9; 10],
        edit: quiet,
        ..made("hit", "saturation")
    };
    let (_, record) = judged(&[slow]);
    stated(&record, &[("rows.0.builds.0.limit", "unstated")]);
}

#[test]
fn an_untrusted_clock_voids_its_own_pair_alone() {
    let one: Edit = |name, text| match name {
        "cache-3" => swapped(text, "\"trusted\"", "\"segment-untrusted\""),
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "saturation", one));
    stated(
        &record,
        &[
            ("series.0.voids.0.pair", "4"),
            ("series.0.voids.0.word", "segment-untrusted"),
            ("rows.0.builds.0.pairs", "9"),
        ],
    );
    let each: Edit = |_, text| text.replace("\"trusted\"", "\"segment-untrusted\"");
    let (_, record) = judged(&edited("hit", "saturation", each));
    stated(&record, &[("rows.0.builds.0.pairs", "10")]);
}

#[test]
fn a_first_request_up_to_ten_seconds_behind_its_release_leaves_the_side_whole() {
    let opened: Edit = |name, text| match name {
        "series" => swapped(text, "\"first_us\": 661000900", "\"first_us\": 671000000"),
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "saturation", opened));
    stated(&record, &[("rows.0.builds.0.pairs", "10")]);
    let slow: Edit = |name, text| match name {
        "series" => swapped(text, "\"first_us\": 661000900", "\"first_us\": 671000001"),
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "saturation", slow));
    stated(&record, &[("series.0.voids.0.word", "late")]);
}
