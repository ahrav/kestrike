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

    fn sweep(&self, drive: u64, sizes: &str) -> String {
        let machine = Made {
            drives: 1,
            ..self.clone()
        }
        .machine("sweep");
        let machine = machine.replace("DRIVE0", &format!("DRIVE{drive}"));
        let digest = sha256::hex(sizes.as_bytes());
        let rung = |depth: u64, queues: u64, rate: u64| {
            format!(
                "{{\"road\": \"kernel\", \"serial\": \"DRIVE{drive}\", \"load_ahead_s\": 20, \
                 \"depth\": {depth}, \"queues\": {queues}, \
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

    fn settled_owners(&self, bytes_per_s: u64, begin_us: u64) -> String {
        let owners = (0..self.drives).map(|at| {
            format!(
                "{{\"serial\": \"DRIVE{at}\", \"bytes\": {}, \"bytes_per_s\": {bytes_per_s}}}",
                bytes_per_s * 10
            )
        });
        let owners = owners.collect::<Vec<_>>().join(", ");
        let settled = self.settled(bytes_per_s * self.drives);
        swapped(
            settled,
            "\"begin_us\": 25000000",
            &format!("\"owners\": [{owners}], \"begin_us\": {begin_us}"),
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
        let side = "{\"p90_ns\": 500000, \"p99_ns\": 1000000}";
        let rungs = (0..self.drives).map(|at| {
            format!(
                "{{\"road\": \"kernel\", \"serial\": \"DRIVE{at}\", \"nsid\": 1, \
                 \"load\": \"{}\", \
                 \"depth\": 32, \"queues\": 2, \"pacing\": {pacing}, \
                 \"requests_per_s\": {requests}, \"bytes_per_s\": {payload}, \
                 \"payload_bytes_per_s\": {payload}, \"read\": {side}, \"write\": {side}, \
                 \"parts\": [{{\"size\": {OBJECT}, \"read\": {side}, \"write\": {side}}}]}}",
                self.pattern()
            )
        });
        let rungs = rungs.collect::<Vec<_>>().join(", ");
        format!(
            "{{{}, \"condition\": {{\"name\": \"as-found\"}}, \
             \"split\": {{\"workload_sha256\": \"{digest}\"}}, \"length\": {}, {}, \
             \"rungs\": [{rungs}]}}",
            self.machine("point"),
            self.length(),
            self.settled(payload * self.drives)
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
        let shares = (0..self.drives)
            .map(|at| format!("{{\"serial\": \"DRIVE{at}\", \"bytes_per_s\": {total}}}"));
        let shares = shares.collect::<Vec<_>>().join(", ");
        let us = |base: f64| (base * self.latencies[at]).round() as u64;
        let ranks = format!(
            "{{\"p90\": {{\"value\": {}}}, \"p99\": {{\"value\": {}}}}}",
            us(500.0),
            us(1000.0)
        );
        let rate = (self.requests_per_s() * self.drives * 30) as f64;
        let count = (rate * self.rates[at]).round() as u64;
        let split =
            format!("{{\"count\": {count}, \"submit_us\": {ranks}, \"intended_us\": {ranks}}}");
        let split = format!(
            "\"latency\": {{\"hits\": {split}, \"large_hits\": {split}, \"fills\": {split}}}, "
        );
        let phase = |name: &str, place: u64, more: &str| {
            let begin = released_us + 1_000 + place * 40_000_000;
            let end = begin + 30_000_000;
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
             \"compare\": \"edges\", \"clock\": \"trusted\", \"journal\": \"closed\", \
             \"run_phases\": [\"load\", \"steady\", \"saturation\"], \
             \"owners\": [{}], \"phases\": [{}], \"latency\": {{\"count\": {}}}, \
             \"refusal\": null, \"exit\": 0}}",
            self.commit,
            sha256::hex(self.commit.as_bytes()),
            owners.collect::<Vec<_>>().join(", "),
            phases.join(", "),
            count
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
                let own = format!("{{\"made\": \"{name}\", ");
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
                let record = file("ceiling-point", made.point(share, &sizes, false)).1;
                side(0, record, file("ceiling-state", state(0)).1, "")
            });
            let paced = made.load != "saturation";
            let raw_share = made.point_share.unwrap_or(1.0);
            let pairs = (0..made.rates.len()).map(|at| {
                let raw = made.point(raw_share, &sizes, paced);
                let raw = file(&format!("raw-{at}"), raw).1;
                let raw_first = (made.raw_first)(at);
                let slot = 2 * at + usize::from(made.point_share.is_some());
                let (raw_slot, cache_slot) = match raw_first {
                    true => (slot, slot + 1),
                    false => (slot + 1, slot),
                };
                let host = made.host(at, &workload, start(cache_slot) + 60_000_000);
                let host = file(&format!("cache-{at}"), host).1;
                let raw_state = file(&format!("raw-state-{at}"), state(raw_slot)).1;
                let host_state = file(&format!("cache-state-{at}"), state(cache_slot)).1;
                let (word, phase) = match made.metric {
                    "fill" => ("FILL-BUSY", "load"),
                    _ => ("BUSY", "saturation"),
                };
                let busy = format!(
                    ", \"busy\": [\"{word} {{\\\"phase\\\":\\\"{phase}\\\",\
                     \\\"busy_ns\\\":36000000000,\\\"span_us\\\":40000000}}\"]"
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
        Value::Bool(held) => held.to_string(),
        Value::Null => "null".to_owned(),
        other => panic!("{path} is {other:?}"),
    }
}

fn judged(series: &[Made]) -> Value {
    let (code, out, err, record) = Case::new(series).run();
    assert_eq!((code, out.as_str(), err.as_str()), (Some(0), "", ""));
    record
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
}

fn edited(metric: &'static str, load: &'static str, edit: Edit) -> [Made; 1] {
    [Made {
        edit,
        ..made(metric, load)
    }]
}

#[test]
fn two_drives_at_0_95_of_their_summed_sweeps_are_judged_against_the_point_over_both() {
    let series = Made {
        drives: 2,
        point_share: Some(0.95),
        rates: vec![0.95; 10],
        ..made("hit", "saturation")
    };
    let record = judged(std::slice::from_ref(&series));
    stated(&record, &[("series.0.ceiling_bytes_per_s", "12451840000")]);
    let alone = Made {
        point_share: None,
        ..series
    };
    refused("ceiling", &["no raw point over them all"], &[alone]);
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
                let phase = ", {\"serial\": \"DRIVE1\", \"bytes_per_s\": 6553600000}";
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
    let record = judged(&[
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
    judged(&edited("hit", "half", planned));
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
        "cache-0" => swapped(text, "\"trusted\"", "\"segment-untrusted\""),
        _ => text,
    }));
    judged(&edited("hit", "half", |_, text| {
        text.replace("\"trusted\"", "\"segment-untrusted\"")
    }));
}

fn cut_early(text: String) -> String {
    let text = swapped(text, "\"exit\": 0", "\"exit\": 1");
    let own = "\"refusal\": {\"word\": \"apart\", \"reason\": \"made\"}";
    let text = swapped(text, "\"refusal\": null", own);
    swapped(text, "\"clock\": \"trusted\"", "\"clock\": null")
}

#[test]
fn a_run_cut_early_with_no_clock_leaves_the_untrusted_sides_builds_compared() {
    let clocks: Edit = |name, text| match name.split_once('-') {
        Some(("cache", "3")) => cut_early(text),
        Some(("cache", at)) if !at.starts_with("state") => {
            let own = "\"clock\": \"segment-untrusted\"";
            let text = swapped(text, "\"clock\": \"trusted\"", own);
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
    let twice: Edit =
        |name, text| text.replace(&format!("\"made\": \"{name}\""), "\"made\": \"one\"");
    refused(
        "doubled",
        &["are one record of two sides"],
        &edited("hit", "half", twice),
    );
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
            "\"owners\": [{\"serial\": \"DRIVE0\", \"bytes_per_s\"",
            "\"owners\": [{\"serial\": \"DRIVE9\", \"bytes_per_s\"",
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
            "\"road\": \"kernel\", \"serial\": \"DRIVE0\"",
            "\"road\": \"kernel\", \"serial\": \"DRIVE9\"",
        ),
        _ => text,
    };
    refused(
        "unread",
        &["raw-3 holds no one rung for each drive"],
        &edited("hit", "half", rung),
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
    }
    let idle: Edit = |name, text| match name {
        "ceiling-point" => {
            let own = "\"bytes_per_s\": 6553600000, \"payload";
            let text = text.replacen(own, "\"bytes_per_s\": 1000, \"payload", 1);
            text.replacen(own, "\"bytes_per_s\": 13107199000, \"payload", 1)
        }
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
    for load in ["saturation", "half"] {
        judged(&[made("hit", load)]);
        let reasons = ["stands 19 seconds into the load", "under the 20"];
        refused("ceiling", &reasons, &edited("hit", load, early));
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
fn a_length_or_a_cutoff_of_two_forms_and_rungs_that_count_other_seconds_are_unread() {
    let two_lengths: Edit = |name, text| match name {
        "raw-3" => swapped(text, "\"length\": {", "\"length\": {\"bytes\": 7, "),
        _ => text,
    };
    refused(
        "unread",
        &["raw-3 states two lengths"],
        &edited("hit", "half", two_lengths),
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
    let record = judged(&two("hit", "saturation", whole));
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
        "14000000000 settled",
    ];
    refused("unread", &reasons, &two("hit", "saturation", point));
}

#[test]
fn a_sweep_s_ceiling_that_its_held_rung_did_not_give_is_unread() {
    fn longer(text: String) -> String {
        swapped(
            text,
            "\"payload_bytes_per_s\": 6553600000}]}]",
            "\"payload_bytes_per_s\": 6553600000}, {\"road\": \"kernel\", \
             \"serial\": \"DRIVE0\", \"load_ahead_s\": 40, \"depth\": 64, \"queues\": 2, \
             \"payload_bytes_per_s\": 7000000000}]}]",
        )
    }
    let held: Edit = |name, text| match name {
        "sweep-0" => longer(text),
        _ => text,
    };
    let record = judged(&edited("hit", "saturation", held));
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
fn a_sweep_of_another_workload_s_sizes_is_unlike_its_series_though_every_side_was_cut() {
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
    let record = judged(&edited("hit", "saturation", cut));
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
    let reasons = ["phases.2.settled is not of each owner"];
    refused("unread", &reasons, &two("hit", "saturation", short));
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
}
