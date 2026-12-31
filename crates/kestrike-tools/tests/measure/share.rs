use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::sha256;

use super::{BINARY, package};
use crate::model_links::runs::{UNREAD_WITHIN, unread};
use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const OBJECT: u64 = 65_536;
const CEILING: u64 = 100_000 * OBJECT;
const SPAN: u64 = 64 << 30;
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const NEXT: &str = "89abcdef0123456789abcdef0123456789abcdef";
const LARGE: f64 = 2.0;
const WRITES: f64 = 3.0;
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
    raw_first: fn(usize) -> bool,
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
        raw_first: |at| at % 2 == 0,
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

    fn machine(&self, word: &str) -> String {
        let drives = (0..self.drives).map(|at| {
            format!(
                "{{\"serial\": \"DRIVE{at}\", \"nsid\": 1, \"processor_queues\": [[8, 9], [9, 10], [10, 11], [11, 12]], \"write_cache\": \"write through\", \
                 \"span_bytes\": {SPAN}}}"
            )
        });
        let drives = drives.collect::<Vec<_>>().join(", ");
        format!(
            "\"form\": 1, \"word\": \"{word}\", \"instance_type\": \"i9g.24xlarge\", \
             \"boot_id\": \"boot-1\", \"drives\": [{drives}], \"refusal\": null, \"exit\": 0"
        )
    }

    /// `driven` states no figures of a direction that the metric does not drive, as the raw side's record does.
    fn driven(&self, [read, write]: [String; 2]) -> String {
        let none = || "null".to_owned();
        let [read, write] = match self.metric {
            "hit" => [read, none()],
            "fill" => [none(), write],
            _ => [read, write],
        };
        format!("\"read\": {read}, \"write\": {write}")
    }

    fn sweep(&self, drive: u64, sizes: &str) -> String {
        let machine = Made {
            drives: 1,
            ..self.clone()
        }
        .machine("sweep");
        let machine = machine.replace("DRIVE0", &format!("DRIVE{drive}"));
        let machine = swapped(
            machine,
            "\"refusal\": null, \"exit\": 0",
            "\"refusal\": \"1 climbs read unsettled and hold no ceiling\", \"exit\": 1",
        );
        let digest = sha256::hex(sizes.as_bytes());
        let rung = |depth: u64, queues: u64, rate: u64| {
            // A rung of one job can stand in a record from before a rung stated its shortest queue's time.
            let shortest = match queues {
                1 => "",
                _ => "\"shortest_queue_ms\": 10000, ",
            };
            let own = self.driven([(); 2].map(|()| "{\"ran_ms\": 10000}".to_owned()));
            format!(
                "{{{shortest}{own}, \"parts\": [{{\"size\": \"workload\"}}], \"road\": \"spdk\", \
                 \"serial\": \"DRIVE{drive}\", \"load_ahead_s\": 20, \
                 \"depth\": {depth}, \"queues\": {queues}, \
                 \"payload_bytes_per_s\": {rate}}}"
            )
        };
        let rungs = [
            rung(16, 1, 4_000_000_000),
            rung(32, 1, 4_500_000_000),
            rung(32, 2, CEILING),
        ];
        let other = |load: &str, size: &str, bound: &str| {
            format!(
                "{{\"load\": \"{load}\", \"size\": {size}, \"bound\": \"{bound}\", \"ceiling\": \
                 {{\"payload_bytes_per_s\": 1000}}, \"held_rung\": 0, \"least_in_flight\": 9000, \
                 \"rungs\": [{}]}}",
                rung(256, 1, 1000)
            )
        };
        let mut climbs = vec![other(self.pattern(), "8192", "unsettled")];
        let loads = ["random-read", "sequential-write", "mixed-95-5"].into_iter();
        let loads = loads.filter(|load| *load != self.pattern());
        climbs.extend(loads.map(|load| other(load, "\"workload\"", "drive")));
        climbs.push(format!(
            "{{\"load\": \"{}\", \"size\": \"workload\", \"bound\": \"drive\", \
             \"ceiling\": {{\"payload_bytes_per_s\": {CEILING}}}, \"held_rung\": 2, \
             \"least_in_flight\": 64, \"rungs\": [{}]}}",
            self.pattern(),
            rungs.join(", ")
        ));
        format!(
            "{{{machine}, \"split\": {{\"workload_sha256\": \"{digest}\"}}, \
             \"condition\": {{\"name\": \"fresh\"}}, \"climbs\": [{}]}}",
            climbs.join(", ")
        )
    }

    fn burst_bytes(&self) -> u64 {
        let share = self.point_share.unwrap_or(1.0);
        20 * (CEILING as f64 * share).round() as u64
    }

    fn settled(&self, bytes_per_s: u64) -> String {
        let burst = match (self.metric, self.load) {
            ("fill", "saturation") => {
                let bytes = self.burst_bytes() * self.drives;
                format!("\"burst_s\": null, \"burst_bytes\": {bytes}")
            }
            _ => "\"burst_s\": 20, \"burst_bytes\": null".to_owned(),
        };
        format!(
            "\"settled\": {{{burst}, \"begin_us\": 25000000, \"payload_bytes_per_s\": {bytes_per_s}, \
             \"bytes_per_s\": {bytes_per_s}}}"
        )
    }

    fn settled_owners(&self, bytes_per_s: u64, begin_us: u64) -> String {
        let owners = (0..self.drives).map(|at| {
            format!(
                "{{\"serial\": \"DRIVE{at}\", \"bytes\": {}, \"bytes_per_s\": {bytes_per_s}}}",
                bytes_per_s * 10
            )
        });
        let owners = owners.collect::<Vec<_>>().join(", ");
        let settled = self.settled(bytes_per_s * self.drives);
        let bytes = bytes_per_s * self.drives * 10;
        swapped(
            settled,
            "\"begin_us\": 25000000",
            &format!("\"owners\": [{owners}], \"bytes\": {bytes}, \"begin_us\": {begin_us}"),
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
            true => (
                format!("{{\"asked_per_s\": {rate}, \"offered_per_s\": {rate}}}"),
                rate * OBJECT,
            ),
            false => ("null".to_owned(), (CEILING as f64 * share).round() as u64),
        };
        let requests = payload / OBJECT;
        let side = |(times, requests): (f64, u64)| {
            let (most, last) = (500_000.0 * times, 1_000_000.0 * times);
            format!(
                "{{\"ran_ms\": 10000, \"requests\": {requests}, \"p90_ns\": {most:.0}, \
                 \"p99_ns\": {last:.0}}}"
            )
        };
        let (read, written) = match self.metric {
            "mixed" => (9 * requests, requests),
            _ => (10 * requests, 10 * requests),
        };
        let [first, large, write] = [(1.0, read), (LARGE, read), (WRITES, written)].map(side);
        let whole = self.driven([first, write.clone()]);
        let part = self.driven([large, write]);
        let rungs = (0..self.drives).map(|at| {
            format!(
                "{{\"shortest_queue_ms\": 10000, \"road\": \"spdk\", \
                 \"serial\": \"DRIVE{at}\", \"nsid\": 1, \
                 \"load\": \"{}\", \
                 \"depth\": 32, \"queues\": 2, \"pacing\": {pacing}, \
                 \"requests_per_s\": {requests}, \"bytes_per_s\": {payload}, \
                 \"payload_bytes_per_s\": {payload}, {whole}, \
                 \"parts\": [{{\"size\": {OBJECT}, {part}}}]}}",
                self.pattern()
            )
        });
        let rungs = rungs.collect::<Vec<_>>().join(", ");
        let settled = self.settled(payload * self.drives);
        let settled = match paced {
            true => swapped(settled, "\"burst_s\": 20", "\"burst_s\": 0"),
            false => settled,
        };
        format!(
            "{{{}, \"condition\": {{\"name\": \"as-found\"}}, \
             \"split\": {{\"workload_sha256\": \"{digest}\"}}, \"length\": {}, {settled}, \
             \"rungs\": [{rungs}]}}",
            self.machine("point"),
            self.length()
        )
    }

    fn host(&self, at: usize, workload: &str, released_us: u64) -> String {
        let digest = sha256::hex(workload.as_bytes());
        let total = (CEILING as f64 * self.rates[at]).round() as u64;
        let owners = (0..self.drives).map(|at| {
            format!(
                "{{\"serial\": \"DRIVE{at}\", \"namespace\": \"nvme{at}n1\", \
                 \"shape_selected\": true, \"queue\": {{\"pairs_requested\": 2, \"pairs\": 2}}}}"
            )
        });
        let us = |base: f64| (base * self.latencies[at]).round() as u64;
        let rate = (self.requests_per_s() * self.drives * 30) as f64;
        let count = (rate * self.rates[at]).round() as u64;
        let split = |times: f64| {
            let (most, last) = (us(500.0 * times), us(1000.0 * times));
            let ranks =
                format!("{{\"p90\": {{\"value\": {most}}}, \"p99\": {{\"value\": {last}}}}}");
            format!("{{\"count\": {count}, \"submit_us\": {ranks}, \"intended_us\": {ranks}}}")
        };
        let split = format!(
            "\"latency\": {{\"hits\": {}, \"large_hits\": {}, \"fills\": {}}}, ",
            split(1.0),
            split(LARGE),
            split(WRITES)
        );
        let phase = |name: &str, place: u64, more: &str| {
            let begin = released_us + 1_000 + place * 40_000_000;
            let end = begin + 30_000_000;
            let total = match (self.metric, self.load, name) {
                ("hit", "saturation", "saturation") | ("fill", "saturation", "load") => total,
                ("hit" | "fill", "saturation", _) => total / 3,
                (_, _, "steady") => total,
                _ => total / 3,
            };
            let bytes = total * 10 + self.burst_bytes();
            let shares = (0..self.drives).map(|at| {
                format!(
                    "{{\"serial\": \"DRIVE{at}\", \"bytes\": {bytes}, \"bytes_per_s\": {total}}}"
                )
            });
            let shares = shares.collect::<Vec<_>>().join(", ");
            format!(
                "{{\"phase\": \"{name}\", \"begin_us\": {begin}, \"end_us\": {end}, {more}\
                 \"owners\": [{shares}], \"requests\": {{\"all\": 100000, \"refused\": 0, \
                 \"failed\": 0}}, {}}}",
                self.settled_owners(total, begin + 20_000_000)
            )
        };
        let phases = [
            phase("load", 0, ""),
            phase("steady", 1, &split),
            phase("saturation", 2, ""),
        ];
        format!(
            "{{\"form\": 1, \"instance_type\": \"i9g.24xlarge\", \"boot_id\": \"boot-1\", \
             \"seed\": 6, \"bytes\": {SPAN}, \"commit\": \"{}\", \"executable_sha256\": \"{}\", \
             \"workload_sha256\": \"{digest}\", \"shape\": {{\"read_ops\": 64}}, \
             \"compare\": \"edges\", \"clock\": \"segment\", \"journal\": \"closed\", \
             \"fills_in_flight\": 64, \
             \"run_phases\": [\"load\", \"steady\", \"saturation\"], \
             \"owners\": [{}], \"phases\": [{}], \"latency\": {{\"count\": {}}}, \
             \"extent\": {{\"begin_us\": {}, \"end_us\": {}}}, \"refusal\": null, \"exit\": 0}}",
            self.commit,
            sha256::hex(self.commit.as_bytes()),
            owners.collect::<Vec<_>>().join(", "),
            phases.join(", "),
            count,
            released_us + 1_000,
            released_us + 110_001_000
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
                let (load, commit) = (made.load, made.commit);
                let own = format!("{{\"made\": \"{name} of {load} {commit}\", ");
                let text = match name.contains("sizes") || name.contains("workload") {
                    true => text,
                    false => text.replacen('{', &own, 1),
                };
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
            let start = |slot: usize| 1_000_000 + slot as u64 * 200_000_000;
            let side = |slot: usize, record: String, condition: String, more: &str| {
                let (made, released) = (start(slot), start(slot) + 60_000_000);
                format!(
                    "{{\"record\": {record}, \"condition\": {condition}, \
                     \"conditioned_us\": {made}, \"released_us\": {released}, \
                     \"first_us\": {}{more}}}",
                    released + 900
                )
            };
            let state = |slot: usize| {
                format!(
                    "{{{}, \"condition\": {{\"name\": \"fresh\"}}, \"conditioned_us\": {}}}",
                    made.machine("condition"),
                    start(slot)
                )
            };
            let point = made.point_share.map(|share| {
                let began = format!("\"fio_start_us\": {}, \"length\"", start(0) + 60_000_900);
                let record = swapped(made.point(share, &sizes, false), "\"length\"", &began);
                let bytes = made.burst_bytes() * made.drives;
                let record = record.replace(
                    &format!("\"burst_s\": null, \"burst_bytes\": {bytes}"),
                    "\"burst_s\": 20, \"burst_bytes\": null",
                );
                let record = file("ceiling-point", record).1;
                side(0, record, file("ceiling-state", state(0)).1, "")
            });
            let paced = made.load != "saturation";
            let raw_share = made.point_share.unwrap_or(1.0);
            let pairs = (0..made.rates.len()).map(|at| {
                let raw_first = (made.raw_first)(at);
                let slot = 2 * at + usize::from(made.point_share.is_some());
                let (raw_slot, cache_slot) = match raw_first {
                    true => (slot, slot + 1),
                    false => (slot + 1, slot),
                };
                let host = made.host(at, &workload, start(cache_slot) + 60_000_000);
                let host = file(&format!("cache-{at}"), host).1;
                let raw = made.point(raw_share, &sizes, paced);
                let began = start(raw_slot) + 60_000_900;
                let own = format!("\"fio_start_us\": {began}, \"length\"");
                let raw = swapped(raw, "\"length\"", &own);
                let raw = file(&format!("raw-{at}"), raw).1;
                let raw_state = file(&format!("raw-state-{at}"), state(raw_slot)).1;
                let host_state = file(&format!("cache-state-{at}"), state(cache_slot)).1;
                let (word, phase, made_ns) = match made.metric {
                    "fill" => ("FILL-BUSY", "load", ",\\\"made_ns\\\":0"),
                    _ => ("BUSY", "saturation", ""),
                };
                let busy = format!(
                    ", \"busy\": [\"{word} {{\\\"phase\\\":\\\"{phase}\\\",\
                     \\\"busy_ns\\\":36000000000{made_ns},\\\"span_us\\\":40000000}}\"]"
                );
                let first = if raw_first { "raw" } else { "cache" };
                let raw = side(raw_slot, raw, raw_state, "");
                let cache = side(cache_slot, host, host_state, &busy);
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
        let named = self.named.iter();
        let mut words: Vec<&OsStr> = named
            .flat_map(|path| [OsStr::new("--series"), path.as_os_str()])
            .collect();
        words.extend([OsStr::new("--record"), record.as_os_str()]);
        let (code, out, err) = called(&words);
        let text = fs::read(&record).expect("the record stands");
        fs::remove_file(record).expect("the record goes");
        let record = parse(&text).expect("the record is one JSON value");
        (code, out, err, record)
    }
}

fn started(words: &[&OsStr]) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(package().join("../.."));
    command.args(["measure-host", "share"]).args(words);
    command
}

fn called(words: &[&OsStr]) -> (Option<i32>, String, String) {
    let command = started(words);
    let output = crate::restart::bounded(command, Duration::from_secs(120));
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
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
        Value::Bool(held) => held.to_string(),
        Value::Null => "null".to_owned(),
        other => panic!("{path} is {other:?}"),
    }
}

fn judged(series: &[Made]) -> (String, Value) {
    judged_of(&Case::new(series))
}

fn judged_of(case: &Case) -> (String, Value) {
    let (code, out, err, record) = case.run();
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
    refused_of(&Case::new(series), word, reasons);
}

fn refused_of(case: &Case, word: &str, reasons: &[&str]) {
    let (code, out, err, record) = case.run();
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
    let Value::Object(bars) = at(&record, "rows.0.builds.0.states") else {
        panic!("the states are no object");
    };
    let bars: Vec<_> = bars.iter().map(|(bar, _)| bar.as_str()).collect();
    assert_eq!(bars, ["0.90", "0.95"]);
    stated(
        &record,
        &[
            ("rows.0.row", "hit.saturation.rate"),
            ("rows.0.builds.0.limit", "owner-thread"),
            ("rows.0.builds.0.one_queue_bytes_per_s", "4500000000"),
            ("rows.0.builds.0.journal", "closed"),
            ("series.0.compare", "edges"),
            ("series.0.clock", "segment"),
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
            ("rows.1.builds.0.bound", "1.120080"),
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
fn the_slowest_drive_s_climb_gives_the_shape_and_the_rate_on_one_queue() {
    let slower: Edit = |name, text| match name {
        "sweep-1" => {
            let text = text.replace("6553600000", "6553500000");
            swapped(text, "4500000000", "4400000000")
        }
        _ => text,
    };
    let (_, record) = judged(&two("hit", "saturation", slower));
    stated(
        &record,
        &[("rows.0.builds.0.one_queue_bytes_per_s", "4400000000")],
    );
    let shape: Edit = |name, text| match name {
        "sweep-1" => {
            let text = text.replace("6553600000", "6553500000");
            let text = swapped(text, "4500000000", "6553500000");
            text.replace("\"held_rung\": 2", "\"held_rung\": 1")
        }
        _ => text,
    };
    let reasons = ["rung: depth 32 on 1 queues", "rung: depth 32 on 2 queues"];
    refused("unlike", &reasons, &two("hit", "saturation", shape));
    let faster: Edit = |name, text| match name {
        "sweep-1" => {
            let text = text.replace("6553600000", "6553700000");
            let text = swapped(text, "4500000000", "6553700000");
            text.replace("\"held_rung\": 2", "\"held_rung\": 1")
        }
        _ => text,
    };
    let (_, record) = judged(&two("hit", "saturation", faster));
    let shapes = "depth 32 on 2 queues, depth 32 on 1 queues";
    stated(&record, &[("series.0.climbed", shapes)]);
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
            (
                "rows.0.builds.0.unjudged",
                "9 whole pairs, under 10; pair 10 is void first, as absent: the cache side has no record",
            ),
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
                    swapped(
                        text,
                        "\"asked_per_s\": 50000, \"offered_per_s\": 50000",
                        "\"asked_per_s\": 49000, \"offered_per_s\": 49000",
                    )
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
    let reasons = [
        "the settings differ in rung: ",
        "depth 32 on 2 queues",
        "depth 32 on 4 queues",
    ];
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
                let text = format!("{ahead}{behind}");
                let phase = ", {\"serial\": \"DRIVE1\", \"bytes\": 196608000000, \
                             \"bytes_per_s\": 6553600000}";
                let settled = ", {\"serial\": \"DRIVE1\", \"bytes\": 65536000000, \
                               \"bytes_per_s\": 6553600000}";
                swapped(swapped(text, phase, ""), settled, "")
            }
            _ => text,
        },
        ..made("hit", "saturation")
    };
    let reasons = ["count of drives: 2", "count of drives: 1"];
    refused("unlike", &reasons, &[one]);
    let road: Edit = |name, text| match name {
        "raw-3" => swapped(text, "\"road\": \"spdk\"", "\"road\": \"kernel\""),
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
            "sweep-1" => swapped(text, "\"road\": \"spdk\"", "\"road\": \"kernel\""),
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
            "cache-3" => swapped(text, "\"segment\"", "\"shipped\""),
            _ => text,
        }),
        ("journal", |name, text| match name {
            "cache-3" => swapped(text, "\"closed\"", "\"open\""),
            _ => text,
        }),
        ("fills in flight", |name, text| match name {
            "cache-3" => swapped(text, "\"fills_in_flight\": 64", "\"fills_in_flight\": 4"),
            _ => text,
        }),
        ("phases", |name, text| match name {
            "cache-3" => swapped(text, "[\"load\", \"steady\"", "[\"load\", \"refill\""),
            _ => text,
        }),
        ("bodies", |name, text| match name {
            "cache-3" => ran_with(text, "\"bodies\": {\"word\": \"whole\"}"),
            _ => text,
        }),
        ("bounds", |name, text| match name.split_once('-') {
            Some(("cache", "3")) => ran_with(text, "\"bounds\": {\"fills\": 64, \"gets\": 32}"),
            Some(("cache", at)) if !at.starts_with("state") => {
                ran_with(text, "\"bounds\": {\"fills\": 64, \"gets\": 64}")
            }
            _ => text,
        }),
        ("recovery share", |name, text| match name {
            "cache-3" => ran_with(
                text,
                "\"recovery_share\": {\"bytes\": 4096, \"interval\": 8, \"owners\": 1}",
            ),
            _ => text,
        }),
    ] {
        let differ = format!("the settings differ in {name}: ");
        refused("unlike", &[&differ], &edited("hit", "half", edit));
    }
}

fn ran_with(text: String, member: &str) -> String {
    let own = "\"fills_in_flight\": 64";
    swapped(text, own, &format!("{own}, {member}"))
}

#[test]
fn hits_are_bounded_by_the_gets_that_the_owners_held_in_flight_and_by_the_workload_s_requests() {
    for (gets, limit) in [("63", "in-flight"), ("64", "owner-thread")] {
        let edit: Edit = match gets {
            "63" => |_, text| {
                text.replace(
                    "\"fills_in_flight\": 64",
                    "\"fills_in_flight\": 64, \"bounds\": {\"fills\": 64, \"gets\": 63}",
                )
            },
            _ => |_, text| {
                text.replace(
                    "\"fills_in_flight\": 64",
                    "\"fills_in_flight\": 64, \"bounds\": {\"fills\": 64, \"gets\": 64}",
                )
            },
        };
        let series = Made {
            rates: SPREAD.to_vec(),
            edit,
            ..made("hit", "saturation")
        };
        let (_, record) = judged(&[series]);
        let bounds = format!("(fills 64, gets {gets})");
        stated(
            &record,
            &[
                ("rows.0.builds.0.limit", limit),
                ("series.0.bounds", &bounds),
                ("series.0.bodies", "unstated"),
            ],
        );
    }
}

#[test]
fn a_mix_is_bounded_by_the_gets_and_the_fills_that_the_owners_held_in_flight_together() {
    const FILLS: &str = "\"fills_in_flight\": 64";
    fn fewer(name: &str, text: String) -> String {
        match name {
            "workload" => swapped(text, "\"concurrency\": 64", "\"concurrency\": 63"),
            _ => text,
        }
    }
    fn even(_: &str, text: String) -> String {
        let held = "\"fills_in_flight\": 32, \"bounds\": {\"fills\": 32, \"gets\": 32}";
        text.replace(FILLS, held)
    }
    let short: Edit = |_, text| {
        let held = "\"fills_in_flight\": 32, \"bounds\": {\"fills\": 32, \"gets\": 31}";
        text.replace(FILLS, held)
    };
    let rows: [(Edit, &str, &str); 4] = [
        (short, "(fills 32, gets 31)", "in-flight"),
        (even, "(fills 32, gets 32)", "unknown"),
        (
            |name, text| even(name, fewer(name, text)),
            "(fills 32, gets 32)",
            "unknown",
        ),
        (fewer, "unstated", "in-flight"),
    ];
    for (edit, bounds, limit) in rows {
        let slow = Made {
            rates: vec![0.9; 10],
            edit,
            ..made("mixed", "saturation")
        };
        let (_, record) = judged(&[slow]);
        stated(
            &record,
            &[
                ("rows.0.builds.0.limit", limit),
                ("series.0.bounds", bounds),
            ],
        );
    }
}

/// Each malformed form holds the digits of the other sides' form, or stands on every side alike.
#[test]
fn a_setting_that_a_cache_side_states_in_another_form_is_unread_wherever_its_pair_stands() {
    fn on(name: &str, text: String, [pair, odd]: [&str; 2], all: &str) -> String {
        match name
            .strip_prefix("cache-")
            .filter(|at| !at.starts_with("state"))
        {
            Some(at) => ran_with(text, if at == pair { odd } else { all }),
            None => text,
        }
    }
    const HELD: &str = "\"bounds\": {\"fills\": 64, \"gets\": 63}";
    const WORD: &str = "\"bounds\": {\"fills\": 64, \"gets\": \"63\"}";
    let edits: [(&str, Edit); 10] = [
        ("bounds", |name, text| on(name, text, ["0", WORD], HELD)),
        ("bounds", |name, text| on(name, text, ["3", WORD], HELD)),
        ("bounds", |name, text| {
            on(name, text, [""; 2], "\"bounds\": {\"fills\": 64}")
        }),
        ("bounds", |name, text| {
            on(
                name,
                text,
                [""; 2],
                "\"bounds\": {\"fills\": 64, \"gets\": 0}",
            )
        }),
        ("bounds", |name, text| {
            let more = "\"bounds\": {\"fills\": 64, \"gets\": 63, \"more\": 1}";
            on(name, text, [""; 2], more)
        }),
        ("recovery_share", |name, text| {
            let short = "\"recovery_share\": {\"bytes\": 4096, \"interval\": 8}";
            on(name, text, [""; 2], short)
        }),
        ("recovery_share", |name, text| {
            let none = "\"recovery_share\": {\"bytes\": 4096, \"interval\": 8, \"owners\": 0}";
            on(name, text, [""; 2], none)
        }),
        ("bodies", |name, text| {
            on(name, text, [""; 2], "\"bodies\": {}")
        }),
        ("bodies", |name, text| {
            on(name, text, [""; 2], "\"bodies\": {\"word\": \"parts\"}")
        }),
        ("bodies", |name, text| {
            on(
                name,
                text,
                [""; 2],
                "\"bodies\": {\"word\": \"whole\", \"turn\": 1}",
            )
        }),
    ];
    for (member, edit) in edits {
        let reason = format!("holds another form of {member}");
        refused("unread", &[&reason], &edited("hit", "saturation", edit));
    }
    let (_, record) = judged(&edited("hit", "saturation", |name, text| {
        let own = "\"bodies\": {\"word\": \"fragments\", \"turn\": 1}, \
                   \"recovery_share\": {\"bytes\": 1, \"interval\": 1, \"owners\": 1}, \
                   \"bounds\": {\"fills\": 1, \"gets\": 1}";
        on(name, text, [""; 2], own)
    }));
    stated(
        &record,
        &[("series.0.bodies", "(word \"fragments\", turn 1)")],
    );
}

const SHORTEST: &str = "\"shortest_queue_ms\": 10000";

fn shortest(text: String, ms: &str) -> String {
    swapped(text, SHORTEST, &format!("\"shortest_queue_ms\": {ms}"))
}

fn untimed(text: String) -> String {
    swapped(text, &format!("{SHORTEST}, "), "")
}

#[test]
fn a_raw_rung_that_does_not_show_that_its_queues_ran_together_is_unread() {
    let lacks = ".shortest_queue_ms: its queues' times are unknown, so its run is to be made again";
    let apart = "one queue counted 8999 ms and another 10000, so no rate is of them together";
    let behind = "a shortest queue of 10001 ms and a longest of 10000";
    let point: [(&str, Edit); 10] = [
        (lacks, |name, text| match name {
            "raw-3" => untimed(text),
            _ => text,
        }),
        (apart, |name, text| match name {
            "raw-3" => shortest(text, "8999"),
            _ => text,
        }),
        (behind, |name, text| match name {
            "raw-3" => shortest(text, "10001"),
            _ => text,
        }),
        (lacks, |name, text| match name {
            "raw-3" => {
                let one = swapped(untimed(text), "\"queues\": 2", "\"queues\": 1");
                swapped(one, "\"parts\": [{", "\"parts\": [{}, {")
            }
            _ => text,
        }),
        (lacks, |name, text| match name {
            "ceiling-point" => untimed(text),
            _ => text,
        }),
        (apart, |name, text| match name {
            "ceiling-point" => shortest(text, "8999"),
            _ => text,
        }),
        (lacks, |name, text| match name {
            "sweep-0" => untimed(text),
            _ => text,
        }),
        (apart, |name, text| match name {
            "sweep-0" => shortest(text, "8999"),
            _ => text,
        }),
        (lacks, |name, text| match name {
            "sweep-0" => swapped(
                text,
                "\"parts\": [{\"size\": \"workload\"}]",
                "\"parts\": [{}]",
            ),
            _ => text,
        }),
        (lacks, |name, text| match name {
            "sweep-0" => {
                let wider = "\"payload_bytes_per_s\": 6553600000}, {\"parts\": [{}], \"queues\": 4, \
                             \"read\": {\"ran_ms\": 10000}, \
                             \"payload_bytes_per_s\": 6000000000}]}]";
                swapped(text, "\"payload_bytes_per_s\": 6553600000}]}]", wider)
            }
            _ => text,
        }),
    ];
    for (reason, edit) in point {
        let series = Made {
            point_share: Some(1.0),
            ..edited("hit", "saturation", edit)[0].clone()
        };
        refused("unread", &[reason], &[series]);
    }
    let one: Edit = |name, text| match name {
        "raw-3" => swapped(untimed(text), "\"queues\": 2", "\"queues\": 1"),
        _ => text,
    };
    let taken = ["rung: depth 32 on 2 queues", "rung: depth 32 on 1 queues"];
    refused("unlike", &taken, &edited("hit", "saturation", one));
}

/// A cache at 0.957 of a raw side whose longest queue ran 1.06 times its shortest: 0.957 of the rate that
/// the rung states is 0.957 * 0.9434 = 0.9028 of the sum of its queues' own rates.
#[test]
fn a_bar_is_met_against_the_raw_queues_own_rates_and_missed_against_the_rung_s() {
    let read = |load: &'static str, rate: f64, edit: Edit| {
        let series = Made {
            rates: vec![rate; 10],
            edit,
            ..made("hit", load)
        };
        judged(&[series]).1
    };
    let raw: Edit = |name, text| match name.starts_with("raw-") && !name.contains("state") {
        true => shortest(text, "9434"),
        false => text,
    };
    let figure = |record: &Value, name: &str| {
        let value = said(record, &format!("rows.0.builds.0.{name}"));
        value[..6].to_owned()
    };
    for load in ["saturation", "half"] {
        let even = read(load, 0.957, same);
        assert_eq!(states(&even, 0, 0), ["met", "met"], "{load}");
        let record = read(load, 0.957, raw);
        assert_eq!(states(&record, 0, 0), ["met", "undecided"], "{load}");
        assert_eq!(figure(&record, "ratio"), "0.9570", "{load}");
        assert_eq!(figure(&record, "bound"), "0.9028", "{load}");
        let record = read(load, 0.94, raw);
        assert_eq!(states(&record, 0, 0), ["undecided", "missed"], "{load}");
    }
    let saturated = [
        read("saturation", 0.957, same),
        read("saturation", 0.957, raw),
    ];
    let limits = saturated.map(|record| said(&record, "rows.0.builds.0.limit"));
    assert_eq!(limits, ["drive", "owner-thread"]);
    let paced = read("half", 0.957, raw);
    let unserved = "load not served: the bound of delivered is 0.9028, under 0.95";
    assert_eq!(said(&paced, "rows.1.builds.0.unjudged"), unserved);
}

#[test]
fn the_share_of_a_ceiling_is_of_the_sum_of_its_queues_own_rates() {
    let share = |point_share, edit| {
        let series = Made {
            rates: vec![0.957; 10],
            point_share,
            edit,
            ..made("hit", "saturation")
        };
        let (_, record) = judged(&[series]);
        assert_eq!(states(&record, 0, 0), ["met", "met"]);
        said(&record, "rows.0.builds.0.share")[..6].to_owned()
    };
    let sweep: Edit = |name, text| match name {
        "sweep-0" => shortest(text, "9434"),
        _ => text,
    };
    let point: Edit = |name, text| match name {
        "ceiling-point" => shortest(text, "9434"),
        _ => text,
    };
    assert_eq!(share(None, same), "0.9570");
    assert_eq!(share(None, sweep), "0.9028");
    assert_eq!(share(Some(1.0), sweep), "0.9570");
    assert_eq!(share(Some(1.0), point), "0.9028");
}

fn raw_record(name: &str) -> bool {
    name == "ceiling-point" || (name.starts_with("raw-") && !name.contains("state"))
}

#[test]
fn a_raw_rung_of_no_queue_is_unread_wherever_it_stands() {
    let every: Edit = |name, text| match name {
        "sweep-0" => {
            let held = "\"queues\": 2, \"payload_bytes_per_s\": 6553600000";
            swapped(untimed(text), held, &held.replace('2', "0"))
        }
        name if raw_record(name) => swapped(untimed(text), "\"queues\": 2", "\"queues\": 0"),
        _ => text,
    };
    let leaner: Edit = |name, text| match name {
        "sweep-0" => swapped(
            text,
            "\"depth\": 16, \"queues\": 1",
            "\"depth\": 16, \"queues\": 0",
        ),
        _ => text,
    };
    let point: Edit = |name, text| match name {
        "ceiling-point" => swapped(text, "\"queues\": 2", "\"queues\": 0"),
        _ => text,
    };
    for edit in [every, leaner, point] {
        let series = Made {
            point_share: Some(1.0),
            ..edited("hit", "saturation", edit)[0].clone()
        };
        refused("unread", &["states no job in "], &[series]);
    }
}

/// The other direction of the mix states its whole time in each row.
#[test]
fn a_raw_rung_that_states_no_time_of_a_direction_that_it_drove_is_unread() {
    fn idle(text: String) -> String {
        swapped(text, "\"write\": {", "\"write\": null, \"was\": {")
    }
    fn still(text: String) -> String {
        swapped(
            text,
            "\"write\": {\"ran_ms\": 10000",
            "\"write\": {\"ran_ms\": 0",
        )
    }
    let (lacks, reads) = ("lacks the member", "reads 0 at");
    let edits: [(&str, Edit); 6] = [
        (lacks, |name, text| match name {
            "raw-3" => idle(text),
            _ => text,
        }),
        (reads, |name, text| match name {
            "raw-3" => still(text),
            _ => text,
        }),
        (lacks, |name, text| match name {
            "ceiling-point" => idle(text),
            _ => text,
        }),
        (reads, |name, text| match name {
            "ceiling-point" => still(text),
            _ => text,
        }),
        (lacks, |name, text| match name {
            "sweep-0" => idle(text),
            _ => text,
        }),
        (reads, |name, text| match name {
            "sweep-0" => still(text),
            _ => text,
        }),
    ];
    for (reason, edit) in edits {
        let series = Made {
            point_share: Some(1.0),
            ..edited("mixed", "saturation", edit)[0].clone()
        };
        refused("unread", &[reason, ".write.ran_ms"], &[series]);
    }
}

#[test]
fn a_raw_point_whose_drives_counted_for_unlike_times_is_unread() {
    /// The first drive ran 9,999 ms and the second one's longest queue `longest`, beside a shortest of 10,000.
    fn apart(text: String, longest: u64) -> String {
        let opening = "{\"shortest_queue_ms\": ";
        let rungs: Vec<_> = text.split(opening).map(str::to_owned).collect();
        let [head, first, second] = <[String; 3]>::try_from(rungs).expect("two drives");
        let (whole, longest) = ("\"ran_ms\": 10000", format!("\"ran_ms\": {longest}"));
        let first = swapped(first, whole, "\"ran_ms\": 9999").replacen("10000", "9999", 1);
        let second = swapped(second, whole, &longest);
        [head, first, second].join(opening)
    }
    let taken: [Edit; 2] = [
        |name, text| match name {
            "raw-3" => apart(text, 11_110),
            _ => text,
        },
        |name, text| match name {
            "ceiling-point" => apart(text, 11_110),
            _ => text,
        },
    ];
    for edit in taken {
        judged(&two("hit", "saturation", edit));
    }
    let unlike: [Edit; 2] = [
        |name, text| match name {
            "raw-3" => apart(text, 11_111),
            _ => text,
        },
        |name, text| match name {
            "ceiling-point" => apart(text, 11_111),
            _ => text,
        },
    ];
    for edit in unlike {
        let reason = "one drive counted 9999 ms and another 11111, so no rate is of them together";
        refused("unread", &[reason], &two("hit", "saturation", edit));
    }
}

/// The raw side ended 499,999 of 500,000 offered requests, 49,999.9 a second, and its record rounds that down to
/// 49,999. The cache served 0.94999: over 49,999 of 50,000 that is 0.950009 and over 49,999.9 it is 0.949992.
#[test]
fn a_bar_is_met_against_the_requests_that_the_raw_side_counted_and_not_their_rounded_rate() {
    let rounded: Edit = |name, text| match raw_record(name) {
        true => {
            let text = swapped(text, "\"requests\": 500000", "\"requests\": 499999");
            swapped(
                text,
                "\"requests_per_s\": 50000",
                "\"requests_per_s\": 49999",
            )
        }
        false => text,
    };
    let series = Made {
        rates: vec![0.94999; 10],
        edit: rounded,
        ..made("hit", "half")
    };
    let (_, record) = judged(&[series]);
    assert_eq!(states(&record, 0, 0), ["met", "undecided"]);
    stated(
        &record,
        &[
            ("rows.0.builds.0.ratio", "0.950009"),
            ("rows.0.builds.0.bound", "0.949991"),
        ],
    );
    let unjudged = said(&record, "rows.1.builds.0.unjudged");
    assert!(unjudged.starts_with("load not served"), "{unjudged}");
}

/// One side holds the digits or the word that the others hold in another JSON type.
#[test]
fn a_setting_of_another_type_than_the_other_sides_is_unlike_wherever_its_pair_stands() {
    fn on(name: &str, text: String, [pair, odd]: [&str; 2], all: &str) -> String {
        match name
            .strip_prefix("cache-")
            .filter(|at| !at.starts_with("state"))
        {
            Some(at) => {
                let turn = if at == pair { odd } else { all };
                let own = format!("\"bodies\": {{\"word\": \"fragments\", {turn}}}");
                ran_with(text, &own)
            }
            None => text,
        }
    }
    const COUNT: &str = "\"turn_fragments\": 32";
    const DIGITS: &str = "\"turn_fragments\": \"32\"";
    const NONE: &str = "\"checker_cpu\": null";
    const WORD: &str = "\"checker_cpu\": \"unstated\"";
    const LIST: &str = "\"edged\": [32]";
    const TEXTS: &str = "\"edged\": [\"32\"]";
    let edits: [Edit; 5] = [
        |name, text| on(name, text, ["0", DIGITS], COUNT),
        |name, text| on(name, text, ["3", DIGITS], COUNT),
        |name, text| on(name, text, ["3", WORD], NONE),
        |name, text| on(name, text, ["3", NONE], WORD),
        |name, text| on(name, text, ["3", TEXTS], LIST),
    ];
    for edit in edits {
        let reason = "the settings differ in bodies: ";
        refused("unlike", &[reason], &edited("hit", "saturation", edit));
    }
    judged(&edited("hit", "saturation", |name, text| {
        on(name, text, [""; 2], COUNT)
    }));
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
        "sweep-0" => text.replace("\"bound\": \"drive\"", "\"bound\": \"unsettled\""),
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
    let rows: [(&str, Edit); 12] = [
        ("short", |name, text| match name {
            "raw-3" => {
                let (ahead, behind) = text.split_once("\"settled\": {").expect("the settled rate");
                let (_, behind) = behind.split_once('}').expect("its end");
                format!("{ahead}\"settled\": null{behind}")
            }
            _ => text,
        }),
        ("absent", |name, text| match name {
            "series" => {
                let (ahead, behind) = text.split_once("\"raw\": {").expect("a raw side");
                let (_, behind) = behind.split_once("}, \"cache\"").expect("its end");
                format!("{ahead}\"raw\": null, \"cache\"{behind}")
            }
            _ => text,
        }),
        ("late", |name, text| match name {
            "series" => swapped(
                text,
                "\"released_us\": 661000000",
                "\"released_us\": 660999999",
            ),
            _ => text,
        }),
        ("idle", |name, text| match name {
            "raw-3" => stalled(text),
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
            "raw-3" => {
                let text = swapped(
                    text,
                    "\"payload_bytes_per_s\": 13107200000",
                    "\"payload_bytes_per_s\": 15204352000",
                );
                swapped(
                    text,
                    "\"payload_bytes_per_s\": 6553600000",
                    "\"payload_bytes_per_s\": 7602176000",
                )
            }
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
fn a_raw_side_at_saturation_whose_rungs_hold_the_burst_too_is_unread() {
    let fast: Edit = |name, text| match name {
        "raw-3" => {
            let (ahead, behind) = text.split_once("\"rungs\"").expect("the rungs");
            let behind = swapped(behind.to_owned(), "6553600000", "9830400000");
            format!("{ahead}\"rungs\"{behind}")
        }
        _ => text,
    };
    for metric in ["hit", "fill", "mixed"] {
        refused(
            "unread",
            &["they count other seconds"],
            &edited(metric, "saturation", fast),
        );
    }
}

#[test]
fn a_raw_side_at_saturation_whose_payload_rate_its_rungs_do_not_sum_to_is_unread() {
    let apart: Edit = |name, text| match name {
        "raw-3" => swapped(
            text,
            "\"payload_bytes_per_s\": 6553600000, \"bytes_per_s\"",
            "\"payload_bytes_per_s\": 7602176000, \"bytes_per_s\"",
        ),
        _ => text,
    };
    let reasons = [
        "raw-3 gives 6553600000 payload bytes a second over its rungs",
        "7602176000 settled: they state other payloads of the same bytes",
    ];
    refused("unread", &reasons, &edited("hit", "saturation", apart));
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
        ("series.0.fills_in_flight", "64"),
        ("series.0.queue_pairs", "2"),
        ("series.0.shape_selected", "true"),
        ("series.0.run_phases", "[load, steady, saturation]"),
        ("series.0.pairs_set", "10"),
    ] {
        assert_eq!(said(&record, path), text, "{path}");
    }
    let unstated: Edit = |_, text| {
        text.replace(
            "\"fills_in_flight\": 64",
            "\"fills_in_flight\": \"unstated\"",
        )
    };
    let record = judged(&edited("mixed", "ninety", unstated)).1;
    stated(&record, &[("series.0.fills_in_flight", "unstated")]);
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
fn a_side_that_ended_ahead_of_its_planned_release_puts_no_later_side_out_of_order() {
    let planned: Edit = |name, text| match name {
        "cache-3" => {
            let text = swapped(text, "\"exit\": 0", "\"exit\": 1");
            let own = "\"refusal\": {\"word\": \"missing\", \"reason\": \"in-use device=made\"}";
            swapped(text, "\"refusal\": null", own)
        }
        "series" => {
            let text = swapped(
                text,
                "\"released_us\": 1261000000",
                "\"released_us\": 1401000001",
            );
            swapped(text, "\"first_us\": 1261000900", "\"first_us\": 1401000001")
        }
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "half", planned));
    let why = said(&record, "rows.0.builds.0.unjudged");
    let side = "pair 4 is void first, as missing: cache-3 ended with exit 1: ";
    assert!(
        why.contains(side) && why.contains("in-use device=made"),
        "{why}"
    );
    let whole: Edit = |name, text| match name {
        "series" => {
            let text = swapped(
                text,
                "\"released_us\": 1261000000",
                "\"released_us\": 1401000001",
            );
            swapped(text, "\"first_us\": 1261000900", "\"first_us\": 1401000001")
        }
        _ => text,
    };
    refused("order", &["pair 4"], &edited("hit", "half", whole));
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
        "cache-0" => swapped(text, "\"segment\"", "\"segment-untrusted\""),
        _ => text,
    }));
    judged(&edited("hit", "half", |_, text| {
        text.replace("\"segment\"", "\"segment-untrusted\"")
    }));
}

#[test]
fn an_untrusted_clock_exempts_a_side_from_the_comparison_of_clocks_alone() {
    let shape: Edit = |name, text| match name {
        "cache-3" => {
            let text = swapped(text, "\"segment\"", "\"segment-untrusted\"");
            swapped(text, "\"read_ops\": 64", "\"read_ops\": 32")
        }
        _ => text,
    };
    let reasons = ["the settings differ in shape: "];
    refused("unlike", &reasons, &edited("hit", "half", shape));
    let clocks: Edit = |name, text| match name {
        "cache-0" => swapped(text, "\"segment\"", "\"segment-untrusted\""),
        "cache-3" => swapped(text, "\"segment\"", "\"scripted\""),
        _ => text,
    };
    let reasons = ["the settings differ in clock: "];
    refused("unlike", &reasons, &edited("hit", "half", clocks));
    let opening: Edit = |name, text| match name {
        "cache-0" => {
            let text = swapped(text, "\"segment\"", "\"segment-untrusted\"");
            swapped(text, "\"read_ops\": 64", "\"read_ops\": 32")
        }
        _ => text,
    };
    let reasons = ["the settings differ in shape: ", "pair 1 ", "pair 2 "];
    refused("unlike", &reasons, &edited("hit", "half", opening));
    let between: Edit = |name, text| match name {
        "cache-0" => text,
        "cache-1" => swapped(text, "\"segment\"", "\"segment-untrusted\""),
        _ => text.replace("\"segment\"", "\"scripted\""),
    };
    let reasons = ["the settings differ in clock: ", "pair 1 ", "pair 3 "];
    refused("unlike", &reasons, &edited("hit", "half", between));
}

fn cut_early(text: String) -> String {
    let text = swapped(text, "\"exit\": 0", "\"exit\": 1");
    let own = "\"refusal\": {\"word\": \"apart\", \"reason\": \"made\"}";
    let text = swapped(text, "\"refusal\": null", own);
    swapped(text, "\"clock\": \"segment\"", "\"clock\": null")
}

#[test]
fn a_met_bar_of_a_scripted_clock_or_an_unselected_shape_reads_of_a_trial() {
    let clock: Edit = |_, text| text.replace("\"segment\"", "\"scripted\"");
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
            ("rows.0.builds.0.clock", "segment"),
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
        "cache-3" => swapped(text, "\"segment\"", "\"segment-untrusted\""),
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
    let each: Edit = |_, text| text.replace("\"segment\"", "\"segment-untrusted\"");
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

#[test]
fn a_run_cut_early_with_no_clock_leaves_the_untrusted_sides_builds_compared() {
    let clocks: Edit = |name, text| match name.split_once('-') {
        Some(("cache", "3")) => cut_early(text),
        Some(("cache", at)) if !at.starts_with("state") => {
            let own = "\"clock\": \"segment-untrusted\"";
            let text = swapped(text, "\"clock\": \"segment\"", own);
            match at {
                "5" => swapped(
                    text,
                    "\"pairs_requested\": 2, \"pairs\": 2",
                    "\"pairs_requested\": 1, \"pairs\": 1",
                ),
                _ => text,
            }
        }
        _ => text,
    };
    let reasons = ["the settings differ in queue pairs asked: "];
    refused("unlike", &reasons, &edited("hit", "half", clocks));
    let unstated: Edit = |name, text| match name.split_once('-') {
        Some(("cache", "9")) => swapped(text, "\"clock\": \"segment\"", "\"clock\": null"),
        Some(("cache", at)) if !at.starts_with("state") => {
            let own = "\"clock\": \"segment-untrusted\"";
            let text = swapped(text, "\"clock\": \"segment\"", own);
            match at {
                "2" => swapped(
                    text,
                    "\"pairs_requested\": 2, \"pairs\": 2",
                    "\"pairs_requested\": 1, \"pairs\": 1",
                ),
                _ => text,
            }
        }
        _ => text,
    };
    refused("unlike", &reasons, &edited("hit", "half", unstated));
}

#[test]
fn a_refusal_that_holds_a_record_s_line_feed_and_control_character_is_one_escaped_line() {
    let word: Edit = |name, text| match name {
        "raw-state-3" => swapped(
            text,
            "\"word\": \"condition\"",
            "\"word\": \"con\\ndition\\u0007\"",
        ),
        _ => text,
    };
    let (code, out, err, record) = Case::new(&edited("hit", "half", word)).run();
    assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
    let line = "raw-state-3 is of the word con\\ndition\\x07 and not condition\n";
    assert!(err.starts_with("measure-host: unread: "), "{err:?}");
    assert!(err.ends_with(line), "{err:?}");
    let controls = err.chars().filter(|code| code.is_control()).count();
    assert_eq!(controls, 1, "{err:?}");
    let reason = said(&record, "refusal.reason");
    let read = "raw-state-3 is of the word con\ndition\u{7} and not condition";
    assert!(reason.ends_with(read), "{reason:?}");
}

#[test]
fn a_record_of_another_word_a_repeated_one_or_one_that_contradicts_itself_is_refused() {
    let word: Edit = |name, text| match name {
        "raw-state-3" => swapped(text, "\"word\": \"condition\"", "\"word\": \"point\""),
        _ => text,
    };
    let reasons = ["raw-state-3 is of the word point and not condition"];
    refused("unread", &reasons, &edited("hit", "half", word));
    let twice: Edit = |name, text| match name {
        "raw-3" | "raw-4" => {
            let text = swapped(text, name, "one");
            let (ahead, behind) = text.split_once("\"fio_start_us\": ").expect("the start");
            let (_, behind) = behind.split_once(',').expect("its end");
            format!("{ahead}\"fio_start_us\": 1,{behind}")
        }
        _ => text,
    };
    refused(
        "doubled",
        &["are one record of two sides"],
        &edited("hit", "half", twice),
    );
    let state: Edit = |name, text| match name {
        "series" => {
            let own = "{\"file\": \"ceiling-state\"";
            let (_, digest) = text.split_once(own).expect("the ceiling's state");
            let (digest, _) = digest.split_once('}').expect("its end");
            let named = format!("{own}{digest}}}");
            let (ahead, behind) = text
                .split_once("{\"file\": \"raw-state-0\"")
                .expect("the state of pair 1's raw side");
            let (_, behind) = behind.split_once('}').expect("its end");
            let text = format!("{ahead}{named}{behind}");
            swapped(
                text,
                "\"conditioned_us\": 201000000",
                "\"conditioned_us\": 1000000",
            )
        }
        _ => text,
    };
    let reasons = ["ceiling-state and ceiling-state are one record of two sides"];
    refused("doubled", &reasons, &two("hit", "half", state));
    let point: Edit = |name, text| match name {
        "series" => {
            let (_, side) = text.split_once("\"point\": ").expect("the point");
            let (side, _) = side.split_once("}, \"pairs_set\"").expect("its end");
            let (ahead, behind) = text.split_once("\"raw\": ").expect("a raw side");
            let (_, behind) = behind.split_once(", \"cache\"").expect("its end");
            format!("{ahead}\"raw\": {side}, \"cache\"{behind}")
        }
        _ => text,
    };
    let reasons = ["ceiling-point and ceiling-point are one record of two sides"];
    refused("doubled", &reasons, &two("hit", "half", point));
    let beside: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"refusal\": null",
            "\"refusal\": {\"word\": \"idle\"}",
        ),
        _ => text,
    };
    refused(
        "unread",
        &["cache-3 reads exit 0 beside the refusal"],
        &edited("hit", "half", beside),
    );
}

#[test]
fn a_phase_under_another_name_or_without_an_owner_and_a_rung_of_another_drive_are_refused() {
    let phase: Edit = |name, text| match name {
        "cache-3" => swapped(text, "\"phase\": \"steady\"", "\"phase\": \"saturation\""),
        _ => text,
    };
    let reasons = ["cache-3: phases.1 is saturation and not steady"];
    refused("unread", &reasons, &edited("hit", "half", phase));
    let owner: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"owners\": [{\"serial\": \"DRIVE0\", \"bytes\": 196608000000",
            "\"owners\": [{\"serial\": \"DRIVE9\", \"bytes\": 196608000000",
        ),
        _ => text,
    };
    refused(
        "unread",
        &["cache-3: phases.1 is steady"],
        &edited("hit", "half", owner),
    );
    let rung: Edit = |name, text| match name {
        "raw-3" => swapped(
            text,
            "\"road\": \"spdk\", \"serial\": \"DRIVE0\"",
            "\"road\": \"spdk\", \"serial\": \"DRIVE9\"",
        ),
        _ => text,
    };
    refused(
        "unread",
        &["raw-3 holds no one rung for each drive"],
        &edited("hit", "half", rung),
    );
    let climbed: Edit = |name, text| match name {
        "sweep-0" => swapped(
            text,
            "\"DRIVE0\", \"load_ahead_s\": 20, \"depth\": 32, \"queues\": 2,",
            "\"DRIVE9\", \"load_ahead_s\": 20, \"depth\": 32, \"queues\": 2,",
        ),
        _ => text,
    };
    refused(
        "unread",
        &["sweep-0 has a rung of no drive it names"],
        &edited("hit", "half", climbed),
    );
}

#[test]
fn a_raw_side_is_held_to_what_fio_offered_and_to_a_condition_it_made_itself() {
    let offered: Edit = |name, text| match name {
        "raw-3" => swapped(text, "\"offered_per_s\": 50000", "\"offered_per_s\": 49400"),
        _ => text,
    };
    let reasons = [
        "offered rate",
        "49400 requests a second",
        "50000 requests a second",
    ];
    refused("unlike", &reasons, &edited("hit", "half", offered));
    judged(&edited("hit", "half", |name, text| match name {
        "raw-3" => swapped(text, "\"offered_per_s\": 50000", "\"offered_per_s\": 49500"),
        _ => text,
    }));
    let made: Edit = |name, text| match name {
        "raw-3" => swapped(text, "as-found", "preconditioned"),
        _ => text,
    };
    let reasons = ["condition: fresh", "condition: preconditioned"];
    refused("unlike", &reasons, &edited("hit", "half", made));
    let burst: Edit = |name, text| match name {
        "raw-3" => swapped(text, "\"burst_s\": 0", "\"burst_s\": 20"),
        _ => text,
    };
    let reasons = [
        "the raw side of pair 4 left out a burst of 20 seconds, unstated bytes by raw-3",
        "the cache side counts its whole steady",
    ];
    refused("unlike", &reasons, &edited("hit", "half", burst));
    let short: Edit = |name, text| match name {
        "raw-3" => raw_settled_null(text),
        _ => text,
    };
    judged(&edited("hit", "half", short));
    macro_rules! settled_as {
        ($form:literal) => {
            |name, text| match name {
                "raw-3" => swapped(
                    raw_settled_null(text),
                    "\"settled\": null",
                    concat!("\"settled\": ", $form),
                ),
                _ => text,
            }
        };
    }
    let forms: [Edit; 3] = [
        settled_as!("\"none\""),
        settled_as!("[]"),
        settled_as!("20"),
    ];
    for form in forms {
        let reasons = ["raw-3 holds another form of settled"];
        refused("unread", &reasons, &edited("hit", "half", form));
    }
    let ahead: Edit = |name, text| match name {
        "raw-3" => swapped(
            raw_settled_null(text),
            "\"depth\": 32, \"queues\": 2, \"pacing\"",
            "\"load_ahead_s\": 29, \"depth\": 32, \"queues\": 2, \"pacing\"",
        ),
        _ => text,
    };
    let reasons = [
        "the raw side of pair 4 left out 29 seconds of load ahead of its count by raw-3",
        "the cache side counts its whole steady",
    ];
    refused("unlike", &reasons, &edited("hit", "half", ahead));
}

#[test]
fn a_load_and_a_pacing_of_one_percent_off_are_taken_and_one_request_more_is_not() {
    macro_rules! load_of {
        ($rate:literal) => {
            |name, text| match name.split_once('-') {
                None if name == "workload" => {
                    let own = concat!("\"requests_per_second\": ", $rate);
                    swapped(text, "\"requests_per_second\": 50000", own)
                }
                Some(("raw", at)) if !at.starts_with("state") => {
                    let own = concat!("\"asked_per_s\": ", $rate, ", \"offered_per_s\": ", $rate);
                    swapped(
                        text,
                        "\"asked_per_s\": 50000, \"offered_per_s\": 50000",
                        own,
                    )
                }
                _ => text,
            }
        };
    }
    macro_rules! offered {
        ($rate:literal) => {
            |name, text| match name {
                "raw-3" => swapped(
                    text,
                    "\"offered_per_s\": 50000",
                    concat!("\"offered_per_s\": ", $rate),
                ),
                _ => text,
            }
        };
    }
    let taken: [Edit; 4] = [
        load_of!(49500),
        load_of!(50500),
        offered!(49500),
        offered!(50500),
    ];
    for edit in taken {
        judged(&edited("hit", "half", edit));
    }
    let load = "where its load is 0.5 of the ceiling's 6553600000, which is 3276800000";
    let pacing = "50000 requests a second";
    let refusals: [(Edit, &str, &str); 4] = [
        (load_of!(49499), "offers 3243966464 payload bytes", load),
        (load_of!(50501), "offers 3309633536 payload bytes", load),
        (offered!(49499), "49499 requests a second", pacing),
        (offered!(50501), "50501 requests a second", pacing),
    ];
    for (edit, own, other) in refusals {
        refused("unlike", &[own, other], &edited("hit", "half", edit));
    }
    macro_rules! mix_of {
        ($rate:literal) => {
            |name, text| match name {
                "workload" => {
                    let own = concat!("\"requests_per_second\": ", $rate);
                    swapped(text, "\"requests_per_second\": 110000", own)
                }
                _ => text,
            }
        };
    }
    let taken: [Edit; 2] = [mix_of!(108900), mix_of!(111100)];
    for edit in taken {
        judged(&edited("mixed", "saturation", edit));
    }
    let load = "where its load is 1.1 of the ceiling's 6553600000, which is 7208960000";
    let refusals: [(Edit, &str); 2] = [
        (mix_of!(108899), "offers 7136804864 payload bytes"),
        (mix_of!(111101), "offers 7281115136 payload bytes"),
    ];
    for (edit, own) in refusals {
        refused("unlike", &[own, load], &edited("mixed", "saturation", edit));
    }
}

#[test]
fn delivered_holds_each_side_to_the_rate_that_it_was_offered() {
    let fewer: Edit = |name, text| match name.split_once('-') {
        Some(("raw", at)) if !at.starts_with("state") => {
            let text = swapped(text, "\"offered_per_s\": 50000", "\"offered_per_s\": 49500");
            let text = swapped(
                text,
                "\"requests_per_s\": 50000",
                "\"requests_per_s\": 49500",
            );
            let text = swapped(text, "\"requests\": 500000", "\"requests\": 495000");
            swapped(text, "3276800000", "3244032000")
        }
        _ => text,
    };
    let series = Made {
        rates: vec![0.945; 10],
        edit: fewer,
        ..made("hit", "half")
    };
    let (_, record) = judged(&[series]);
    let ratio = said(&record, "rows.0.builds.0.ratio");
    assert_eq!(
        ratio, "0.945000",
        "the cache served 47250 of 50000 = 0.945, the raw side 49500 of 49500 = 1"
    );
    assert_eq!(states(&record, 0, 0), ["met", "missed"]);
    let short = "load not served: the bound of delivered is 0.9450, under 0.95";
    stated(
        &record,
        &[
            ("rows.0.row", "hit.half.delivered"),
            ("rows.1.builds.0.unjudged", short),
        ],
    );
    let silent: Edit = |name, text| match name {
        "raw-3" => swapped(text, ", \"offered_per_s\": 50000", ""),
        _ => text,
    };
    let reasons = ["raw-3 lacks the member rungs.0.pacing.offered_per_s"];
    refused("unread", &reasons, &edited("hit", "half", silent));
}

#[test]
fn a_volume_id_alone_reads_alike_with_and_without_its_hyphen() {
    let hyphen: Edit = |name, text| match name {
        "cache-3" | "cache-state-3" => text.replace("DRIVE0", "vol-0a1"),
        "workload" | "sizes" => text,
        _ => text.replace("DRIVE0", "vol0a1"),
    };
    refused(
        "unlike",
        &["vol0a1 namespace", "vol-0a1 namespace"],
        &edited("hit", "half", hyphen),
    );
    judged(&edited("hit", "half", |name, text| match name {
        "cache-3" | "cache-state-3" => text.replace("DRIVE0", "vol-0a1"),
        "workload" | "sizes" => swapped(text, "\"nvme\"", "\"ebs\""),
        "series" => text,
        _ => text.replace("DRIVE0", "vol0a1"),
    }));
}

#[test]
fn a_member_of_another_type_is_unread_though_it_prints_alike() {
    let phases: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "[\"load\", \"steady\", \"saturation\"]",
            "\"[load, steady, saturation]\"",
        ),
        _ => text,
    };
    refused(
        "unread",
        &["another form of run_phases"],
        &edited("hit", "half", phases),
    );
    let node: Edit = |name, text| match name {
        "cache-3" => swapped(text, "\"nvme0n1\"", "\"disk1\""),
        _ => text,
    };
    refused(
        "unread",
        &["names the node disk1"],
        &edited("hit", "half", node),
    );
}

#[test]
fn a_shape_states_a_boolean_under_best_fit_and_hold_full_and_under_no_other_name() {
    macro_rules! shape_of {
        ($members:literal) => {
            |name, text| match name.strip_prefix("cache-") {
                Some(at) if !at.starts_with("state") => swapped(
                    text,
                    "\"shape\": {\"read_ops\": 64}",
                    concat!("\"shape\": {", $members, "}"),
                ),
                _ => text,
            }
        };
    }
    let placed: Edit = shape_of!("\"read_ops\": 64, \"best_fit\": true, \"hold_full\": false");
    let (_, record) = judged(&edited("hit", "half", placed));
    let shape = "(read_ops 64, best_fit true, hold_full false)";
    stated(&record, &[("series.0.shape", shape)]);
    let other: [Edit; 2] = [
        shape_of!("\"read_ops\": true"),
        shape_of!("\"read_ops\": 64, \"best_fit\": 1"),
    ];
    for edit in other {
        let reason = "cache-0 holds another form of shape";
        refused("unread", &[reason], &edited("hit", "half", edit));
    }
}

fn stalled(text: String) -> String {
    let own = "\"bytes_per_s\": 6553600000, \"payload";
    let text = text.replacen(own, "\"bytes_per_s\": 1000, \"payload", 1);
    text.replacen(own, "\"bytes_per_s\": 13107199000, \"payload", 1)
}

fn twelve(metric: &'static str, load: &'static str, edit: Edit) -> [Made; 1] {
    [Made {
        rates: vec![1.0; 12],
        latencies: vec![1.0; 12],
        edit,
        ..made(metric, load)
    }]
}

fn settled_null(text: String, phase: &str) -> String {
    let (ahead, behind) = text.split_once(phase).expect("the phase");
    let (own, behind) = behind
        .split_once("\"settled\": {")
        .expect("its settled part");
    let (_, behind) = behind.split_once("]").expect("its owners");
    let (_, behind) = behind.split_once('}').expect("its end");
    format!("{ahead}{phase}{own}\"settled\": null{behind}")
}

fn raw_settled_null(text: String) -> String {
    let (ahead, behind) = text.split_once("\"settled\": {").expect("the settled rate");
    let (_, behind) = behind.split_once('}').expect("its end");
    format!("{ahead}\"settled\": null{behind}")
}

fn two(metric: &'static str, load: &'static str, edit: Edit) -> [Made; 1] {
    [Made {
        drives: 2,
        point_share: Some(1.0),
        edit,
        ..made(metric, load)
    }]
}

#[test]
fn a_ceiling_s_point_is_unpaced_of_the_series_burst_even_and_of_its_own_condition_record() {
    for load in ["saturation", "half", "ninety"] {
        let paced: Edit = |name, text| match name {
            "ceiling-point" => text.replace(
                "\"pacing\": null",
                "\"pacing\": {\"asked_per_s\": 99000, \"offered_per_s\": 99000}",
            ),
            _ => text,
        };
        let reasons = ["held to 99000 requests a second"];
        refused("ceiling", &reasons, &two("hit", load, paced));
        let burst: Edit = |name, text| match name {
            "ceiling-point" => swapped(text, "\"burst_s\": 20", "\"burst_s\": 5"),
            _ => text,
        };
        let reasons = ["leaves out 5 seconds, unstated bytes and the series 20 seconds"];
        refused("unlike", &reasons, &two("hit", load, burst));
        let uncounted: Edit = |name, text| match name {
            "ceiling-point" => raw_settled_null(text),
            _ => text,
        };
        let reasons = ["its raw point holds no five seconds of count"];
        refused("ceiling", &reasons, &two("hit", load, uncounted));
    }
    let idle: Edit = |name, text| match name {
        "ceiling-point" => stalled(text),
        _ => text,
    };
    refused(
        "ceiling",
        &["the drive DRIVE0 gave 1000"],
        &two("hit", "half", idle),
    );
    let state: Edit = |name, text| match name {
        "ceiling-state" => swapped(text, "DRIVE1", "DRIVE7"),
        _ => text,
    };
    refused(
        "unlike",
        &["DRIVE7", "DRIVE1"],
        &two("hit", "saturation", state),
    );
    let several: Edit = |name, text| match name {
        "sweep-0" => {
            let own = "{\"serial\": \"DRIVE0\"";
            let (ahead, behind) = text.split_once(own).expect("its drive");
            let (drive, _) = behind.split_once('}').expect("its end");
            let other = format!("{{\"serial\": \"DRIVE5\"{drive}}}, ");
            format!("{ahead}{other}{own}{behind}")
        }
        _ => text,
    };
    refused(
        "ceiling",
        &["is of several drives"],
        &edited("hit", "half", several),
    );
}

#[test]
fn a_drive_that_worked_in_the_burst_alone_voids_its_pair_and_an_early_imbalance_does_not() {
    let stalled: Edit = |name, text| match name {
        "cache-3" => {
            let own = "\"serial\": \"DRIVE1\", \"bytes\": 65536000000, \"bytes_per_s\": 6553600000";
            let text = swapped(
                text,
                own,
                "\"serial\": \"DRIVE1\", \"bytes\": 0, \"bytes_per_s\": 0",
            );
            let text = swapped(
                text,
                "\"bytes\": 131072000000, \"begin_us\"",
                "\"bytes\": 65536000000, \"begin_us\"",
            );
            swapped(
                text,
                "\"payload_bytes_per_s\": 13107200000, \"bytes_per_s\": 13107200000}",
                "\"payload_bytes_per_s\": 13107200000, \"bytes_per_s\": 6553600000}",
            )
        }
        _ => text,
    };
    let (_, record) = judged(&two("hit", "saturation", stalled));
    let word = [
        ("series.0.voids.0.word", "idle"),
        ("series.0.voids.0.cache", "true"),
    ];
    stated(&record, &word);
    stated(&record, &[("rows.0.builds.0.pairs", "9")]);
    let early: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "{\"serial\": \"DRIVE0\", \"bytes\": 196608000000, \"bytes_per_s\": 6553600000}",
            "{\"serial\": \"DRIVE0\", \"bytes\": 196608000000, \"bytes_per_s\": 1000}",
        ),
        _ => text,
    };
    let (_, record) = judged(&two("hit", "saturation", early));
    stated(&record, &[("rows.0.builds.0.pairs", "10")]);
}

#[test]
fn a_cache_side_that_began_ahead_of_its_release_is_late_and_one_that_began_at_it_is_not() {
    const RELEASED: u64 = 1_000_000 + 6 * 200_000_000 + 200_000_000 + 60_000_000;
    for (begin, pairs) in [(RELEASED - 1, "9"), (RELEASED, "10")] {
        let ahead: Edit = match begin == RELEASED {
            true => |name, text| match name {
                "cache-2" => swapped(text, "\"begin_us\": 1061001000", "\"begin_us\": 1061000000"),
                _ => text,
            },
            false => |name, text| match name {
                "cache-2" => swapped(text, "\"begin_us\": 1061001000", "\"begin_us\": 1060999999"),
                _ => text,
            },
        };
        let (_, record) = judged(&edited("hit", "half", ahead));
        stated(&record, &[("rows.0.builds.0.pairs", pairs)]);
        if pairs == "9" {
            stated(&record, &[("series.0.voids.0.word", "late")]);
        }
    }
    let long: Edit = |name, text| match name {
        "cache-2" => swapped(text, "\"end_us\": 1171001000", "\"end_us\": 1401000001"),
        _ => text,
    };
    refused(
        "order",
        &["ahead of the work at 1401000001"],
        &edited("hit", "half", long),
    );
}

#[test]
fn two_pairs_at_the_cache_s_own_fault_give_no_verdict_and_two_at_another_s_do() {
    let twelve = |edit| twelve("hit", "half", edit);
    macro_rules! worded {
        ($word:literal) => {
            |name, text| match name {
                "cache-3" | "cache-4" => refusal(text, $word),
                _ => text,
            }
        };
    }
    let own: [(&str, Edit); 6] = [
        ("missing", worded!("missing")),
        ("serving", worded!("serving")),
        ("judge", worded!("judge")),
        ("idle", worded!("idle")),
        ("apart", worded!("apart")),
        ("cut", |name, text| match name {
            "cache-3" | "cache-4" => swapped(text, "\"exit\": 0", "\"exit\": 1"),
            _ => text,
        }),
    ];
    for (word, edit) in own {
        let (_, record) = judged(&twelve(edit));
        assert_eq!(
            states(&record, 0, 0),
            ["no verdict", "no verdict"],
            "{word}"
        );
        let why = said(&record, "rows.0.builds.0.unjudged");
        assert!(
            why.starts_with("2 pairs are void by the cache's own"),
            "{word}: {why}"
        );
        stated(
            &record,
            &[
                ("series.0.voids.0.word", word),
                ("series.0.voids.0.cache", "true"),
            ],
        );
    }
    let others: [(&str, Edit); 5] = [
        ("generator", worded!("generator")),
        ("stale", worded!("stale")),
        ("doubled", worded!("doubled")),
        ("another-drive", worded!("another-drive")),
        ("cut", |name, text| match name {
            "cache-state-3" | "cache-state-4" => swapped(text, "\"exit\": 0", "\"exit\": 1"),
            _ => text,
        }),
    ];
    for (word, edit) in others {
        let (_, record) = judged(&twelve(edit));
        assert_eq!(states(&record, 0, 0), ["met", "met"], "{word}");
        stated(
            &record,
            &[
                ("series.0.voids.0.word", word),
                ("series.0.voids.0.cache", "false"),
            ],
        );
    }
    let hidden: Edit = |name, text| match name {
        "raw-3" | "raw-4" => swapped(text, "\"exit\": 0", "\"exit\": 1"),
        "cache-3" | "cache-4" => refusal(text, "judge"),
        _ => text,
    };
    let (_, record) = judged(&twelve(hidden));
    assert_eq!(states(&record, 0, 0), ["no verdict", "no verdict"]);
    stated(
        &record,
        &[
            ("series.0.voids.0.word", "judge"),
            ("series.0.voids.0.cache", "true"),
        ],
    );
    let absent: Edit = |name, text| match name {
        "cache-3" => refusal(text, "judge"),
        "series" => {
            let (ahead, side) = text
                .rsplit_once("\"raw\": {\"record\": {\"file\": \"raw-3\"")
                .expect("raw-3");
            let (_, behind) = side.split_once("}, \"cache\"").expect("its end");
            format!("{ahead}\"raw\": null, \"cache\"{behind}")
        }
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "half", absent));
    stated(
        &record,
        &[
            ("series.0.voids.0.word", "judge"),
            ("series.0.voids.0.cache", "true"),
        ],
    );
    let reason = said(&record, "series.0.voids.0.reason");
    assert!(reason.contains("cache-3 ended with exit 1"), "{reason}");
    let most: Edit = |name, text| match name {
        "cache-3" => swapped(text, "\"failed\": 0", "\"failed\": 100"),
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "half", most));
    stated(&record, &[("rows.0.builds.0.pairs", "10")]);
    let all: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"all\": 100000, \"refused\": 0",
            "\"all\": 18446744073709551615, \"refused\": 18446744073709551615",
        ),
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "half", all));
    stated(&record, &[("series.0.voids.0.word", "failed")]);
}

#[test]
fn whole_pairs_of_one_order_are_refused_and_the_row_counts_the_raw_first_ones() {
    for raw_first in [(|_| true) as fn(usize) -> bool, |_| false] {
        let series = Made {
            raw_first,
            ..made("hit", "half")
        };
        refused(
            "order",
            &["every whole pair ran the same side first"],
            &[series],
        );
    }
    let one = Made {
        raw_first: |at| at == 0,
        ..made("hit", "half")
    };
    let (_, record) = judged(&[one]);
    stated(&record, &[("rows.0.builds.0.raw_first", "1")]);
    let (_, record) = judged(&[made("hit", "half")]);
    stated(&record, &[("rows.0.builds.0.raw_first", "5")]);
    let nine = Made {
        raw_first: |_| true,
        edit: |name, text| match name {
            "cache-3" => swapped(text, "\"failed\": 0", "\"failed\": 101"),
            _ => text,
        },
        ..made("hit", "half")
    };
    let (_, record) = judged(&[nine]);
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "9"),
            ("rows.0.builds.0.raw_first", "9"),
        ],
    );
}

#[test]
fn nine_void_pairs_leave_one_whole_pair_of_one_order_and_the_row_names_the_first_void() {
    let failed: Edit = |name, text| match name {
        "cache-0" => text,
        _ if name.starts_with("cache-") && !name.contains("state") => {
            swapped(text, "\"failed\": 0", "\"failed\": 101")
        }
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "half", failed));
    assert_eq!(states(&record, 0, 0), ["no verdict", "no verdict"]);
    stated(&record, &[("rows.0.builds.0.pairs", "1")]);
    let why = said(&record, "rows.0.builds.0.unjudged");
    let first = "1 whole pairs, under 10; pair 2 is void first, as failed: ";
    assert!(why.starts_with(first), "{why}");
}

#[test]
fn a_host_whose_steady_had_no_get_due_gives_no_figure_and_no_share() {
    let undue: Edit = |name, text| match text.contains("\"extent\"") && name != "series" {
        true => swapped(
            text,
            "\"extent\"",
            "\"delivered\": {\"requests\": 0, \"ppm\": null}, \"extent\"",
        ),
        false => text,
    };
    for load in ["half", "saturation"] {
        let (_, record) = judged(&edited("hit", load, undue));
        assert_eq!(
            states(&record, 0, 0),
            ["no verdict", "no verdict"],
            "{load}"
        );
        for figure in ["ratio", "bound", "share"] {
            let path = format!("rows.0.builds.0.{figure}");
            assert_eq!(*at(&record, &path), Value::Null, "{load}: {figure}");
        }
        stated(&record, &[("rows.0.builds.0.voids", "10")]);
        let why = said(&record, "rows.0.builds.0.unjudged");
        let first = "0 whole pairs, under 10; pair 1 is void first, as idle: ";
        let reason = "had no get of steady due while each owner was offered load";
        assert!(why.starts_with(first) && why.ends_with(reason), "{why}");
        let own = at(&record, "series.0.voids.0.cache");
        assert_eq!(*own, Value::Bool(true), "{load}");
    }
    let one: Edit = |_, text| {
        text.replace(
            "\"extent\"",
            "\"delivered\": {\"requests\": 1, \"ppm\": 0}, \"extent\"",
        )
    };
    let (_, record) = judged(&edited("hit", "saturation", one));
    assert_eq!(
        states(&record, 0, 0),
        ["met", "met"],
        "a share of 0 is a figure"
    );
}

#[test]
fn a_settled_rate_or_begin_that_the_record_s_other_members_do_not_give_is_unread() {
    let rate: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"payload_bytes_per_s\": 6553600000, \"bytes_per_s\": 6553600000}",
            "\"payload_bytes_per_s\": 6553600000, \"bytes_per_s\": 7208960000}",
        ),
        _ => text,
    };
    let sum = "cache-3 states a settled rate of 7208960000 bytes a second, and its 65536000000 bytes \
               over 10000000 us give 6553600000";
    refused("unread", &[sum], &edited("hit", "saturation", rate));
    let begin: Edit = |name, text| match name {
        "cache-3" => {
            let text = swapped(text, "\"begin_us\": 1361001000", "\"begin_us\": 1363001000");
            swapped(
                text,
                "\"payload_bytes_per_s\": 6553600000, \"bytes_per_s\": 6553600000}",
                "\"payload_bytes_per_s\": 6553600000, \"bytes_per_s\": 8192000000}",
            )
        }
        _ => text,
    };
    let sum = "cache-3 states a settled begin of 1363001000, and its phases.2 began at 1341001000 and \
               leaves out 20 seconds";
    refused("unread", &[sum], &edited("hit", "saturation", begin));
    let total: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"bytes\": 65536000000, \"begin_us\": 1361001000, \
             \"payload_bytes_per_s\": 6553600000, \"bytes_per_s\": 6553600000}",
            "\"bytes\": 131072000000, \"begin_us\": 1361001000, \
             \"payload_bytes_per_s\": 6553600000, \"bytes_per_s\": 13107200000}",
        ),
        _ => text,
    };
    let sum =
        "cache-3 states 131072000000 settled bytes, and those of its owners sum to 65536000000";
    refused("unread", &[sum], &edited("hit", "saturation", total));
}

#[test]
fn fills_at_saturation_over_two_drives_leave_each_owner_s_own_part_of_the_burst_out() {
    let (_, record) = judged(&two("fill", "saturation", same));
    let row = [
        ("rows.0.row", "fill.saturation.rate"),
        ("rows.0.builds.0.pairs", "10"),
        ("rows.0.builds.0.ratio", "1.000000"),
    ];
    stated(&record, &row);
    let lagging: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"serial\": \"DRIVE1\", \"bytes\": 196608000000",
            "\"serial\": \"DRIVE1\", \"bytes\": 196607999999",
        ),
        _ => text,
    };
    let reasons = [
        "cache-3 leaves 131071999999 bytes of DRIVE1 out of its settled count",
        "that drive's own part of the burst is 131072000000",
    ];
    refused("unread", &reasons, &two("fill", "saturation", lagging));
}

#[test]
fn a_fill_s_limit_reads_the_fills_in_flight_and_not_the_workload_s_concurrency() {
    let slow = |edit| {
        [Made {
            rates: vec![0.9; 10],
            edit,
            ..made("fill", "saturation")
        }]
    };
    let few: Edit = |name, text| match name {
        "sweep-0" => swapped(text, "\"least_in_flight\": 64", "\"least_in_flight\": 32"),
        _ => text.replace("\"fills_in_flight\": 64", "\"fills_in_flight\": 8"),
    };
    let enough: Edit = |name, text| match name {
        "workload" => swapped(text, "\"concurrency\": 64", "\"concurrency\": 63"),
        _ => text,
    };
    let none: Edit = |_, text| {
        text.replace(
            "\"fills_in_flight\": 64",
            "\"fills_in_flight\": \"unstated\"",
        )
    };
    for (edit, limit) in [
        (few, "in-flight"),
        (enough, "owner-thread"),
        (none, "unstated"),
    ] {
        let (_, record) = judged(&slow(edit));
        stated(&record, &[("rows.0.builds.0.limit", limit)]);
    }
    let one: Edit = |_, text| text.replace("\"fills_in_flight\": 64", "\"fills_in_flight\": 1");
    let most: Edit = |_, text| text.replace("\"fills_in_flight\": 64", "\"fills_in_flight\": 1024");
    for (edit, limit) in [(one, "in-flight"), (most, "owner-thread")] {
        let (_, record) = judged(&slow(edit));
        stated(&record, &[("rows.0.builds.0.limit", limit)]);
    }
    let zero: Edit = |_, text| text.replace("\"fills_in_flight\": 64", "\"fills_in_flight\": 0");
    let above: Edit =
        |_, text| text.replace("\"fills_in_flight\": 64", "\"fills_in_flight\": 1025");
    for (edit, count) in [(zero, 0), (above, 1025)] {
        let reason =
            format!("the owners' records state {count} fills in flight, outside 1 to 1024");
        refused("unread", &[&reason], &slow(edit));
    }
}

#[test]
fn a_fill_s_owner_is_busy_for_its_turns_less_the_time_in_which_its_fills_are_made() {
    let slow = |edit| {
        [Made {
            rates: vec![0.9; 10],
            edit,
            ..made("fill", "saturation")
        }]
    };
    macro_rules! made_ns {
        ($to:literal) => {
            |name, text| match name {
                "series" => swapped(text, ",\\\"made_ns\\\":0", $to),
                _ => text,
            }
        };
    }
    let rows: [(Edit, &str); 4] = [
        (same, "owner-thread"),
        (made_ns!(",\\\"made_ns\\\":32000000000"), "unknown"),
        (made_ns!(",\\\"made_ns\\\":null"), "unstated"),
        (made_ns!(""), "unstated"),
    ];
    for (edit, limit) in rows {
        let (_, record) = judged(&slow(edit));
        stated(&record, &[("rows.0.builds.0.limit", limit)]);
    }
    let over: Edit = made_ns!(",\\\"made_ns\\\":36000000001");
    let reasons = ["made fills for longer than it is busy"];
    refused("unread", &reasons, &slow(over));
    macro_rules! behind_a_silent_line {
        ($from:literal, $rest:literal) => {
            |name, text| match name {
                "series" => {
                    let text = text.replacen($from, "", 1);
                    swapped(text, ",\\\"made_ns\\\":0", $rest)
                }
                _ => text,
            }
        };
    }
    let one: Edit = behind_a_silent_line!(",\\\"made_ns\\\":0", ",\\\"made_ns\\\":1");
    let (_, record) = judged(&slow(one));
    stated(&record, &[("rows.0.builds.0.limit", "unstated")]);
    let made: Edit = behind_a_silent_line!(",\\\"made_ns\\\":0", ",\\\"made_ns\\\":36000000001");
    let busy: Edit = behind_a_silent_line!(
        "\\\"busy_ns\\\":36000000000,",
        ",\\\"made_ns\\\":36000000001"
    );
    for later in [made, busy] {
        refused("unread", &reasons, &slow(later));
    }
}

#[test]
fn a_mix_at_saturation_below_its_ceiling_reads_unknown_beside_a_busy_owner() {
    let slow = Made {
        rates: vec![0.9; 10],
        ..made("mixed", "saturation")
    };
    let (_, record) = judged(&[slow]);
    stated(
        &record,
        &[
            ("rows.0.row", "mixed.saturation.rate"),
            ("rows.0.builds.0.limit", "unknown"),
        ],
    );
}

#[test]
fn a_share_whose_lines_are_not_taken_exits_3_beside_its_record_and_one_with_none_to_take_exits_0() {
    let case = Case::new(&[made("hit", "saturation")]);
    let unwritten = |why: &str| format!("measure-host: the lines are not written whole: {why}\n");
    let full = || File::options().write(true).open("/dev/full");
    let full = || Stdio::from(full().expect("/dev/full opens"));
    let pipe = unread(io::pipe().expect("a pipe"), "measure-host", UNREAD_WITHIN);
    for (name, sink, said) in [
        (
            "full",
            full(),
            unwritten("No space left on device (os error 28)"),
        ),
        (
            "unread",
            Stdio::from(pipe),
            unwritten("Broken pipe (os error 32)"),
        ),
        ("closed", full(), String::new()),
    ] {
        let status = if said.is_empty() { 0 } else { 3 };
        let record = case.scratch.0.join(name);
        let words = [
            OsStr::new("--series"),
            case.named[0].as_os_str(),
            OsStr::new("--record"),
            record.as_os_str(),
        ];
        let mut tool = started(&words);
        if status == 0 {
            let whole = tool;
            tool = Command::new("/bin/bash");
            tool.args(["-c", "exec \"$@\" >&-", "bash"]);
            tool.arg(whole.get_program()).args(whole.get_args());
        }
        tool.stdout(sink).stderr(Stdio::piped());
        let tool = tool.process_group(0).spawn().expect("the tool starts");
        let output = crate::restart::bounded_started(tool, Duration::from_secs(120));
        let err = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!((output.status.code(), err), (Some(status), said), "{name}");
        let written = fs::read(record).expect("the record stands");
        let written = parse(&written).expect("whole");
        stated(
            &written,
            &[("exit", "0"), ("rows.0.row", "hit.saturation.rate")],
        );
    }
}

#[test]
fn over_two_drives_a_latency_is_met_against_the_quicker_and_missed_against_the_slower() {
    let slower: Edit = |name, text| match name.split_once('-') {
        Some(("raw", at)) if !at.starts_with("state") => {
            let (ahead, behind) = text
                .split_once("\"serial\": \"DRIVE1\", \"nsid\": 1, \"load\"")
                .expect("the second rung");
            let behind = swapped(
                behind.to_owned(),
                "\"p99_ns\": 3000000",
                "\"p99_ns\": 6000000",
            );
            format!("{ahead}\"serial\": \"DRIVE1\", \"nsid\": 1, \"load\"{behind}")
        }
        _ => text,
    };
    for (times, state) in [(1.05, "met"), (1.5, "undecided"), (2.3, "missed")] {
        let series = Made {
            drives: 2,
            point_share: Some(1.0),
            latencies: vec![times; 10],
            edit: slower,
            ..made("fill", "half")
        };
        let (_, record) = judged(&[series]);
        stated(&record, &[("rows.1.row", "fill.half.p99")]);
        assert_eq!(states(&record, 1, 0), [state], "{times}");
        let ratio: f64 = said(&record, "rows.1.builds.0.ratio")
            .parse()
            .expect("a ratio");
        assert!((ratio - times).abs() < 1e-6, "{ratio}");
    }
}

#[test]
fn a_latency_of_one_drive_reads_met_and_missed_at_its_bar() {
    for (times, state) in [(1.1, "met"), (1.101, "missed")] {
        let series = Made {
            latencies: vec![times; 10],
            ..made("fill", "half")
        };
        let (_, record) = judged(&[series]);
        assert_eq!(states(&record, 1, 0), [state], "{times}");
    }
}

#[test]
fn an_empty_latency_split_gives_its_row_no_verdict_and_leaves_the_others() {
    let none: Edit = |name, text| match name {
        "cache-3" => {
            let (ahead, behind) = text
                .split_once("\"large_hits\": {\"count\": ")
                .expect("a split");
            let (_, behind) = behind.split_once(',').expect("its count's end");
            format!("{ahead}\"large_hits\": {{\"count\": 0,{behind}")
        }
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "half", none));
    let Value::Array(rows) = at(&record, "rows") else {
        panic!("no rows");
    };
    for row in 0..rows.len() {
        let name = said(&record, &format!("rows.{row}.row"));
        let large = name.ends_with(".large-p99");
        let word = if large { "no verdict" } else { "met" };
        assert!(
            states(&record, row, 0).iter().all(|state| state == word),
            "{name}"
        );
        if large {
            let why = said(&record, &format!("rows.{row}.builds.0.unjudged"));
            assert_eq!(why, "a pair holds no request of this figure");
        }
    }
}

#[test]
fn a_whole_pair_that_lacks_a_figure_is_unread_beside_another_pair_s_void_too() {
    let lacking: Edit = |name, text| match name {
        "cache-3" => refusal(text, "generator"),
        "cache-5" => text.replace("\"p99\"", "\"p98\""),
        _ => text,
    };
    refused(
        "unread",
        &["cache-5 lacks the member", "p99"],
        &edited("hit", "half", lacking),
    );
}

#[test]
fn a_ceiling_s_point_is_held_to_the_start_that_its_own_record_states() {
    let began: Edit = |name, text| match name {
        "ceiling-point" => swapped(
            text,
            "\"fio_start_us\": 61000900",
            "\"fio_start_us\": 71000000",
        ),
        _ => text,
    };
    judged(&two("hit", "half", began));
    let ahead: Edit = |name, text| match name {
        "ceiling-point" => swapped(
            text,
            "\"fio_start_us\": 61000900",
            "\"fio_start_us\": 60999999",
        ),
        _ => text,
    };
    let behind: Edit = |name, text| match name {
        "ceiling-point" => swapped(
            text,
            "\"fio_start_us\": 61000900",
            "\"fio_start_us\": 71000001",
        ),
        _ => text,
    };
    for (began, edit) in [(60_999_999, ahead), (71_000_001, behind)] {
        let why = format!("its raw point: it began at {began} by its record");
        refused(
            "ceiling",
            &[&why, "stands at 61000000"],
            &two("hit", "half", edit),
        );
    }
    let unstated: Edit = |name, text| match name {
        "ceiling-point" => swapped(text, "\"fio_start_us\": 61000900, ", ""),
        _ => text,
    };
    let reasons = ["ceiling-point lacks the member fio_start_us"];
    refused("unread", &reasons, &two("hit", "half", unstated));
}

#[test]
fn a_mix_at_saturation_is_offered_its_rate_beside_an_unpaced_raw_side() {
    judged(&[made("mixed", "saturation")]);
    let paced: Edit = |name, text| match name.split_once('-') {
        Some(("raw", at)) if !at.starts_with("state") => text.replace(
            "\"pacing\": null",
            "\"pacing\": {\"asked_per_s\": 99000, \"offered_per_s\": 99000}",
        ),
        _ => text,
    };
    let reasons = [
        "offered rate: 99000 requests",
        "offered rate: 110000 requests",
    ];
    refused("unlike", &reasons, &edited("mixed", "saturation", paced));
    let reasons = ["offered rate: 99000 requests", "offered rate: unpaced"];
    refused("unlike", &reasons, &edited("hit", "saturation", paced));
}

#[test]
fn another_workload_or_metric_is_unlike_and_each_reason_names_its_series_on_one_line() {
    let other: Edit = |name, text| match name {
        "cache-3" => {
            let (ahead, behind) = text
                .split_once("\"workload_sha256\": \"")
                .expect("a digest");
            format!(
                "{ahead}\"workload_sha256\": \"{}{}",
                "a".repeat(64),
                &behind[64..]
            )
        }
        _ => text,
    };
    let ran = "a".repeat(64);
    let second = Made {
        edit: other,
        ..made("hit", "half")
    };
    let calls = [made("hit", "saturation"), second];
    refused(
        "unlike",
        &["series-1/series", &ran, "the series is of"],
        &calls,
    );
    let calls = [made("hit", "saturation"), made("fill", "half")];
    let reasons = ["series-0/series", "series-1/series", "one metric"];
    refused("unlike", &reasons, &calls);
    let machine: Edit = |_, text| text.replace("i9g.24xlarge", "i9g.8xlarge");
    let smaller = Made {
        edit: machine,
        ..made("hit", "half")
    };
    judged(std::slice::from_ref(&smaller));
    let reasons = [
        "series-0/series",
        "series-1/series",
        "i9g.24xlarge",
        "i9g.8xlarge",
    ];
    refused("unlike", &reasons, &[made("hit", "saturation"), smaller]);
    let lines: Edit = |name, text| match name {
        "raw-3" => swapped(text, "i9g.24xlarge", "made\\nSHARE \\u001b[2J"),
        _ => text,
    };
    let (code, _, err, record) = Case::new(&edited("hit", "half", lines)).run();
    assert_eq!((code, err.lines().count()), (Some(1), 1), "{err:?}");
    assert!(
        !err.trim_end_matches('\n').chars().any(char::is_control),
        "{err:?}"
    );
    assert!(said(&record, "refusal.reason").contains("made\nSHARE"));
}

#[test]
fn a_side_s_record_stands_in_one_series_of_a_call_and_the_ceiling_s_point_in_several() {
    let ninety: Edit = |name, text| match name {
        "series" => swapped(text, "\"load\": \"half\"", "\"load\": \"ninety\""),
        "sweep-0" => {
            let ceiling = (CEILING / 2).div_ceil(9) * 10;
            swapped(text, &CEILING.to_string(), &ceiling.to_string())
        }
        _ => text,
    };
    let [copy] = edited("hit", "half", ninety);
    let reasons = [
        "series-0/series and ",
        "series-1/series: raw-0 and raw-0 are one record of two sides",
    ];
    refused("doubled", &reasons, &[made("hit", "half"), copy]);
    let state: Edit = |name, text| match name {
        "raw-3" => refusal(text, "idle"),
        "raw-state-3" => text.replace(" of ninety", " of half"),
        _ => text,
    };
    let [cut] = edited("hit", "ninety", state);
    let reasons = [
        "series-0/series and ",
        "series-1/series: raw-state-3 and raw-state-3 are one record of two sides",
    ];
    refused("doubled", &reasons, &[made("hit", "half"), cut]);
}

#[test]
fn one_ceiling_s_point_behind_one_condition_stands_in_the_series_of_several_loads() {
    let loads = |edit: Edit| {
        ["half", "ninety"]
            .map(|load| two("hit", load, edit))
            .concat()
    };
    let one: Edit = |name, text| match name.starts_with("ceiling") {
        true => text.replace(" of ninety", " of half"),
        false => text,
    };
    let case = Case::new(&loads(one));
    judged_of(&case);
    for name in ["ceiling-point", "ceiling-state"] {
        let read = |series: &str| fs::read(case.scratch.0.join(series).join(name));
        let read = ["series-0", "series-1"].map(|series| read(series).expect("the record"));
        assert_eq!(read[0], read[1], "premise: one {name}");
    }
    let apart: [(&str, Edit); 2] = [
        ("ceiling-point", |name, text| match name {
            "ceiling-point" => text.replace(" of ninety", " of half"),
            _ => text,
        }),
        ("ceiling-state", |name, text| match name {
            "ceiling-state" => text.replace(" of ninety", " of half"),
            _ => text,
        }),
    ];
    for (name, edit) in apart {
        let reason = format!("{name} and {name} are one record of two sides");
        refused("doubled", &[&reason], &loads(edit));
    }
}

#[test]
fn a_ceiling_s_point_is_no_pair_s_side_of_another_series_in_either_order_of_the_call() {
    let loads = ["half", "ninety"]
        .map(|load| two("hit", load, same))
        .concat();
    let mut case = Case::new(&loads);
    let of = |series: &str, name: &str| case.scratch.0.join(series).join(name);
    let point = fs::read(of("series-0", "ceiling-point")).expect("the point");
    let (raw, series) = (of("series-1", "raw-0"), of("series-1", "series"));
    let former = sha256::hex(&fs::read(&raw).expect("the raw side"));
    let text = fs::read_to_string(&series).expect("the series");
    let text = swapped(text, &former, &sha256::hex(&point));
    fs::write(raw, point).expect("the raw side is written");
    fs::write(series, text).expect("the series is written");
    for [first, second] in [["ceiling-point", "raw-0"], ["raw-0", "ceiling-point"]] {
        let reason = format!("{first} and {second} are one record of two sides");
        refused_of(
            &case,
            "doubled",
            &["series-0/series", "series-1/series", &reason],
        );
        case.named.reverse();
    }
}

#[test]
fn a_busy_line_longer_than_its_span_is_unread_and_an_idle_owner_reads_unknown() {
    let long: Edit = |name, text| match name {
        "series" => text.replace("36000000000", "40000000001"),
        _ => text,
    };
    let slow = |edit| {
        [Made {
            rates: vec![0.9; 10],
            edit,
            ..made("hit", "saturation")
        }]
    };
    refused("unread", &["busy for longer than its span"], &slow(long));
    let idle: Edit = |name, text| match name {
        "series" => text.replace("36000000000", "35999999999"),
        _ => text,
    };
    let (_, record) = judged(&slow(idle));
    stated(&record, &[("rows.0.builds.0.limit", "unknown")]);
    let few: Edit = |name, text| match name {
        "sweep-0" => swapped(text, "\"least_in_flight\": 64", "\"least_in_flight\": 65"),
        _ => text,
    };
    let (_, record) = judged(&slow(few));
    stated(&record, &[("rows.0.builds.0.limit", "in-flight")]);
}

#[test]
fn a_void_pair_s_figure_stays_out_of_a_judged_row_and_the_share_is_of_the_ceiling() {
    let mut rates = vec![0.918; 12];
    rates[3] = 0.1;
    let series = Made {
        rates,
        latencies: vec![1.0; 12],
        edit: |name, text| match name.split_once('-') {
            Some(("cache", "3")) => swapped(text, "\"failed\": 0", "\"failed\": 101"),
            Some(("raw", at)) if !at.starts_with("state") => swapped(
                text,
                "\"payload_bytes_per_s\": 6553600000",
                "\"payload_bytes_per_s\": 6684672000",
            ),
            _ => text,
        },
        ..made("hit", "saturation")
    };
    let (_, record) = judged(&[series]);
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "11"),
            ("rows.0.builds.0.ratio", "0.900000"),
            ("rows.0.builds.0.share", "0.918000"),
        ],
    );
    assert_eq!(states(&record, 0, 0), ["met", "missed"]);
}

#[test]
fn a_faulty_share_call_exits_2_by_its_reason_and_writes_no_record() {
    let case = Case::new(&[made("hit", "half")]);
    let (series, taken) = (case.named[0].clone(), case.scratch.0.join("taken"));
    let record = case.scratch.0.join("new");
    fs::write(&taken, "kept").expect("an entry");
    let (series, taken, new) = (series.as_os_str(), taken.as_os_str(), record.as_os_str());
    let word = OsStr::new;
    for (reason, words) in [
        (
            "--series takes a file",
            vec![word("--record"), new, word("--series")],
        ),
        ("--record is missing", vec![word("--series"), series]),
        ("--series is missing", vec![word("--record"), new]),
        (
            "an entry stands at --record",
            vec![word("--series"), series, word("--record"), taken],
        ),
        (
            "--other",
            vec![
                word("--series"),
                series,
                word("--record"),
                new,
                word("--other"),
                new,
            ],
        ),
    ] {
        let (code, out, err) = called(&words);
        assert_eq!((code, out.as_str()), (Some(2), ""), "{reason}: {err}");
        assert!(
            err.contains(reason) && err.contains("usage: measure-host share"),
            "{reason}: {err}"
        );
        assert!(!record.exists(), "{reason}");
    }
    assert_eq!(fs::read_to_string(taken).expect("the entry"), "kept");
}

#[test]
fn a_ceiling_from_a_sweep_alone_stands_behind_the_burst_that_the_pairs_leave_out() {
    let early: Edit = |name, text| match name {
        "sweep-0" => swapped(
            text,
            "\"load_ahead_s\": 20, \"depth\": 32, \"queues\": 2,",
            "\"load_ahead_s\": 19, \"depth\": 32, \"queues\": 2,",
        ),
        _ => text,
    };
    let another: Edit = |name, text| match name {
        "sweep-0" => swapped(
            text,
            "\"load_ahead_s\": 20, \"depth\": 32, \"queues\": 1,",
            "\"load_ahead_s\": 19, \"depth\": 32, \"queues\": 1,",
        ),
        _ => text,
    };
    let behind: Edit = |name, text| match name {
        "sweep-0" => swapped(
            text,
            "\"load_ahead_s\": 20, \"depth\": 32, \"queues\": 2, \
             \"payload_bytes_per_s\": 6553600000}]}]",
            "\"load_ahead_s\": 19, \"depth\": 32, \"queues\": 2, \
             \"payload_bytes_per_s\": 6553600000}, {\"shortest_queue_ms\": 10000, \
             \"read\": {\"ran_ms\": 10000}, \"write\": null, \"parts\": [{}], \"road\": \"spdk\", \
             \"serial\": \"DRIVE0\", \"load_ahead_s\": 20, \"depth\": 16, \"queues\": 2, \
             \"payload_bytes_per_s\": 6553600000}]}]",
        ),
        _ => text,
    };
    for load in ["saturation", "half"] {
        judged(&[made("hit", load)]);
        let reasons = ["stands 19 seconds into the load", "under the 20"];
        refused("ceiling", &reasons, &edited("hit", load, early));
        refused("ceiling", &reasons, &edited("hit", load, behind));
        judged(&edited("hit", load, another));
        judged(&two("hit", load, |name, text| match name {
            "sweep-0" | "sweep-1" => text.replace("\"load_ahead_s\": 20", "\"load_ahead_s\": 19"),
            _ => text,
        }));
    }
}

#[test]
fn a_drive_named_twice_throughout_a_series_is_no_second_drive() {
    let twice: Edit = |_, text| text.replace("DRIVE1", "DRIVE0");
    refused(
        "unread",
        &["names DRIVE0 namespace 1 twice"],
        &two("hit", "half", twice),
    );
}

#[test]
fn a_length_of_no_or_two_forms_and_other_seconds_are_unread_and_a_cutoff_of_two_forms_unlike() {
    let two_lengths: Edit = |name, text| match name {
        "raw-3" => swapped(text, "\"length\": {", "\"length\": {\"bytes\": 7, "),
        _ => text,
    };
    refused(
        "unread",
        &["raw-3 states two lengths"],
        &edited("hit", "half", two_lengths),
    );
    let no_length: Edit = |name, text| match name {
        "raw-3" => swapped(text, "\"length\": {\"seconds\": 30}", "\"length\": {}"),
        _ => text,
    };
    refused(
        "unread",
        &["raw-3 states no length"],
        &edited("hit", "half", no_length),
    );
    let mistyped: Edit = |name, text| match name {
        "raw-3" => swapped(text, "\"length\": {", "\"length\": {\"bytes\": \"7\", "),
        _ => text,
    };
    refused(
        "unread",
        &["another form of length.bytes"],
        &edited("hit", "half", mistyped),
    );
    for load in ["saturation", "half"] {
        let cutoff: Edit = |name, text| match name {
            "ceiling-point" => swapped(text, "\"burst_bytes\": null", "\"burst_bytes\": 9"),
            _ => text,
        };
        refused(
            "unlike",
            &["leaves out 20 seconds, 9 bytes"],
            &two("hit", load, cutoff),
        );
        let whole: Edit = |name, text| match name {
            "ceiling-point" => text.replacen(
                "\"bytes_per_s\": 6553600000",
                "\"bytes_per_s\": 6553600001",
                1,
            ),
            _ => text,
        };
        refused(
            "unread",
            &["they count other seconds"],
            &two("hit", load, whole),
        );
    }
}

#[test]
fn a_ceiling_point_s_payload_rate_that_its_rungs_do_not_sum_to_is_unread() {
    fn apart(text: String) -> String {
        let rung = "\"bytes_per_s\": 6553600000, \"payload_bytes_per_s\": 6553600000";
        let device = "\"bytes_per_s\": 7000000000, \"payload_bytes_per_s\": 6553600000";
        swapped(
            swapped(text, rung, device),
            "\"payload_bytes_per_s\": 13107200000, \"bytes_per_s\": 13107200000",
            "\"payload_bytes_per_s\": 13107200000, \"bytes_per_s\": 14000000000",
        )
    }
    let whole: Edit = |name, text| match name {
        "ceiling-point" => apart(text),
        _ => text,
    };
    let (_, record) = judged(&two("hit", "saturation", whole));
    stated(&record, &[("series.0.ceiling_bytes_per_s", "13107200000")]);
    let point: Edit = |name, text| match name {
        "ceiling-point" => swapped(
            apart(text),
            "\"payload_bytes_per_s\": 13107200000, \"bytes_per_s\"",
            "\"payload_bytes_per_s\": 14000000000, \"bytes_per_s\"",
        ),
        _ => text,
    };
    let reasons = [
        "ceiling-point gives 13107200000 payload bytes a second over its rungs",
        "14000000000 settled: they state other payloads of the same bytes",
    ];
    refused("unread", &reasons, &two("hit", "saturation", point));
}

#[test]
fn a_sweep_s_ceiling_that_its_held_rung_did_not_give_is_unread() {
    fn longer(text: String) -> String {
        swapped(
            text,
            "\"payload_bytes_per_s\": 6553600000}]}]",
            "\"payload_bytes_per_s\": 6553600000}, {\"shortest_queue_ms\": 10000, \
             \"read\": {\"ran_ms\": 10000}, \"write\": null, \"parts\": [{}], \"road\": \"kernel\", \
             \"serial\": \"DRIVE0\", \"load_ahead_s\": 40, \"depth\": 64, \"queues\": 2, \
             \"payload_bytes_per_s\": 7000000000}]}]",
        )
    }
    let held: Edit = |name, text| match name {
        "sweep-0" => longer(text),
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "saturation", held));
    stated(&record, &[("series.0.ceiling_bytes_per_s", "6553600000")]);
    let sweep: Edit = |name, text| match name {
        "sweep-0" => swapped(
            longer(text),
            "\"ceiling\": {\"payload_bytes_per_s\": 6553600000}",
            "\"ceiling\": {\"payload_bytes_per_s\": 7000000000}",
        ),
        _ => text,
    };
    let reasons = [
        "sweep-0: its random-read climb states a ceiling of 7000000000",
        "its held rung gave 6553600000",
    ];
    refused("unread", &reasons, &edited("hit", "saturation", sweep));
    let under: Edit = |name, text| match name {
        "sweep-0" => swapped(
            text,
            "\"ceiling\": {\"payload_bytes_per_s\": 6553600000}",
            "\"ceiling\": {\"payload_bytes_per_s\": 6553599999}",
        ),
        _ => text,
    };
    let reasons = [
        "sweep-0: its random-read climb states a ceiling of 6553599999",
        "its held rung gave 6553600000",
    ];
    refused("unread", &reasons, &edited("hit", "saturation", under));
}

#[test]
fn a_ceiling_of_other_sizes_than_the_series_workload_is_unlike_though_each_cache_side_was_cut() {
    let other: Edit = |name, text| match name.split_once('-') {
        None if name == "sizes" => {
            let text = swapped(
                text,
                "\"object_bytes\": [65536]",
                "\"object_bytes\": [4096]",
            );
            swapped(
                text,
                "\"large_object_bytes\": 65536",
                "\"large_object_bytes\": 4096",
            )
        }
        Some(("cache", at)) if !at.starts_with("state") => cut_early(text),
        _ => text,
    };
    let reasons = [
        "the settings differ in sizes: the series has",
        "sizes: objects of [65536] bytes at weights [1], the large of 65536",
        "sizes: objects of [4096] bytes at weights [1], the large of 4096",
    ];
    refused("unlike", &reasons, &edited("hit", "saturation", other));
}

#[test]
fn a_sweep_of_other_sizes_or_another_condition_is_unlike_its_series_though_every_side_was_cut() {
    fn cut(name: &str, text: String) -> String {
        match name.split_once('-') {
            Some((_, at)) if at.starts_with("state") => text,
            Some(("cache", _)) => cut_early(text),
            Some(("raw", _)) => {
                let text = swapped(text, "\"exit\": 0", "\"exit\": 1");
                swapped(text, "\"refusal\": null", "\"refusal\": \"made\"")
            }
            _ => text,
        }
    }
    let (_, record) = judged(&edited("hit", "saturation", cut));
    stated(&record, &[("series.0.ceiling_bytes_per_s", "6553600000")]);
    let other: Edit = |name, text| match name {
        "sweep-0" => {
            let own = "\"workload_sha256\": \"";
            let (ahead, behind) = text.split_once(own).expect("the split");
            let (_, behind) = behind.split_once('"').expect("the digest's end");
            let digest = sha256::hex(b"a workload of other sizes");
            format!("{ahead}{own}{digest}\"{behind}")
        }
        _ => cut(name, text),
    };
    let climbed = format!(
        "sizes: the sizes of the workload {}",
        sha256::hex(b"a workload of other sizes")
    );
    let reasons = [
        "the settings differ in sizes: the series has",
        "sizes: objects of [65536] bytes at weights [1], the large of 65536",
        &climbed,
    ];
    refused("unlike", &reasons, &edited("hit", "saturation", other));
    let made: Edit = |name, text| match name {
        "sweep-0" => swapped(
            text,
            "\"condition\": {\"name\": \"fresh\"}",
            "\"condition\": {\"name\": \"preconditioned\"}",
        ),
        _ => cut(name, text),
    };
    let reasons = [
        "the settings differ in condition: the series has condition: fresh",
        "the ceiling sweep-0 has",
        "condition: preconditioned",
    ];
    refused("unlike", &reasons, &edited("hit", "saturation", made));
}

#[test]
fn a_rung_over_device_queues_of_one_half_is_unlike_one_over_both() {
    let one_half: Edit = |name, text| match name.split_once('-') {
        Some(("raw", at)) if !at.starts_with("state") => {
            swapped(text, "[[8, 9], [9, 10],", "[[8, 9], [9, 11],")
        }
        _ => text,
    };
    let reasons = [
        "queue spread: 2 device queues, 1 of them odd",
        "2 device queues, 2 of them odd",
    ];
    refused("unlike", &reasons, &edited("hit", "half", one_half));
    let one_queue: Edit = |name, text| match name.split_once('-') {
        Some(("raw", at)) if !at.starts_with("state") => {
            swapped(text, "[[8, 9], [9, 10],", "[[8, 9], [9, 9],")
        }
        _ => text,
    };
    let reasons = [
        "queue spread: 2 device queues, 1 of them odd",
        "1 device queues, 1 of them odd",
    ];
    refused("unlike", &reasons, &edited("hit", "half", one_queue));
    let slice: Edit = |name, text| match name.split_once('-') {
        Some(("raw" | "ceiling", at)) if !at.starts_with("state") => swapped(
            text,
            "\"DRIVE1\", \"nsid\": 1, \"processor_queues\": [[8, 9], [9, 10],",
            "\"DRIVE1\", \"nsid\": 1, \"processor_queues\": [[8, 9], [9, 11],",
        ),
        _ => text,
    };
    let reasons = [
        "the settings differ in queue spread: the ceiling sweep-0 has",
        "queue spread: 2 device queues, 1 of them odd, 2 device queues, 2 of them odd",
    ];
    refused("unlike", &reasons, &two("hit", "half", slice));
    judged(&edited("hit", "half", |name, text| {
        match name.split_once('-') {
            Some(("raw", at)) if !at.starts_with("state") => {
                swapped(text, "[[8, 9], [9, 10],", "[[40, 21], [41, 34],")
            }
            _ => text,
        }
    }));
}

#[test]
fn a_condition_that_ended_at_another_instant_than_the_series_states_is_refused() {
    let again: Edit = |name, text| match name {
        "raw-state-3" => swapped(
            text,
            "\"conditioned_us\": 1401000000",
            "\"conditioned_us\": 1001000000",
        ),
        _ => text,
    };
    let reasons = [
        "raw-state-3 ended its condition at 1001000000",
        "states 1401000000",
    ];
    refused("order", &reasons, &edited("hit", "half", again));
    let own: Edit = |name, text| match name {
        "ceiling-state" => swapped(
            text,
            "\"conditioned_us\": 1000000",
            "\"conditioned_us\": 999999",
        ),
        _ => text,
    };
    let reasons = [
        "ceiling-state ended its condition at 999999",
        "states 1000000",
    ];
    refused("order", &reasons, &two("hit", "half", own));
}

#[test]
fn a_point_that_made_its_condition_itself_is_unlike_one_behind_a_record_of_the_same_name() {
    let made_itself: Edit = |name, text| match name {
        "raw-3" => swapped(text, "as-found", "fresh"),
        _ => text,
    };
    let reasons = ["condition: fresh, which the point made itself"];
    refused("unlike", &reasons, &edited("hit", "half", made_itself));
    let point: Edit = |name, text| match name {
        "ceiling-point" => swapped(text, "as-found", "fresh"),
        _ => text,
    };
    refused("unlike", &reasons, &two("hit", "half", point));
}

#[test]
fn an_owner_s_own_counts_and_a_shape_s_own_members_are_compared_and_not_their_text() {
    let swapped_owners: Edit = |name, text| {
        let own = "\"queue\": {\"pairs_requested\": 2, \"pairs\": 2}";
        let one = "\"queue\": {\"pairs_requested\": 1, \"pairs\": 1}";
        match name.split_once('-') {
            Some(("cache", "3")) => text.replacen(own, one, 1),
            Some(("cache", at)) if !at.starts_with("state") => {
                let (ahead, behind) = text.split_once(own).expect("the first owner's queue");
                format!("{ahead}{own}{}", behind.replacen(own, one, 1))
            }
            _ => text,
        }
    };
    let reasons = ["DRIVE0 asked 1, held 1", "DRIVE0 asked 2, held 2"];
    refused("unlike", &reasons, &two("hit", "half", swapped_owners));
    let shape: Edit = |name, text| match name {
        "cache-3" => swapped(text, "\"read_ops\": 64", "\"read_ops\": \"64\""),
        _ => text,
    };
    refused(
        "unread",
        &["another form of shape"],
        &edited("hit", "half", shape),
    );
    let phases: Edit = |name, text| match name {
        "cache-3" => swapped(text, "[\"load\", \"steady\", ", "[\"load, steady\", "),
        _ => text,
    };
    refused(
        "unread",
        &["another form of run_phases"],
        &edited("hit", "half", phases),
    );
}

#[test]
fn a_mix_at_saturation_takes_no_raw_side_that_was_paced_at_the_cache_s_own_rate() {
    let paced: Edit = |name, text| match name.split_once('-') {
        Some(("raw", at)) if !at.starts_with("state") => text.replace(
            "\"pacing\": null",
            "\"pacing\": {\"asked_per_s\": 110000, \"offered_per_s\": 110000}",
        ),
        _ => text,
    };
    let reasons = ["110000 requests a second, where a mix at saturation asks unpaced"];
    refused("unlike", &reasons, &edited("mixed", "saturation", paced));
}

#[test]
fn a_tail_over_the_kernel_s_road_or_of_a_load_that_was_not_served_reads_no_verdict() {
    let kernel: Edit = |_, text| text.replace("\"road\": \"spdk\"", "\"road\": \"kernel\"");
    let of = |rate: f64, edit: Edit| Made {
        rates: vec![rate; 10],
        latencies: vec![0.36; 10],
        edit,
        ..made("mixed", "ninety")
    };
    let spdk: Edit = same;
    for (rate, edit, delivered, tail, reasons) in [
        (0.99, spdk, "met", "met", &[][..]),
        (0.99, kernel, "met", "no verdict", &["kernel road"][..]),
        (0.42, spdk, "missed", "no verdict", &["load not served"]),
        (
            0.42,
            kernel,
            "missed",
            "no verdict",
            &["kernel road", "load not served"],
        ),
    ] {
        let (_, record) = judged(&[of(rate, edit)]);
        let names = [
            "mixed.ninety.delivered",
            "mixed.ninety.hit-p99",
            "mixed.ninety.fill-p99",
        ];
        for (row, name) in names.into_iter().enumerate() {
            stated(&record, &[(&format!("rows.{row}.row"), name)]);
            let own = if row == 0 { delivered } else { tail };
            assert!(
                states(&record, row, 0).iter().all(|state| state == own),
                "{rate} {name}"
            );
            let why = said(&record, &format!("rows.{row}.builds.0.unjudged"));
            let held = if row == 0 { &[][..] } else { reasons };
            assert_eq!(why == "null", held.is_empty(), "{name}: {why}");
            assert!(
                held.iter().all(|reason| why.contains(reason)),
                "{name}: {why}"
            );
        }
        let ratio = said(&record, "rows.1.builds.0.ratio");
        assert_eq!(ratio, "0.360000");
        assert_ne!(said(&record, "rows.1.builds.0.intended_ratio"), "null");
    }
}

#[test]
fn a_bound_a_hair_under_its_bar_is_undecided_and_names_no_drive() {
    let (low, high) = (6_160_384_000.0, 6_504_869_298.0);
    let series = Made {
        rates: [low / CEILING as f64, high / CEILING as f64].repeat(5),
        ..made("hit", "saturation")
    };
    let (_, record) = judged(&[series]);
    assert_eq!(states(&record, 0, 0), ["met", "undecided"]);
    assert_ne!(said(&record, "rows.0.builds.0.limit"), "drive");
}

#[test]
fn a_void_pair_is_the_cache_s_own_fault_where_its_side_alone_failed() {
    macro_rules! at_both {
        ($edit:expr) => {
            |name, text| match name {
                "cache-3" | "cache-4" => $edit(text),
                _ => text,
            }
        };
    }
    let rows: [(&str, &str, bool, Edit); 11] = [
        ("segment-untrusted", "half", true, |name, text| match name {
            "cache-3" | "cache-4" => {
                let text = swapped(text, "\"failed\": 0", "\"failed\": 101");
                let own = "\"clock\": \"segment-untrusted\"";
                swapped(text, "\"clock\": \"segment\"", own)
            }
            "series" => {
                let text = swapped(text, "\"first_us\": 1261000900", "\"first_us\": 1271000001");
                swapped(text, "\"first_us\": 1861000900", "\"first_us\": 1871000001")
            }
            _ => text,
        }),
        ("short", "saturation", false, |name, text| match name {
            "raw-3" | "raw-4" => raw_settled_null(text),
            "cache-3" | "cache-4" => {
                let text = settled_null(text, "\"saturation\", \"begin");
                let own = "\"clock\": \"segment-untrusted\"";
                swapped(text, "\"clock\": \"segment\"", own)
            }
            _ => text,
        }),
        (
            "queue",
            "half",
            true,
            at_both!(|text| refusal(text, "queue")),
        ),
        (
            "unlike",
            "half",
            false,
            at_both!(|text| refusal(text, "unlike")),
        ),
        (
            "short",
            "saturation",
            true,
            at_both!(|text| settled_null(text, "\"saturation\", \"begin")),
        ),
        ("short", "saturation", false, |name, text| match name {
            "raw-3" | "raw-4" => raw_settled_null(text),
            "cache-3" | "cache-4" => settled_null(text, "\"saturation\", \"begin"),
            _ => text,
        }),
        (
            "segment-untrusted",
            "half",
            false,
            at_both!(|text| {
                swapped(
                    text,
                    "\"clock\": \"segment\"",
                    "\"clock\": \"segment-untrusted\"",
                )
            }),
        ),
        (
            "segment-untrusted",
            "half",
            true,
            at_both!(|text| {
                let text = swapped(text, "\"failed\": 0", "\"failed\": 101");
                swapped(
                    text,
                    "\"clock\": \"segment\"",
                    "\"clock\": \"segment-untrusted\"",
                )
            }),
        ),
        (
            "idle",
            "half",
            true,
            at_both!(|text: String| {
                let (ahead, behind) = text.split_once("\"hits\": {\"count\": ").expect("the hits");
                let (_, behind) = behind.split_once(',').expect("their count's end");
                format!("{ahead}\"hits\": {{\"count\": 0,{behind}")
            }),
        ),
        ("band", "saturation", false, |name, text| match name {
            "raw-3" | "raw-4" => swapped(
                text,
                "\"payload_bytes_per_s\": 6553600000",
                "\"payload_bytes_per_s\": 0",
            ),
            _ => text,
        }),
        ("cut", "half", false, |name, text| match name {
            "raw-2" | "raw-4" => swapped(text, "\"exit\": 0", "\"exit\": 1"),
            "series" => {
                let mut kept = String::new();
                let mut sides = text.split("\"cache\": {");
                kept += sides.next().expect("the head");
                for (at, side) in sides.enumerate() {
                    if [2, 4].contains(&at) {
                        let (_, rest) = side.split_once("]}").expect("the side's end");
                        kept += &format!("\"cache\": null{rest}");
                    } else {
                        kept += &format!("\"cache\": {{{side}");
                    }
                }
                kept
            }
            _ => text,
        }),
    ];
    for (word, load, own, edit) in rows {
        let (_, record) = judged(&twelve("hit", load, edit));
        let void = |at: usize, name: &str| said(&record, &format!("series.0.voids.{at}.{name}"));
        for at in [0, 1] {
            assert_eq!(
                [void(at, "word"), void(at, "cache")],
                [word.to_owned(), own.to_string()]
            );
        }
        let judged = states(&record, 0, 0).iter().all(|state| state == "met");
        assert_eq!(judged, !own, "{word} {own}: {record:?}");
        if word == "segment-untrusted" {
            let (reason, failed) = (void(0, "reason"), "; its own fault is failed: ");
            assert_eq!(reason.contains(failed), own, "{reason}");
        }
    }
    let late: Edit = |name, text| match name {
        "cache-3" | "cache-4" => swapped(
            text,
            "\"clock\": \"segment\"",
            "\"clock\": \"segment-untrusted\"",
        ),
        "series" => {
            let text = swapped(text, "\"first_us\": 1261000900", "\"first_us\": 1271000001");
            swapped(text, "\"first_us\": 1861000900", "\"first_us\": 1871000001")
        }
        _ => text,
    };
    let (_, record) = judged(&twelve("hit", "half", late));
    assert_eq!(states(&record, 0, 0), ["met", "met"]);
    stated(
        &record,
        &[
            ("series.0.voids.0.word", "segment-untrusted"),
            ("series.0.voids.0.cache", "false"),
            ("series.0.voids.1.cache", "false"),
        ],
    );
}

#[test]
fn a_cache_record_that_contradicts_itself_or_lacks_its_end_is_unread() {
    let rows: [(&str, &str, Edit); 6] = [
        (
            "half",
            "refused by the unknown word odd",
            |name, text| match name {
                "cache-3" => refusal(text, "odd"),
                _ => text,
            },
        ),
        (
            "saturation",
            "counts no request in phases.2",
            |name, text| match name {
                "cache-3" => text.replace("\"all\": 100000", "\"all\": 0"),
                _ => text,
            },
        ),
        (
            "saturation",
            "settles behind its phases.2",
            |name, text| match name {
                "cache-3" => swapped(
                    text,
                    "\"begin_us\": 1361001000,",
                    "\"begin_us\": 1999001000,",
                ),
                _ => text,
            },
        ),
        (
            "half",
            "lacks the member extent.end_us",
            |name, text| match name {
                "cache-3" => swapped(
                    text,
                    "\"end_us\": 1371001000}, \"refusal",
                    "\"end\": 7}, \"refusal",
                ),
                _ => text,
            },
        ),
        (
            "half",
            "lacks the member phases.2.end_us",
            |name, text| match name {
                "cache-3" => {
                    let text = swapped(text, "\"extent\"", "\"extents\"");
                    let (ahead, behind) = text
                        .rsplit_once("\"end_us\": 1371001000, ")
                        .expect("an end");
                    format!("{ahead}{behind}")
                }
                _ => text,
            },
        ),
        (
            "half",
            "holds no whole number at fio_start_us",
            |name, text| match name {
                "raw-3" => swapped(
                    text,
                    "\"fio_start_us\": ",
                    "\"fio_start_us\": null, \"was\": ",
                ),
                _ => text,
            },
        ),
    ];
    for (load, reason, edit) in rows {
        refused("unread", &[reason], &edited("hit", load, edit));
    }
}

fn halved(text: String, end_us: u64) -> String {
    let text = swapped(text, "\"bytes\": 65536000000", "\"bytes\": 32768000000");
    let own = format!("\"end_us\": {end_us}, \"owners\"");
    swapped(text, "\"end_us\": 1371001000, \"owners\"", &own)
}

#[test]
fn a_settled_window_of_five_seconds_is_whole_and_one_microsecond_less_is_short() {
    let five: Edit = |name, text| match name {
        "cache-3" => halved(text, 1_366_001_000),
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "saturation", five));
    stated(&record, &[("rows.0.builds.0.pairs", "10")]);
    let less: Edit = |name, text| match name {
        "cache-3" => halved(text, 1_366_000_999),
        _ => text,
    };
    let (_, record) = judged(&edited("hit", "saturation", less));
    stated(
        &record,
        &[
            ("series.0.voids.0.word", "short"),
            ("rows.0.builds.0.pairs", "9"),
        ],
    );
}

#[test]
fn a_run_s_own_begin_and_end_decide_its_time_and_a_record_without_them_its_shared_window() {
    let begun = |edit: Edit| {
        let (_, record) = judged(&edited("hit", "half", edit));
        said(&record, "rows.0.builds.0.pairs")
    };
    let late: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"begin_us\": 1261001000, \"end_us\": 1371001000}",
            "\"begin_us\": 1271000001, \"end_us\": 1371001000}",
        ),
        _ => text,
    };
    let last: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"begin_us\": 1261001000, \"end_us\": 1371001000}",
            "\"begin_us\": 1271000000, \"end_us\": 1371001000}",
        ),
        _ => text,
    };
    let bare: Edit = |name, text| match name.split_once('-') {
        Some(("cache", at)) if !at.starts_with("state") => {
            swapped(text, "\"extent\"", "\"extents\"")
        }
        _ => text,
    };
    let again: Edit = |name, text| match name {
        "raw-3" => swapped(
            text,
            "\"fio_start_us\": 1461000900",
            "\"fio_start_us\": 1061000900",
        ),
        _ => text,
    };
    assert_eq!(
        [begun(late), begun(last), begun(bare), begun(again)],
        ["9", "10", "10", "9"]
    );
    let behind: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "\"end_us\": 1371001000}, \"refusal",
            "\"end_us\": 1401000000}, \"refusal",
        ),
        _ => text,
    };
    refused(
        "order",
        &["ahead of the work at 1401000000"],
        &edited("hit", "half", behind),
    );
}

#[test]
fn a_refused_side_with_no_clock_leaves_a_series_of_untrusted_clocks_whole() {
    let clocks: Edit = |name, text| match name.split_once('-') {
        Some(("cache", "3")) => {
            let text = refusal(text, "apart");
            swapped(text, "\"clock\": \"segment\"", "\"clock\": null")
        }
        Some(("cache", at)) if !at.starts_with("state") => swapped(
            text,
            "\"clock\": \"segment\"",
            "\"clock\": \"segment-untrusted\"",
        ),
        _ => text,
    };
    let (_, record) = judged(&twelve("hit", "half", clocks));
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "11"),
            ("series.0.voids.0.word", "apart"),
        ],
    );
    let kept: Edit = |name, text| match name.split_once('-') {
        Some(("cache", "state-3")) => swapped(text, "\"exit\": 0", "\"exit\": 1"),
        Some(("cache", "3")) => text,
        Some(("cache", at)) if !at.starts_with("state") => swapped(
            text,
            "\"clock\": \"segment\"",
            "\"clock\": \"segment-untrusted\"",
        ),
        _ => text,
    };
    let (_, record) = judged(&twelve("hit", "half", kept));
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "11"),
            ("series.0.voids.0.word", "cut"),
        ],
    );
}

#[test]
fn a_settled_part_that_leaves_out_an_owner_is_unread() {
    let short: Edit = |name, text| match name {
        "cache-3" => {
            let own = "\"settled\": {\"burst_s\": 20, \"burst_bytes\": null, \"owners\": [";
            let mut kept = String::new();
            let mut parts = text.split(own);
            kept += parts.next().expect("the head");
            for part in parts {
                let (_, rest) = part.split_once("}, ").expect("the second owner");
                kept += own;
                kept += rest;
            }
            kept
        }
        _ => text,
    };
    let reasons = ["cache-3: phases.2.settled is not of each owner"];
    refused("unread", &reasons, &two("hit", "saturation", short));
    let renamed: Edit = |name, text| match name {
        "cache-3" => swapped(
            text,
            "{\"serial\": \"DRIVE1\", \"bytes\": 65536000000",
            "{\"serial\": \"DRIVE9\", \"bytes\": 65536000000",
        ),
        _ => text,
    };
    refused("unread", &reasons, &two("hit", "saturation", renamed));
}

#[test]
fn a_side_of_another_condition_than_the_series_states_is_refused_with_both_printed() {
    let pair: Edit = |name, text| match name {
        "raw-state-3" | "cache-state-3" => swapped(text, "fresh", "sustained"),
        _ => text,
    };
    let reasons = [
        "the settings differ in condition: the series has condition: fresh",
        "the raw side of pair 4 has",
        "condition: sustained",
    ];
    refused("unlike", &reasons, &edited("hit", "half", pair));
    let cache: Edit = |name, text| match name {
        "cache-state-3" => swapped(text, "fresh", "sustained"),
        _ => text,
    };
    let reasons = [
        "the settings differ in condition: the series has condition: fresh",
        "the cache side of pair 4 has",
        "condition: sustained",
    ];
    refused("unlike", &reasons, &edited("hit", "half", cache));
}
