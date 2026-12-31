use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::time::Duration;

use super::super::super::share::{self, Load, Metric};
use super::super::super::start::{Asked as Owners, Ended, Owner, Ran};
use super::super::plan::{Asked, Ceiling, Plan};
use super::{Host, Run, kept};
use crate::environ::{self, Environ};
use crate::measure::reader::{Value, parse};
use crate::measure::sha256;
use crate::measure::workload::Workload;
use crate::paths::tests::Scratch;
use crate::tools::measure_raw::made;

const REBOOT_ASKED: &str = "no proof that these drives are free, so reboot the host first, by a platform reset \
                            and no kexec, which resets no drive: DRIVE0: ";
const PER_S: u64 = 6_825_550_000;
const SPAN: u64 = 64 << 30;

thread_local! {
    static NOW_US: Cell<u64> = const { Cell::new(0) };
}

struct StandIn {
    now_us: Cell<u64>,
    log: RefCell<Vec<String>>,
    away: Cell<bool>,
    late_us: Cell<u64>,
    signal: Cell<Option<i32>>,
    environs: RefCell<Vec<Environ>>,
    kind: Cell<&'static str>,
    words: RefCell<Vec<OsString>>,
    limits: RefCell<Vec<(String, u64)>>,
    fault: Cell<(&'static str, &'static str)>,
    span: Cell<u64>,
    per_s: Cell<u64>,
    pointed: Cell<bool>,
    unclocked: Cell<bool>,
    producer: Option<made::Cell>,
}

fn given(args: &[OsString]) -> HashMap<String, Vec<String>> {
    let mut given = HashMap::<String, Vec<String>>::new();
    let words: Vec<&str> = args
        .iter()
        .map(|word| word.to_str().expect("UTF-8"))
        .collect();
    let mut at = 1;
    while at < words.len() {
        let value = words.get(at + 1).filter(|value| !value.starts_with("--"));
        let own = given.entry(words[at].to_owned()).or_default();
        own.extend(value.map(|value| value.to_string()));
        at += 1 + usize::from(value.is_some());
    }
    given
}

impl StandIn {
    fn new() -> StandIn {
        StandIn {
            now_us: Cell::new(5_000_000),
            log: RefCell::default(),
            away: Cell::new(false),
            late_us: Cell::new(0),
            signal: Cell::new(None),
            environs: RefCell::default(),
            kind: Cell::new("nvme"),
            words: RefCell::default(),
            limits: RefCell::default(),
            fault: Cell::new(("", "")),
            span: Cell::new(SPAN),
            per_s: Cell::new(PER_S),
            pointed: Cell::new(false),
            unclocked: Cell::new(false),
            producer: None,
        }
    }

    fn producing(per_s: u64, behavior: &str, span: u64) -> StandIn {
        let mut producer = made::Cell::new("measure-host-run-produced");
        producer.write("behavior", behavior);
        for drive in ["drive0", "drive1"] {
            let drive = fs::OpenOptions::new().write(true).open(producer.at(drive));
            let sized = drive.and_then(|drive| drive.set_len(span));
            sized.expect("the drive's length");
        }
        let pause = |length: Duration| NOW_US.set(NOW_US.get() + length.as_micros() as u64);
        producer.timed(|| Ok(NOW_US.get()), pause);
        let host = StandIn {
            producer: Some(producer),
            ..StandIn::new()
        };
        host.span.set(span);
        host.per_s.set(per_s);
        host
    }

    fn produced(&self, producer: &made::Cell, args: &[OsString]) -> u8 {
        NOW_US.set(self.now_us.get() + 1_000);
        let word = args[0].to_str().expect("a word");
        self.log.borrow_mut().push(word.to_owned());
        let ran = producer.worded(args);
        let load_us = if word == "point" { 60_000_000 } else { 0 };
        self.now_us.set(NOW_US.get() + load_us);
        assert_eq!(ran, Ok(()), "{args:?}");
        0
    }

    fn place(&self, serial: &str, turn: usize) -> String {
        match &self.producer {
            Some(producer) => {
                let drive = serial.replace("SERIAL", "drive");
                producer.at(&drive).display().to_string()
            }
            None => format!("/dev/{serial}-{turn}"),
        }
    }

    fn faulty(record: &'static str, fault: &'static str) -> StandIn {
        let host = StandIn::new();
        host.fault.set((record, fault));
        host
    }

    fn holds(&self, record: &str, fault: &str) -> bool {
        let (own, faults) = self.fault.get();
        own == record && faults.split(" and ").any(|own| own == fault)
    }

    fn passed(&self, us: u64) -> u64 {
        self.now_us.set(self.now_us.get() + us);
        self.now_us.get()
    }
}

fn machine(word: &str, serials: &[String], span: u64) -> String {
    let drives = serials.iter().map(|serial| {
        format!(
            "{{\"serial\": \"{serial}\", \"nsid\": 1, \"bytes\": {span}, \"span_bytes\": {span}, \
             \"processor_queues\": [[2, 1], [3, 2]], \
             \"write_cache\": \"write through\"}}"
        )
    });
    let drives = drives.collect::<Vec<_>>().join(", ");
    format!(
        "\"form\": 1, \"word\": \"{word}\", \"instance_type\": \"{}\", \"boot_id\": \"{}\", \"drives\": [{drives}], \
         \"refusal\": null, \"exit\": 0",
        made::PRODUCT.trim(),
        made::BOOT.trim()
    )
}

fn number(given: &HashMap<String, Vec<String>>, flag: &str) -> Option<u64> {
    given.get(flag).map(|value| value[0].parse().expect(flag))
}

fn settled(given: &HashMap<String, Vec<String>>, per_s: u64, begin_us: u64) -> String {
    let bytes = number(given, "--burst-bytes");
    let seconds = number(given, "--burst-s").filter(|_| bytes.is_none());
    let null = |value: Option<u64>| value.map_or("null".to_owned(), |value| value.to_string());
    format!(
        "\"settled\": {{\"begin_us\": {begin_us}, \"burst_s\": {}, \"burst_bytes\": {}, \"bytes_per_s\": {per_s}, \
         \"payload_bytes_per_s\": {per_s}}}",
        null(seconds),
        null(bytes)
    )
}

impl Host for StandIn {
    fn now_us(&self) -> Result<u64, String> {
        let read = !self.unclocked.get();
        read.then(|| self.now_us.get()).ok_or("no clock".to_owned())
    }

    fn raw(&self, args: &[OsString]) -> u8 {
        if let Some(producer) = &self.producer {
            return self.produced(producer, args);
        }
        let (word, given) = (args[0].to_str().expect("a word"), given(args));
        let serials = given["--drive"].iter();
        let serials: Vec<String> = serials
            .map(|drive| drive.split_once('=').expect("a drive").1.to_owned())
            .collect();
        let turn = self.log.borrow().len() - usize::from(word == "point");
        for (at, (drive, serial)) in given["--drive"].iter().zip(&serials).enumerate() {
            let named = match turn {
                0 => format!("/dev/nvme{at}n1={serial}"),
                turn => format!("/dev/{serial}-{turn}={serial}"),
            };
            assert_eq!(*drive, named, "the caller's own path opens the run");
        }
        let record = Path::new(&given["--record"][0]);
        let record = record.file_name().and_then(|name| name.to_str());
        let record = record.expect("a name").to_owned();
        let limit = number(&given, "--limit-s").expect("a limit");
        self.limits.borrow_mut().push((record.clone(), limit));
        let span = number(&given, "--span").expect("a span");
        let head = machine(word, &serials, span);
        let again = if given.contains_key("--again") {
            " again"
        } else {
            ""
        };
        self.log.borrow_mut().push(format!("{word}{again}"));
        let text = if word == "condition" {
            let end = self.passed(7_000_000);
            let name = &given["--condition"][0];
            format!(
                "{{{head}, \"condition\": {{\"name\": \"{name}\"}}, \"conditioned_us\": {end}}}"
            )
        } else {
            let at = number(&given, "--start-at-us").expect("an instant");
            self.now_us.set(self.now_us.get().max(at));
            let sizes = fs::read(&given["--workload"][0]).expect("the sizes");
            let rate = number(&given, "--rate");
            let requests = rate.unwrap_or(PER_S * 2 / 136_511);
            let payload = rate.map_or(PER_S, |rate| rate * 136_511 / 2);
            let pacing =
                rate.map(|rate| format!("{{\"asked_per_s\": {rate}, \"offered_per_s\": {rate}}}"));
            let side = |requests: u64| {
                format!(
                    "{{\"ran_ms\": 10000, \"requests\": {requests}, \"p90_ns\": 300000, \
                     \"p99_ns\": 700000}}"
                )
            };
            // A mix states all its requests under its reads.
            let written = match given["--load"][0].as_str() {
                "sequential-write" => 10 * requests,
                _ => 0,
            };
            let (read, write) = (side(10 * requests), side(written));
            let rungs = serials.iter().map(|serial| {
                format!(
                    "{{\"serial\": \"{serial}\", \"nsid\": 1, \"road\": \"kernel\", \"load\": \"{}\", \
                     \"depth\": {}, \"queues\": {}, \"pacing\": {}, \"requests_per_s\": {requests}, \
                     \"bytes_per_s\": {payload}, \"payload_bytes_per_s\": {payload}, \
                     \"read\": {read}, \"write\": {write}, \"shortest_queue_ms\": 10000, \
                     \"parts\": [{{\"size\": 241664, \"read\": {read}, \"write\": {write}}}]}}",
                    given["--load"][0],
                    given["--depth"][0],
                    given["--queues"][0],
                    pacing.clone().unwrap_or("null".to_owned())
                )
            });
            let rungs = rungs.collect::<Vec<_>>().join(", ");
            let length = match number(&given, "--bytes") {
                Some(bytes) => format!("{{\"bytes\": {bytes}}}"),
                None => format!("{{\"seconds\": {}}}", given["--seconds"][0]),
            };
            let start = self.passed(400);
            self.passed(30_000_000);
            format!(
                "{{{head}, \"condition\": {{\"name\": \"as-found\"}}, \
                 \"split\": {{\"workload_sha256\": \"{}\"}}, \"length\": {length}, \
                 \"fio_start_us\": {start}, {}, \"rungs\": [{rungs}]}}",
                sha256::hex(&sizes),
                settled(&given, payload * serials.len() as u64, start)
            )
        };
        let end = self.now_us.get();
        let (from, to) = match self.fault.get() {
            (own, _) if own != record => (String::new(), String::new()),
            (_, "ahead") => (format!("_us\": {end}"), "_us\": 1".to_owned()),
            (_, "behind") => (format!("_us\": {end}"), format!("_us\": {}", u64::MAX)),
            (_, "write back") => ("write through".to_owned(), "write back".to_owned()),
            (_, "resized") => (
                format!("\"bytes\": {span}"),
                format!("\"bytes\": {}", span + 4096),
            ),
            (_, "unstated") => ("fio_start_us".to_owned(), "fio_starts".to_owned()),
            (_, "refused" | "unlike its end") => {
                ("\"exit\": 0".to_owned(), "\"exit\": 1".to_owned())
            }
            (_, "idle") => {
                let rates = |rate: u64| {
                    format!("\"bytes_per_s\": {rate}, \"payload_bytes_per_s\": {rate}, \"read\"")
                };
                (rates(PER_S), rates(5))
            }
            (_, "slow") => {
                let start = end - 30_000_000;
                (
                    format!("_us\": {start}"),
                    format!("_us\": {}", start + 2_000_000),
                )
            }
            _ => (String::new(), String::new()),
        };
        let text = match from.is_empty() {
            true => text,
            false if self.holds(&record, "idle") => text
                .replacen(&from, &to, 1)
                .replace(&(2 * PER_S).to_string(), &(PER_S + 5).to_string()),
            false => text.replace(&from, &to),
        };
        fs::write(&given["--record"][0], text).expect("the record");
        if self.holds(&record, "signal") {
            self.signal.set(Some(15));
        }
        let failed = ["refused", "unsaved"].map(|fault| self.holds(&record, fault));
        u8::from(failed.contains(&true))
    }

    fn judge(&self, args: &[OsString]) -> u8 {
        let given = given(args);
        let workload = fs::read(&given["--workload"][0]).expect("the workload");
        let read = Workload::read(&workload).expect("a workload");
        let serials = given["--unit"].iter();
        let serials: Vec<&str> = serials
            .map(|unit| unit.rsplit_once('=').expect("a unit").1)
            .collect();
        let owners = serials.iter().enumerate();
        let owners = owners.map(|(at, serial)| {
            format!("{{\"serial\": \"{serial}\", \"namespace\": \"nvme{at}n1\"}}")
        });
        let per_s = self.per_s.get();
        let count_of = serials.len() as u64;
        let part = number(&given, "--burst-bytes").map_or(20 * per_s, |all| all.div_ceil(count_of));
        let whole = per_s * 10 + part;
        let share = |serial: &&str| {
            format!("{{\"serial\": \"{serial}\", \"bytes\": {whole}, \"bytes_per_s\": 9}}")
        };
        let shares = serials.iter().map(share).collect::<Vec<_>>().join(", ");
        let ranks = "{\"p90\": {\"value\": 310}, \"p99\": {\"value\": 720}}";
        let begin = self.now_us.get() - 40_000_000;
        let count = read.requests_per_second() * 30 * count_of;
        let split =
            format!("{{\"count\": {count}, \"submit_us\": {ranks}, \"intended_us\": {ranks}}}");
        let own = |serial: &&str| {
            let bytes = per_s * 10;
            format!("{{\"serial\": \"{serial}\", \"bytes\": {bytes}, \"bytes_per_s\": {per_s}}}")
        };
        let own = serials.iter().map(own).collect::<Vec<_>>().join(", ");
        let own = format!(
            "\"settled\": {{\"owners\": [{own}], \"bytes\": {}, ",
            per_s * 10 * count_of
        );
        let phase = |name: &str| {
            format!(
                "{{\"phase\": \"{name}\", \"begin_us\": {begin}, \"end_us\": {}, \
                 \"latency\": {{\"hits\": {split}, \"large_hits\": {split}, \"fills\": {split}}}, \
                 \"owners\": [{shares}], \"requests\": {{\"all\": 9000, \"refused\": 0, \
                 \"failed\": 0}}, {}}}",
                begin + 30_000_000,
                settled(&given, per_s * count_of, begin + 20_000_000)
                    .replace("\"settled\": {", &own)
            )
        };
        let phases = ["load", "steady", "saturation"].map(phase).join(", ");
        let text = format!(
            "{{\"form\": 1, \"instance_type\": \"{}\", \"boot_id\": \"{}\", \"seed\": {}, \
             \"bytes\": {}, \"commit\": \"{}\", \"executable_sha256\": \"{}\", \
             \"workload_sha256\": \"{}\", \"shape\": null, \"journal\": \"closed\", \
             \"owners\": [{}], \"phases\": [{phases}], \"latency\": {{\"count\": {count}}}, \
             \"refusal\": null, \"exit\": 0}}",
            made::PRODUCT.trim(),
            made::BOOT.trim(),
            given["--cycle"][0],
            self.span.get(),
            given["--commit"][0],
            given["--executable"][0],
            sha256::hex(&workload),
            owners.collect::<Vec<_>>().join(", ")
        );
        self.log.borrow_mut().push("judge".to_owned());
        self.passed(50_000_000);
        let name = format!("cache-{}", given["--cycle"][0]);
        let refused = self.holds(&name, "unstarted");
        let word = "{\"word\": \"missing\", \"serial\": null, \"reason\": \"no cell-record\"}";
        let text = match refused {
            true => text
                .replace("\"refusal\": null", &format!("\"refusal\": {word}"))
                .replace("\"exit\": 0", "\"exit\": 1"),
            false => text,
        };
        let text = match self.holds(&name, "garbled") {
            true => text.replace("\"seed\": ", "\"seed\": a value of "),
            false => text,
        };
        fs::write(&given["--record"][0], text).expect("the record");
        if self.holds(&name, "unsaved") {
            return 3;
        }
        u8::from(refused)
    }

    fn start(&self, owners: &Owners) -> Result<(Ran, Result<(), String>), String> {
        self.log.borrow_mut().push("start".to_owned());
        self.environs.borrow_mut().push(owners.environ.clone());
        self.words.borrow_mut().extend(owners.args.iter().cloned());
        let turn = self.log.borrow().len() - 2;
        for owner in &owners.owners {
            assert_eq!(owner.device, self.place(&owner.serial, turn));
        }
        fs::create_dir(&owners.dir).expect("a new directory");
        let name = owners.dir.file_name().and_then(|name| name.to_str());
        let name = name.and_then(|name| name.strip_suffix("-owners"));
        let name = name.expect("a side's directory");
        let fault = |fault: &str| self.holds(name, fault);
        let at = owners.load_at_us + self.late_us.get();
        self.now_us.set(at);
        let ended = |at: usize| {
            let line = "BUSY {\"phase\":\"saturation\",\"busy_ns\":1,\"span_us\":9}\nother\n";
            let fill = "FILL-BUSY {\"phase\":\"load\",\"busy_ns\":1,\"span_us\":9}\n";
            let state = owners.dir.join(format!("owner-{at}"));
            if fault("unstarted") {
                return Ended {
                    state,
                    ..Ended::default()
                };
            }
            let out = owners.dir.join(format!("owner-{at}.out"));
            let text = match (fault("one speaks twice"), at) {
                (true, 0) => format!("{line}{line}{fill}"),
                (true, _) => "other\n".to_owned(),
                (false, _) => format!("{line}{fill}"),
            };
            if !fault("silent") {
                fs::write(out, text).expect("the output");
            }
            fs::create_dir(&state).expect("the state directory");
            let release = match (fault("unreleased"), fault("unbound")) {
                (true, _) => "\"the driver is not given back\"",
                (_, true) => "\"no bind stood\"",
                _ => "null",
            };
            let unstopped = if fault("unstopped") {
                "\"unproven\""
            } else {
                "null"
            };
            let stated = |name: &str| {
                let value = environ::get(&owners.environ, &format!("KESTRIKE_CELL_{name}"));
                value.and_then(|value| value.to_str()).expect("a variable")
            };
            let [run, cycle, built] = [
                ("another run", stated("RUN"), "other"),
                ("another cycle", stated("CYCLE"), "77"),
                ("another executable", "measure", "other"),
            ]
            .map(|(other, own, planted)| if fault(other) { planted } else { own });
            let record = format!(
                "{{\"form\": 1, \"run\": \"{run}\", \"cycle\": {cycle}, \"commit\": \"{}\", \
                 \"executable_sha256\": \"{}\", \"unstopped\": {unstopped}, \"release\": {release}}}",
                stated("COMMIT"),
                sha256::hex(built.as_bytes())
            );
            if !fault("unrecorded") {
                fs::write(state.join("cell-record"), record).expect("the cell's record");
            }
            if fault("marked") {
                fs::write(state.join("cell-unstopped"), "boot").expect("the mark");
            }
            let (exit, signal) = match (fault("killed"), fault("running"), fault("unbound")) {
                (true, ..) => (None, Some(9)),
                (_, true, _) => (None, None),
                (.., failed) => (Some(i32::from(failed)), None),
            };
            Ended {
                state,
                pid: Some(1),
                exit,
                signal,
                unread: None,
            }
        };
        let owned = (0..owners.owners.len()).map(ended).collect();
        self.passed(40_000_000);
        if fault("away") {
            self.away.set(true);
        }
        self.unclocked.set(fault("unclocked"));
        if fault("full") {
            fs::write(owners.dir.with_file_name("series.new"), "").expect("a taken name");
        }
        let written = match fault("unwritten") {
            true => Err("start-record is not written".to_owned()),
            false => Ok(()),
        };
        let refused = ["unstarted", "unbound", "gate"].map(fault).contains(&true);
        let ran = Ran {
            owners: owned,
            released_us: vec![("load", at)],
            refusal: refused.then(|| "an owner failed".to_owned()),
            asks: 2,
        };
        Ok((ran, written))
    }

    fn node(&self, serial: &str) -> Option<String> {
        let turn = self.log.borrow().len();
        (!self.away.get()).then(|| self.place(serial, turn))
    }

    fn signal(&self) -> Option<i32> {
        self.signal.get()
    }

    fn pause(&self, length: Duration) {
        self.passed(length.as_micros() as u64);
    }
}

fn kind(word: &str) -> Vec<u8> {
    let path = format!("../../verification/measurement/targets/workload-{word}.json");
    fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).expect("the sealed workload")
}

fn sweep(serial: &str, load: &str, sizes: &[u8], (span, per_s): (u64, u64)) -> String {
    format!(
        "{{{}, \"split\": {{\"workload_sha256\": \"{}\"}}, \"condition\": {{\"name\": \"fresh\"}}, \
         \"climbs\": [{{\"load\": \"{load}\", \"size\": \"workload\", \"bound\": \"drive\", \
         \"ceiling\": {{\"payload_bytes_per_s\": {per_s}}}, \"held_rung\": 0, \
         \"least_in_flight\": 64, \"rungs\": [{{\"road\": \"kernel\", \"serial\": \"{serial}\", \
         \"load_ahead_s\": 50, \"depth\": 32, \
         \"queues\": 2, \"payload_bytes_per_s\": {per_s}, \"shortest_queue_ms\": 10000, \
         \"read\": {{\"ran_ms\": 10000}}, \"write\": {{\"ran_ms\": 10000}}, \"parts\": [{{}}]}}]}}]}}",
        machine("sweep", &[serial.to_owned()], span),
        sha256::hex(sizes)
    )
}

fn ran(host: &StandIn, dir: &Path, metric: Metric, load: Load, drives: u64) -> Result<(), String> {
    ran_of(host, dir, (metric, load), drives, (10, 20))
}

fn ran_of(
    host: &StandIn,
    dir: &Path,
    (metric, load): (Metric, Load),
    drives: u64,
    (pairs, burst_s): (u64, u64),
) -> Result<(), String> {
    let bytes = kind(host.kind.get());
    let kind = Workload::read(&bytes).expect("a workload");
    let sizes = kept(dir, "sizes", &bytes).expect("the sizes");
    let made = host.producer.as_ref();
    let serial = |at: u64| match made {
        Some(_) => format!("SERIAL{at}"),
        None => format!("DRIVE{at}"),
    };
    let drive = |at: u64| Owner {
        device: match made {
            Some(_) => host.place(&serial(at), 0),
            None => format!("/dev/nvme{at}n1"),
        },
        serial: serial(at),
        cpus: vec![0, 1],
    };
    let per_s = host.per_s.get();
    let sweeps = (0..drives).map(|at| {
        let name = format!("ceiling-{at}");
        let text = sweep(
            &serial(at),
            share::pattern(metric),
            &bytes,
            (host.span.get(), per_s),
        );
        kept(dir, &name, text.as_bytes()).expect("the ceiling")
    });
    let asked = Asked {
        kind: &kind,
        sizes: &bytes,
        metric,
        load,
        burst_s,
        pairs,
        read_ops: 64,
    };
    let ceiling = Ceiling {
        per_s: (per_s * drives) as f64,
        drives,
        in_flight: 64,
        queues: 2,
        span: host.span.get(),
    };
    let plan = Plan::of(&asked, &ceiling)?;
    let mut run = Run {
        host,
        workload: kind.clone(),
        drives: (0..drives).map(drive).collect(),
        drive_bytes: vec![host.span.get(); drives as usize],
        condition: "fresh".to_owned(),
        shape: (32, 2),
        raw_cpus: if made.is_some() { "0-3" } else { "2-5" }.to_owned(),
        fio: made.map_or("/fio".to_owned(), |made| {
            made.at("fio").display().to_string()
        }),
        measure: "/measure".into(),
        environ: Vec::new(),
        commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        executable: sha256::hex(b"measure"),
        pages: 9,
        dir: dir.to_owned(),
        written: sizes.clone(),
        sizes,
        sweeps: sweeps.collect(),
        point: "null".to_owned(),
        pairs: Vec::new(),
        ended_us: host.now_us.get(),
        stop: None,
        asked,
        ceiling,
        plan,
    };
    run.whole(drives > 1 || host.pointed.get())
}

fn judged(dir: &Path) -> (u8, Value) {
    let words = [
        "--series".into(),
        dir.join("series").into_os_string(),
        "--record".into(),
        dir.join("share-record").into_os_string(),
    ];
    let status = share::run(&words);
    let record = fs::read(dir.join("share-record")).expect("the record");
    (status, parse(&record).expect("one JSON value"))
}

#[test]
fn four_series_run_over_stand_ins_are_whole_to_the_judge() {
    for (metric, load, drives) in [
        (Metric::Hit, Load::Saturation, 1),
        (Metric::Fill, Load::Half, 1),
        (Metric::Mixed, Load::Ninety, 1),
        (Metric::Hit, Load::Saturation, 2),
    ] {
        let scratch = Scratch::new("measure-host-run");
        let host = StandIn::new();
        ran(&host, &scratch.0, metric, load, drives).expect("the run ends");
        let (status, record) = judged(&scratch.0);
        let record = format!("{record:?}");
        assert_eq!(status, 0, "{metric:?} {load:?}: {record}");
        assert!(record.contains("(\"voids\", Array([]))"), "{record}");
        for row in record.split("(\"row\", Text(\"").skip(1) {
            let name = row.split('"').next().unwrap_or_default();
            let rate = name.ends_with(".rate") || name.ends_with(".delivered");
            assert_eq!(row.contains("no verdict"), !rate, "{name}: {row}");
            assert_eq!(row.contains("kernel road"), !rate, "{name}: {row}");
        }
        let log = host.log.borrow();
        let ahead = if drives > 1 { 3 } else { 1 };
        let raw = ["condition again", "point"].map(str::to_owned).to_vec();
        let cache = ["condition again", "start", "judge"]
            .map(str::to_owned)
            .to_vec();
        let mirrored = [raw.clone(), cache.clone(), cache, raw].concat();
        assert_eq!(log[0], "condition");
        let turns = vec![mirrored; 5].concat();
        assert_eq!(log[ahead..], turns);
    }
}

#[test]
fn share_reads_rows_from_the_records_that_measure_raw_itself_wrote() {
    let whole = "(\"pairs\", Integer(10)), (\"voids\", Array([]))";
    let hit = [
        whole,
        "(\"row\", Text(\"hit.saturation.rate\"))",
        "(\"ceiling_bytes_per_s\", Integer(65199284))",
        "(\"ratio\", Decimal(\"0.500000\"))",
    ];
    let fill = [
        whole,
        "(\"row\", Text(\"fill.saturation.rate\"))",
        "(\"ceiling_bytes_per_s\", Integer(50000000))",
    ];
    let (seconds, bytes) = (
        "\"length\": {\"seconds\": 50, \"bytes\": null}",
        "\"length\": {\"seconds\": null, \"bytes\": ",
    );
    for (metric, drives, (per_s, behavior), (burst_s, span), expected, length) in [
        (
            Metric::Hit,
            2,
            (16_299_821, ""),
            (20, 2 << 30),
            &hit[..],
            seconds,
        ),
        // At 50,000,000 payload bytes a second, the 30 s burst represents 1,500,000,000 payload
        // bytes.
        (
            Metric::Fill,
            1,
            (50_000_000, "pass_s=30\n"),
            (30, 8 << 30),
            &fill,
            bytes,
        ),
    ] {
        let scratch = Scratch::new("measure-host-run-produced");
        let host = StandIn::producing(per_s, behavior, span);
        let asked = (metric, Load::Saturation);
        ran_of(&host, &scratch.0, asked, drives, (10, burst_s)).expect("the run ends");
        let (status, record) = judged(&scratch.0);
        let record = format!("{record:?}");
        assert_eq!(status, 0, "{metric:?}: {record}");
        for own in expected {
            assert!(record.contains(own), "{own}: {record}");
        }
        for (name, own) in [
            ("raw-1", length),
            ("raw-1-condition", "\"conditioned_us\": "),
        ] {
            let text = fs::read_to_string(scratch.0.join(name)).expect(name);
            assert!(text.contains(own), "{own}: {text}");
        }
        assert_eq!(scratch.0.join("ceiling-point").exists(), drives > 1);
    }
}

#[test]
fn each_side_is_released_60_seconds_behind_its_condition_and_a_late_one_is_void() {
    let scratch = Scratch::new("measure-host-run");
    let host = StandIn::new();
    host.late_us.set(1_000_001);
    ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect("the run ends");
    let series = fs::read(scratch.0.join("series")).expect("the series");
    let series = parse(&series).expect("one JSON value");
    let Value::Object(members) = &series else {
        panic!("the series is no object");
    };
    let text = format!("{:?}", members.last().expect("the pairs"));
    let instants = |name: &str| {
        let lead = format!("(\"{name}\", Integer(");
        let own = text.split(&lead).skip(1);
        let own = own.map(|rest| {
            rest.split(')')
                .next()
                .and_then(|digits| digits.parse().ok())
        });
        own.map(|instant: Option<u64>| instant.expect("an instant"))
            .collect::<Vec<_>>()
    };
    let rests = instants("released_us")
        .into_iter()
        .zip(instants("conditioned_us"));
    let rests: Vec<u64> = rests.map(|(released, made)| released - made).collect();
    assert_eq!(rests, [60_000_400, 61_000_001].repeat(10));
    let (status, record) = judged(&scratch.0);
    let record = format!("{record:?}");
    assert_eq!(status, 0);
    assert_eq!(record.matches("Text(\"late\")").count(), 10, "{record}");
}

#[test]
fn an_owner_s_environment_is_the_short_run_of_the_pair_s_seed() {
    let scratch = Scratch::new("measure-host-run");
    let host = StandIn::new();
    ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect("the run ends");
    let seen = host.environs.borrow();
    let value = |pair: usize, name: &str| {
        let value = environ::get(&seen[pair], &format!("KESTRIKE_CELL_{name}"));
        value.and_then(|value| value.to_str().map(str::to_owned))
    };
    for (name, expected) in [
        ("RUN", "share-hit-half"),
        ("SEED", "3"),
        ("CYCLE", "3"),
        ("BYTES", "68719476736"),
        ("CLASS", "characterization"),
        ("COMPARE", "edges"),
        ("ENDS", "saturation"),
        ("LIMIT_S", "430"),
    ] {
        assert_eq!(value(2, name).as_deref(), Some(expected), "{name}");
    }
}

#[test]
fn an_owner_of_a_local_kind_runs_the_word_that_attaches_it_and_one_of_ebs_the_other() {
    for (kind, word, stated) in [
        ("nvme", "kinds-measure", Some("nvme")),
        ("hdd", "kinds-measure", Some("hdd")),
        ("ebs", "measure", None),
    ] {
        let scratch = Scratch::new("measure-host-run");
        let host = StandIn::new();
        host.kind.set(kind);
        ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect("the run ends");
        let words = host.words.borrow();
        assert!(
            words.len() == 10 && words.iter().all(|own| own == word),
            "{kind}: {words:?}"
        );
        let environs = host.environs.borrow();
        let own = environ::get(&environs[0], "KESTRIKE_CELL_KIND");
        assert_eq!(own.and_then(|own| own.to_str()), stated, "{kind}");
    }
}

fn pairs(dir: &Path) -> usize {
    let series = fs::read_to_string(dir.join("series")).expect("the series");
    series.matches("\"first\"").count()
}

fn voids(dir: &Path) -> Vec<String> {
    let (status, record) = judged(dir);
    assert_eq!(status, 0, "{record:?}");
    let text = format!("{record:?}");
    let voids = text.split("(\"voids\", Array([").nth(1).expect("the voids");
    let voids = voids.split("]))").next().unwrap_or_default();
    let words = voids.split("(\"word\", Text(\"").skip(1);
    let word = |rest: &str| rest.split('"').next().unwrap_or_default().to_owned();
    words.map(word).collect()
}

#[test]
fn a_drive_whose_release_is_not_proven_is_written_no_more_and_its_side_is_kept() {
    for (fault, why) in [
        ("killed", "DRIVE0: signal 9 ended its owner"),
        ("running", "DRIVE0: its owner may still run"),
        ("unrecorded", "cell-record"),
        ("marked", "may hold cell-unstopped"),
        ("unstopped", "states no release of the drive"),
        ("unreleased", "states no release of the drive"),
        ("another run", "run \"other\""),
        ("another cycle", "cycle 77"),
        ("another executable", "executable"),
    ] {
        let scratch = Scratch::new("measure-host-run-held");
        let host = StandIn::faulty("cache-2", fault);
        let ended = ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect_err(fault);
        assert!(ended.contains(REBOOT_ASKED), "{fault}: {ended}");
        assert!(ended.contains(why), "{fault}: {ended}");
        let log = host.log.borrow();
        let conditions = log.iter().filter(|line| line.starts_with("condition"));
        assert_eq!(conditions.count(), 4, "{fault}: {log:?}");
        assert_eq!(pairs(&scratch.0), 2, "{fault}");
        let series = fs::read_to_string(scratch.0.join("series")).expect("the series");
        for file in ["cache-2", "cache-2-condition"] {
            let named = series.contains(&format!("\"file\": \"{file}\""));
            assert_eq!(named, fault != "running", "{fault}: {file}: {series}");
        }
    }
    let scratch = Scratch::new("measure-host-run-held");
    let host = StandIn::faulty("cache-2", "unbound");
    let run = ran_of(&host, &scratch.0, (Metric::Hit, Load::Half), 1, (11, 20));
    run.expect("a failed measure with a proven release");
    assert_eq!(voids(&scratch.0), ["absent"]);
}

#[test]
fn a_reboot_that_a_drive_needs_is_the_first_sentence_whatever_else_failed_behind_its_owner() {
    for (fault, held, other) in [
        ("running and unwritten", "may still run", "start-record"),
        ("running and unclocked", "may still run", "no clock"),
        (
            "unreleased and silent",
            "no release",
            "the output of owner 0",
        ),
        (
            "running and full",
            "may still run",
            "the series is not written",
        ),
    ] {
        let scratch = Scratch::new("measure-host-run-reboot");
        let host = StandIn::faulty("cache-2", fault);
        let ended = ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect_err(fault);
        let (first, behind) = ended.split_once(". ").unwrap_or((&ended, ""));
        assert!(first.contains(REBOOT_ASKED), "{fault}: {ended}");
        assert!(first.contains("DRIVE0") && first.contains(held), "{ended}");
        assert!(behind.contains(other), "{fault}: {ended}");
        let log = host.log.borrow();
        let conditions = log.iter().filter(|line| line.starts_with("condition"));
        assert_eq!(conditions.count(), 4, "{fault}: {log:?}");
        assert_ne!(log.last().map(String::as_str), Some("point"), "{fault}");
    }
}

#[test]
fn a_side_that_failed_is_never_whole_and_the_run_goes_on() {
    for (record, fault, word) in [
        ("cache-3", "unstarted", "missing"),
        ("cache-3", "gate", "absent"),
        ("cache-3", "unsaved", "absent"),
        ("raw-3", "unsaved", "absent"),
        ("raw-3", "unstated", "absent"),
        ("raw-3", "refused", "cut"),
        ("raw-3", "slow", "late"),
    ] {
        let scratch = Scratch::new("measure-host-run-void");
        let host = StandIn::faulty(record, fault);
        let run = ran_of(&host, &scratch.0, (Metric::Hit, Load::Half), 1, (12, 20));
        run.expect(fault);
        assert_eq!(voids(&scratch.0), [word], "{record} {fault}");
    }
}

#[test]
fn a_record_that_does_not_read_behind_an_exit_of_0_ends_the_run_by_its_name() {
    let scratch = Scratch::new("measure-host-run-garbled");
    let host = StandIn::faulty("cache-3", "garbled");
    let run = ran_of(&host, &scratch.0, (Metric::Hit, Load::Half), 1, (12, 20));
    let ended = run.expect_err("no JSON");
    let named = ended.contains("ended well and its record does not read: ");
    assert!(named && ended.contains("cache-3"), "{ended}");
    assert_eq!(pairs(&scratch.0), 3);
}

#[test]
fn a_condition_that_no_side_can_rest_on_ends_the_run_ahead_of_that_side() {
    let (first, again) = ("condition", "raw-1-condition");
    for (metric, record, fault, why) in [
        (Metric::Hit, again, "ahead", "outside its run"),
        (Metric::Hit, again, "behind", "outside its run"),
        (Metric::Hit, again, "refused", "ended with status 1"),
        (
            Metric::Hit,
            again,
            "unlike its end",
            "the condition raw-1-condition ended well and its record does not read so",
        ),
        (
            Metric::Fill,
            again,
            "write back",
            "DRIVE0 reports write back",
        ),
        (Metric::Hit, first, "resized", "ceiling is of another size"),
        (Metric::Hit, again, "resized", "ceiling is of another size"),
    ] {
        let scratch = Scratch::new("measure-host-run-condition");
        let host = StandIn::faulty(record, fault);
        let ended = ran(&host, &scratch.0, metric, Load::Half, 1).expect_err(fault);
        assert!(ended.contains(why), "{fault}: {ended}");
        let made = if record == first { 1 } else { 2 };
        assert_eq!(*host.log.borrow(), ["condition", "condition again"][..made]);
    }
}

#[test]
fn a_ceiling_s_point_that_share_would_refuse_ends_the_run_ahead_of_the_first_pair() {
    for (fault, drives, why, named) in [
        ("refused", 2, "its raw point", true),
        ("idle", 2, "even share", true),
        ("slow", 2, "its raw point", true),
        ("signal", 2, "signal 15 arrived", true),
        ("unsaved", 1, "status 1", false),
        ("unstated", 1, "status 0", false),
    ] {
        let scratch = Scratch::new("measure-host-run-point");
        let host = StandIn::faulty("ceiling-point", fault);
        host.pointed.set(true);
        let ended = ran(&host, &scratch.0, Metric::Hit, Load::Half, drives).expect_err(fault);
        assert!(ended.contains(why), "{fault}: {ended}");
        assert_eq!(host.log.borrow().len(), 3, "{fault}");
        let series = fs::read_to_string(scratch.0.join("series")).unwrap_or_default();
        let point = series.contains("\"file\": \"ceiling-point\"");
        assert_eq!(point, named, "{fault}: {series}");
    }
    let scratch = Scratch::new("measure-host-run-point");
    let host = StandIn::new();
    ran_of(&host, &scratch.0, (Metric::Fill, Load::Half), 2, (10, 300)).expect("the run ends");
    let limits = host.limits.borrow();
    let point = limits.iter().find(|(name, _)| name == "ceiling-point");
    let rest_burst_and_count = 60 + 300 + 30;
    assert!(point.expect("the point").1 >= rest_burst_and_count + 30);
}

#[test]
fn a_signal_ends_the_run_behind_the_side_that_it_met() {
    let scratch = Scratch::new("measure-host-run-signal");
    let host = StandIn::faulty("raw-2", "signal");
    let ended = ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect_err("a signal");
    assert_eq!(ended, "signal 15 arrived");
    let series = fs::read_to_string(scratch.0.join("series")).expect("the series");
    assert!(series.contains("\"file\": \"raw-2\""), "{series}");
    assert_eq!(host.log.borrow().last().map(String::as_str), Some("point"));
    let host = StandIn::new();
    host.signal.set(Some(15));
    let scratch = Scratch::new("measure-host-run-signal");
    let ended = ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect_err("a signal");
    assert_eq!(ended, "signal 15 arrived");
    assert!(host.log.borrow().is_empty(), "no drive is written");
}

#[test]
fn a_drive_has_60_seconds_from_the_end_of_its_owners_also_behind_the_last_side() {
    for (record, count, kept) in [("cache-2", 10, 2), ("cache-11", 11, 11)] {
        let scratch = Scratch::new("measure-host-run-away");
        let host = StandIn::faulty(record, "away");
        let run = ran_of(&host, &scratch.0, (Metric::Hit, Load::Half), 1, (count, 20));
        let ended = run.expect_err("no drive");
        let away = "the drive DRIVE0 is no one block device, and the 60 s that it has to come back are \
                    over";
        let whole = "; each pair has ended, and measure-host share has not judged the series yet";
        let behind = if kept == count { whole } else { "" };
        assert_eq!(ended, format!("{away}{behind}"));
        assert_eq!(pairs(&scratch.0), kept as usize);
        let start = host.now_us.get() - 60_000_000;
        let first = fs::read_to_string(scratch.0.join("series")).expect("the series");
        let last = first.rsplit("\"released_us\": ").next().and_then(|rest| {
            rest.split(',')
                .next()
                .and_then(|digits| digits.parse::<u64>().ok())
        });
        let ends = last.expect("a release") + 40_000_000;
        assert!(
            (ends..ends + 200_000).contains(&start),
            "{start} for {ends}"
        );
    }
}

#[test]
fn a_drive_that_no_owner_has_had_and_that_is_away_ends_the_run_with_no_word_of_an_owner() {
    let scratch = Scratch::new("measure-host-run-early");
    let host = StandIn::new();
    host.away.set(true);
    let ended = ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect_err("no drive");
    let away =
        "the drive DRIVE0 is no one block device, and the 60 s that it has to come back are over";
    assert_eq!(ended, away);
    assert_eq!(*host.log.borrow(), ["condition"]);
}

#[test]
fn a_file_that_the_series_names_is_made_anew_and_follows_no_link() {
    let scratch = Scratch::new("measure-host-run-link");
    let other = scratch.0.join("other");
    fs::write(&other, "kept").expect("another file");
    std::os::unix::fs::symlink(&other, scratch.0.join("workload")).expect("a link");
    let host = StandIn::new();
    let ended = ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect_err("a taken name");
    assert!(ended.starts_with("workload is not written"), "{ended}");
    assert_eq!(fs::read(&other).expect("the other file"), b"kept");
    assert!(!scratch.0.join("series").exists());
}

#[test]
fn a_fill_at_saturation_counts_both_sides_behind_the_same_bytes() {
    for drives in [1, 2] {
        let scratch = Scratch::new("measure-host-run-fill");
        let host = StandIn::new();
        host.span.set(256 << 30);
        let asked = (Metric::Fill, Load::Saturation);
        ran_of(&host, &scratch.0, asked, drives, (10, 5)).expect("the run ends");
        assert_eq!(voids(&scratch.0), Vec::<String>::new());
        let raw = fs::read_to_string(scratch.0.join("raw-1")).expect("a raw record");
        let burst = format!("\"burst_bytes\": {}", 5 * drives * PER_S);
        assert!(raw.contains(&burst), "{drives}: {raw}");
    }
}

#[test]
fn a_fill_too_small_for_a_queue_is_refused_ahead_of_the_condition_and_again_behind_the_point() {
    let asked = (Metric::Fill, Load::Saturation);
    for (burst_s, why, made) in [
        (20, "--burst-bytes 1000000000 give a queue", &[][..]),
        (
            30,
            "bytes of the burst",
            &["condition", "condition", "point"],
        ),
    ] {
        let scratch = Scratch::new("measure-host-run-divided");
        let host = StandIn::producing(50_000_000, "pass_s=30\n", 8 << 30);
        host.pointed.set(burst_s == 30);
        let ended = ran_of(&host, &scratch.0, asked, 1, (2, burst_s)).expect_err(why);
        assert!(ended.contains(why), "{ended}");
        assert_eq!(*host.log.borrow(), made, "{burst_s}: {ended}");
    }
}

#[test]
fn a_line_of_busy_counts_for_the_one_owner_that_wrote_it() {
    let scratch = Scratch::new("measure-host-run-busy");
    let host = StandIn::faulty("cache-3", "one speaks twice");
    ran(&host, &scratch.0, Metric::Hit, Load::Saturation, 2).expect("the run ends");
    let series = fs::read_to_string(scratch.0.join("series")).expect("the series");
    let lists: Vec<usize> = series
        .split("\"busy\": [")
        .skip(1)
        .map(|rest| {
            rest.split(']')
                .next()
                .unwrap_or_default()
                .matches("BUSY ")
                .count()
        })
        .collect();
    assert_eq!(lists, [2, 2, 0, 2, 2, 2, 2, 2, 2, 2]);
}
