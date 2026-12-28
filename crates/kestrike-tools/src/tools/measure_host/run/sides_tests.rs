use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::time::Duration;

use super::super::super::share::{self, Load, Metric};
use super::super::super::start::{Asked as Owners, Ended, Owner, Ran};
use super::super::plan::{Asked, Ceiling, Plan};
use super::{Host, REST_US, Run, named};
use crate::environ::{self, Environ};
use crate::measure::reader::{Value, parse};
use crate::measure::sha256;
use crate::measure::workload::Workload;
use crate::paths::tests::Scratch;

const PER_S: u64 = 6_825_550_000;
const SPAN: u64 = 64 << 30;

struct StandIn {
    now_us: Cell<u64>,
    log: RefCell<Vec<String>>,
    away: Cell<bool>,
    late_us: Cell<u64>,
    signal: Cell<Option<i32>>,
    environs: RefCell<Vec<Environ>>,
    kind: Cell<&'static str>,
    words: RefCell<Vec<OsString>>,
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
        }
    }

    fn passed(&self, us: u64) -> u64 {
        self.now_us.set(self.now_us.get() + us);
        self.now_us.get()
    }
}

fn machine(word: &str, serials: &[String]) -> String {
    let drives = serials.iter().map(|serial| {
        format!(
            "{{\"serial\": \"{serial}\", \"nsid\": 1, \"span_bytes\": {SPAN}, \
             \"write_cache\": \"write through\"}}"
        )
    });
    let drives = drives.collect::<Vec<_>>().join(", ");
    format!(
        "\"form\": 1, \"word\": \"{word}\", \"instance_type\": \"made\", \"boot_id\": \"boot\", \"drives\": [{drives}], \
         \"refusal\": null, \"exit\": 0"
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
        Ok(self.now_us.get())
    }

    fn raw(&self, args: &[OsString]) -> u8 {
        let (word, given) = (args[0].to_str().expect("a word"), given(args));
        let serials = given["--drive"].iter();
        let serials: Vec<String> = serials
            .map(|drive| drive.split_once('=').expect("a drive").1.to_owned())
            .collect();
        let turn = self.log.borrow().len() - usize::from(word == "point");
        for (drive, serial) in given["--drive"].iter().zip(&serials) {
            assert_eq!(*drive, format!("/dev/{serial}-{turn}={serial}"));
        }
        let head = machine(word, &serials);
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
            let side = "{\"p90_ns\": 300000, \"p99_ns\": 700000}";
            let rungs = serials.iter().map(|serial| {
                format!(
                    "{{\"serial\": \"{serial}\", \"nsid\": 1, \"road\": \"kernel\", \"load\": \"{}\", \
                     \"depth\": {}, \"queues\": {}, \"pacing\": {}, \"requests_per_s\": {requests}, \
                     \"bytes_per_s\": {payload}, \"payload_bytes_per_s\": {payload}, \
                     \"read\": {side}, \"write\": {side}, \
                     \"parts\": [{{\"size\": 241664, \"read\": {side}, \"write\": {side}}}]}}",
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
        fs::write(&given["--record"][0], text).expect("the record");
        0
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
        let share = |serial: &&str| format!("{{\"serial\": \"{serial}\", \"bytes_per_s\": 9}}");
        let shares = serials.iter().map(share).collect::<Vec<_>>().join(", ");
        let ranks = "{\"p90\": {\"value\": 310}, \"p99\": {\"value\": 720}}";
        let begin = self.now_us.get() - 40_000_000;
        let count = read.requests_per_second() * 30 * serials.len() as u64;
        let split =
            format!("{{\"count\": {count}, \"submit_us\": {ranks}, \"intended_us\": {ranks}}}");
        let own = |serial: &&str| format!("{{\"serial\": \"{serial}\", \"bytes_per_s\": {PER_S}}}");
        let own = serials.iter().map(own).collect::<Vec<_>>().join(", ");
        let own = format!("\"settled\": {{\"owners\": [{own}], ");
        let phase = |name: &str| {
            format!(
                "{{\"phase\": \"{name}\", \"begin_us\": {begin}, \"end_us\": {}, \
                 \"latency\": {{\"hits\": {split}, \"large_hits\": {split}, \"fills\": {split}}}, \
                 \"owners\": [{shares}], \"requests\": {{\"all\": 9000, \"refused\": 0, \
                 \"failed\": 0}}, {}}}",
                begin + 30_000_000,
                settled(&given, PER_S * serials.len() as u64, begin + 20_000_000)
                    .replace("\"settled\": {", &own)
            )
        };
        let phases = ["load", "steady", "saturation"].map(phase).join(", ");
        let text = format!(
            "{{\"form\": 1, \"instance_type\": \"made\", \"boot_id\": \"boot\", \"seed\": {}, \
             \"bytes\": {SPAN}, \"commit\": \"{}\", \"executable_sha256\": \"{}\", \
             \"workload_sha256\": \"{}\", \"shape\": null, \"journal\": \"closed\", \
             \"owners\": [{}], \"phases\": [{phases}], \"latency\": {{\"count\": {count}}}, \
             \"refusal\": null, \"exit\": 0}}",
            given["--cycle"][0],
            given["--commit"][0],
            given["--executable"][0],
            sha256::hex(&workload),
            owners.collect::<Vec<_>>().join(", ")
        );
        self.log.borrow_mut().push("judge".to_owned());
        fs::write(&given["--record"][0], text).expect("the record");
        0
    }

    fn start(&self, owners: &Owners) -> Result<Ran, String> {
        self.log.borrow_mut().push("start".to_owned());
        self.environs.borrow_mut().push(owners.environ.clone());
        self.words.borrow_mut().extend(owners.args.iter().cloned());
        let turn = self.log.borrow().len() - 2;
        for owner in &owners.owners {
            assert_eq!(owner.device, format!("/dev/{}-{turn}", owner.serial));
        }
        fs::create_dir(&owners.dir).expect("a new directory");
        let at = owners.load_at_us + self.late_us.get();
        self.now_us.set(at);
        let ended = |at: usize| {
            let line = "BUSY {\"phase\":\"saturation\",\"busy_ns\":1,\"span_us\":9}\nother\n";
            let fill = "FILL-BUSY {\"phase\":\"load\",\"busy_ns\":1,\"span_us\":9}\n";
            let out = owners.dir.join(format!("owner-{at}.out"));
            fs::write(out, format!("{line}{fill}")).expect("the output");
            Ended {
                state: owners.dir.join(format!("owner-{at}")),
                pid: Some(1),
                exit: Some(0),
                signal: None,
                unread: None,
            }
        };
        let owned = (0..owners.owners.len()).map(ended).collect();
        self.passed(40_000_000);
        Ok(Ran {
            owners: owned,
            released_us: vec![("load", at)],
            refusal: None,
            asks: 2,
        })
    }

    fn node(&self, serial: &str) -> Option<String> {
        let turn = self.log.borrow().len();
        (!self.away.get()).then(|| format!("/dev/{serial}-{turn}"))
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

fn sweep(serial: &str, load: &str, sizes: &[u8]) -> String {
    format!(
        "{{{}, \"split\": {{\"workload_sha256\": \"{}\"}}, \"condition\": {{\"name\": \"fresh\"}}, \
         \"climbs\": [{{\"load\": \"{load}\", \"size\": \"workload\", \"bound\": \"drive\", \
         \"ceiling\": {{\"payload_bytes_per_s\": {PER_S}}}, \"held_rung\": 0, \
         \"least_in_flight\": 64, \"rungs\": [{{\"road\": \"kernel\", \"depth\": 32, \
         \"queues\": 2, \"payload_bytes_per_s\": {PER_S}}}]}}]}}",
        machine("sweep", &[serial.to_owned()]),
        sha256::hex(sizes)
    )
}

fn ran(host: &StandIn, dir: &Path, metric: Metric, load: Load, drives: u64) -> Result<(), String> {
    let bytes = kind(host.kind.get());
    let kind = Workload::read(&bytes).expect("a workload");
    fs::write(dir.join("sizes"), &bytes).expect("the sizes");
    let drive = |at: u64| Owner {
        device: format!("/dev/nvme{at}n1"),
        serial: format!("DRIVE{at}"),
        cpus: vec![0, 1],
    };
    let sweeps = (0..drives).map(|at| {
        let name = format!("ceiling-{at}");
        let text = sweep(&format!("DRIVE{at}"), share::pattern(metric), &bytes);
        fs::write(dir.join(&name), text).expect("the ceiling");
        named(dir, &name).expect("its digest")
    });
    let asked = Asked {
        kind: &kind,
        metric,
        load,
        burst_s: 20,
        pairs: 10,
        read_ops: 64,
    };
    let ceiling = Ceiling {
        per_s: (PER_S * drives) as f64,
        drives,
        in_flight: 64,
        span: SPAN,
    };
    let plan = Plan::of(&asked, &ceiling).expect("a plan");
    let mut run = Run {
        host,
        workload: kind.clone(),
        drives: (0..drives).map(drive).collect(),
        condition: "fresh".to_owned(),
        shape: (32, 2),
        raw_cpus: "2-5".to_owned(),
        fio: "/fio".to_owned(),
        measure: "/measure".into(),
        environ: Vec::new(),
        commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        executable: sha256::hex(b"measure"),
        pages: 9,
        dir: dir.to_owned(),
        sweeps: sweeps.collect(),
        point: "null".to_owned(),
        pairs: Vec::new(),
        asked,
        ceiling,
        plan,
    };
    run.whole(drives > 1)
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
        assert!(!record.contains("no verdict"), "{record}");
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
    let late = REST_US + 1_000_001;
    assert_eq!(rests, [REST_US, late].repeat(10));
    let (status, record) = judged(&scratch.0);
    let record = format!("{record:?}");
    assert_eq!(status, 0);
    assert_eq!(record.matches("Text(\"late\")").count(), 10, "{record}");
}

#[test]
fn a_drive_that_stays_away_or_a_signal_ends_the_run_and_keeps_the_series() {
    let scratch = Scratch::new("measure-host-run");
    let host = StandIn::new();
    host.away.set(true);
    let before = host.now_us.get();
    let why = ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect_err("no drive");
    assert!(why.contains("DRIVE0 is no block device again"), "{why}");
    let waited = host.now_us.get() - before;
    assert!((60_000_000..60_200_000).contains(&waited), "{waited}");
    assert!(host.log.borrow().is_empty());
    let scratch = Scratch::new("measure-host-run");
    let host = StandIn::new();
    host.signal.set(Some(15));
    let why = ran(&host, &scratch.0, Metric::Hit, Load::Half, 1).expect_err("a signal");
    assert_eq!(why, "signal 15 arrived");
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
