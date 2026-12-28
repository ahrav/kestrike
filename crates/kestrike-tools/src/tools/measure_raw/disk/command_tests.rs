use super::*;
use crate::measure::reader::{Value, parse};
use crate::paths::tests::Scratch;
use crate::tools::measure_judge::DeviceHold;

const STAND_IN: &str = r##"#!/bin/bash
dir=${0%/*}
echo start >> "$dir/starts"
echo $$ > "$dir/fio.pid"
count=$(wc -l < "$dir/starts")
[ -f "$dir/behavior" ] && . "$dir/behavior"
declare -A held
options=
groups=()
side() {
  local bytes=$((${2} * unit)) count=$2
  [ -n "$whole" ] && [ "$count" -gt 0 ] && bytes=$whole
  echo "\"$1\": {\"total_ios\": $count, \"io_bytes\": $bytes, \"runtime\": $span, \"short_ios\": 0," \
    "\"drop_ios\": 0, \"lat_ns\": {\"N\": $count, \"bins\": {\"$((latency + $3))\": $count}}}"
}
group() {
  [ -z "$options" ] && return
  local flight=$((held[iodepth] * held[numjobs])) reads=0 writes=0 trims=0
  unit=${held[bs]:-8192} whole= span=$((${held[runtime]:-${pass_s:-1}} * 1000))
  latency=$((unit + flight))
  [ "$flight" -gt "${cap:-4}" ] && flight=${cap:-4}
  local all=$((flight * span))
  [ -z "${held[runtime]}" ] && whole=$((held[size] / unit * unit * held[numjobs])) all=1
  case ${held[rw]} in
    randread) reads=$all ;;
    randrw) reads=$((all * 95 / 100)) writes=$((all * 5 / 100)) ;;
    trim) trims=$all ;;
    *) writes=$all ;;
  esac
  groups+=("{\"groupid\": ${#groups[@]}, \"error\": ${error:-0}, \"job options\": {${options%, }},
    $(side read $reads 0), $(side write $writes 1), $(side trim $trims 0),
    \"job_runtime\": $((span * held[numjobs])), \"usr_cpu\": 1.5, \"sys_cpu\": 2.0,
    \"iodepth_level\": {\"1\": 60.5, \"2\": 39.5}}")
}
for word in "${@:2}"; do
  key=${word%%=*} value=${word#*=}
  key=${key#--}
  if [ "$key" = name ]; then
    group
    held=() options=
  fi
  held[$key]=$value
  options+="\"$key\": \"$value\", "
done
group
IFS=,
echo "{\"fio version\": \"fio-3.32\", \"jobs\": [${groups[*]}]}"
"##;

const DRIVE_BYTES: u64 = 1 << 30;
const STAT: &str = "9 0 72 1 9 0 72 1 0 1 1 9 0 72 1 0 0\n";
const COMMON: &str = "--cpus 0-1 --limit-s 600";

struct Cell {
    scratch: Scratch,
    host: Host,
}

fn number(path: &Path) -> Result<u64, String> {
    let digit = path.to_str().and_then(|path| path.bytes().last());
    let minor = digit
        .filter(u8::is_ascii_digit)
        .map(|digit| u32::from(digit - b'0'));
    minor
        .map(|minor| libc::makedev(259, minor))
        .ok_or_else(|| format!("{path:?} is no made drive"))
}

fn held_elsewhere(path: &Path) -> Result<(DeviceHold, u64), String> {
    Err(format!("{path:?} is mounted or held open exclusively"))
}

impl Cell {
    fn new(label: &str) -> Cell {
        let scratch = Scratch::new(label);
        let host = Host {
            root: scratch.0.clone(),
            number,
            hold: measure_judge::admitted,
            overwrites: (Duration::from_secs(1), Duration::from_secs(5_400)),
            moved: |root| {
                let own = fs::read_to_string(root.join("own")).unwrap_or_default();
                Ok(own.trim().parse().unwrap_or(0))
            },
        };
        let cell = Cell { scratch, host };
        cell.write("sys/devices/virtual/dmi/id/product_name", "made.large\n");
        cell.write("proc/sys/kernel/random/boot_id", "made-boot\n");
        cell.write("proc/self/status", "Name:\tmade\nCpus_allowed_list:\t0-3\n");
        cell.write("proc/self/exe", "the tools");
        crate::stand_in::executable(&cell.at("fio"), STAND_IN);
        for minor in 0..2 {
            let drive = File::create_new(cell.at(&format!("drive{minor}"))).expect("a drive");
            drive.set_len(DRIVE_BYTES).expect("the drive's length");
            cell.fact(minor, "device/serial", &format!("SERIAL{minor}   \n"));
            cell.fact(minor, "nsid", "1\n");
            cell.fact(minor, "queue/write_cache", "write through\n");
            cell.fact(minor, "queue/discard_max_bytes", "4096\n");
            cell.fact(minor, "stat", STAT);
            cell.fact(minor, "queue/iostats", "1\n");
            cell.fact(minor, "device/sqsize", "0\n");
            for (queue, cpus) in ["0, 2", "1, 3"].into_iter().enumerate() {
                cell.fact(minor, &format!("mq/{queue}/cpu_list"), &format!("{cpus}\n"));
            }
        }
        cell
    }

    fn at(&self, name: &str) -> std::path::PathBuf {
        self.scratch.0.join(name)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.at(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory");
        fs::write(path, text).expect("the file");
    }

    fn fact(&self, minor: u32, name: &str, text: &str) {
        self.write(&format!("sys/dev/block/259:{minor}/{name}"), text);
    }

    fn drive(&self, minor: u32) -> String {
        format!(
            "--drive {}=SERIAL{minor}",
            self.at(&format!("drive{minor}")).display()
        )
    }

    fn run(&self, word: Word, line: &str) -> Result<(), String> {
        let (fio, record) = (self.at("fio"), self.at("record"));
        let line = format!(
            "{line} --fio {} --record {}",
            fio.display(),
            record.display()
        );
        let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
        done(&self.host, word, &asked::read(word, &args)?, Instant::now())
    }

    fn starts(&self) -> usize {
        fs::read_to_string(self.at("starts")).map_or(0, |text| text.lines().count())
    }

    fn record(&self) -> Value {
        parse(&fs::read(self.at("record")).expect("a record")).expect("one JSON value")
    }
}

fn of<'v>(value: &'v Value, path: &str) -> &'v Value {
    path.split('.').fold(value, |value, key| match value {
        Value::Object(members) => {
            let found = members.iter().find(|(name, _)| name == key);
            &found
                .unwrap_or_else(|| panic!("{key} of {path}: {value:?}"))
                .1
        }
        Value::Array(items) => &items[key.parse::<usize>().expect("an index")],
        other => panic!("{key} of {path}: {other:?}"),
    })
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no list"),
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

const POINT: &str = "--load random-read --size 4096 --depth 2 --queues 1";

#[test]
fn a_refusal_ahead_of_the_first_write_starts_no_fio_and_makes_no_record() {
    type Edit = fn(&mut Cell);
    let cases: [(Edit, &str); 15] = [
        (
            |cell| cell.fact(0, "device/serial", "OTHER\n"),
            "the drive of serial \"OTHER\"",
        ),
        (
            |cell| cell.fact(0, "device/serial", " \n"),
            "device/serial\" states nothing",
        ),
        (
            |cell| cell.fact(0, "nsid", "one\n"),
            "its nsid reads \"one\"",
        ),
        (|cell| cell.fact(0, "partition", "1\n"), "is a partition"),
        (
            |cell| cell.fact(0, "queue/discard_max_bytes", "0\n"),
            "takes no discard",
        ),
        (
            |cell| cell.fact(0, "mq/1/cpu_list", "none\n"),
            "is no queue with processors",
        ),
        (
            |cell| cell.fact(0, "mq/1/cpu_list", "3\n"),
            "has no queue for one of [1]",
        ),
        (
            |cell| cell.fact(0, "stat", "1 2 3\n"),
            "its I/O counters read \"1 2 3\"",
        ),
        (
            |cell| cell.fact(0, "queue/iostats", "0\n"),
            "its queue/iostats reads 0 and not 1",
        ),
        (
            |cell| cell.host.hold = held_elsewhere,
            "is mounted or held open exclusively",
        ),
        (
            |cell| cell.write("proc/self/status", "Cpus_allowed_list:\t1-3\n"),
            "names 0, on",
        ),
        (
            |cell| cell.write("proc/sys/kernel/random/boot_id", ""),
            "boot_id\" states nothing",
        ),
        (
            |cell| cell.write("sys/devices/virtual/dmi/id/product_name", ""),
            "states nothing",
        ),
        (
            |cell| fs::remove_file(cell.at("fio")).expect("the stand-in"),
            "No such file",
        ),
        (
            |cell| cell.write("drive0", "a short drive"),
            "passes the 13 of",
        ),
    ];
    for (edit, cause) in cases {
        let mut cell = Cell::new("measure-raw-refused");
        edit(&mut cell);
        let line = format!(
            "{} {} --condition fresh --span 2097152 {COMMON} {POINT}",
            cell.drive(1),
            cell.drive(0)
        );
        let refusal = cell.run(Word::Point, &line).expect_err(cause);
        assert!(refusal.contains(cause), "{cause}: {refusal}");
        assert_eq!(cell.starts(), 0, "{cause}");
        assert!(!cell.at("record").exists(), "{cause}");
    }
}

#[test]
fn a_record_that_exists_is_left_as_it_is_and_starts_no_fio() {
    let cell = Cell::new("measure-raw-record");
    cell.write("record", "another run's");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = cell.run(Word::Point, &line).expect_err("a taken name");
    assert!(refusal.contains("--record"), "{refusal}");
    assert_eq!(cell.starts(), 0);
    let kept = fs::read_to_string(cell.at("record")).expect("the record");
    assert_eq!(kept, "another run's");
}

#[test]
fn a_point_drives_every_drive_in_one_run_of_fio_and_holds_each_locked() {
    let cell = Cell::new("measure-raw-point");
    let moved = STAT.trim_end().replacen(" 72 ", " 82 ", 1);
    cell.fact(1, "stat.behind", &moved);
    cell.write(
        "behavior",
        "cd \"$dir/sys/dev/block/259:1\" && cat stat.behind > stat; echo 10 > \"$dir/own\"\nflock -xn \"$dir/drive1\" true; echo $? > \"$dir/lock\"\nprintf '%s\\n' \"$@\" > \"$dir/words\"\n",
    );
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    let shape = "--load mixed-95-5 --size 8192 --depth 2 --queues 1 --span 4194304";
    let line = format!("{drives} {COMMON} {shape}");
    cell.run(Word::Point, &line).expect("the point is taken");
    assert_eq!(cell.starts(), 1);
    let kept = |name: &str| fs::read_to_string(cell.at(name)).expect("the stand-in's file");
    assert_eq!(kept("lock"), "1\n");
    let words = kept("words");
    let given = |key: &str| {
        let given = words.lines().filter_map(|word| word.strip_prefix(key));
        given.map(str::to_owned).collect::<Vec<_>>()
    };
    let paths = ["drive0", "drive1"].map(|name| cell.at(name).display().to_string());
    assert_eq!(given("--filename="), paths);
    assert_eq!(given("--cpus_allowed="), ["0", "1"]);
    assert_eq!(given("--size="), ["4194304"; 2]);
    assert_eq!(given("--ramp_time="), ["2"; 2]);
    assert_eq!(given("--runtime="), ["10"; 2]);
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(0));
    assert_eq!(*of(&record, "refusal"), Value::Null);
    assert_eq!(*of(&record, "instance_type"), text("made.large"));
    assert_eq!(*of(&record, "boot_id"), text("made-boot"));
    assert_eq!(
        *of(&record, "tools_sha256"),
        text(&sha256::hex(b"the tools"))
    );
    assert_eq!(*of(&record, "condition.name"), text("as-found"));
    assert!(items(of(&record, "condition.steps")).is_empty());
    assert_eq!(*of(&record, "drives.1.serial"), text("SERIAL1"));
    assert_eq!(
        *of(&record, "drives.1.processor_queues.0.0"),
        Value::Integer(1)
    );
    assert_eq!(
        *of(&record, "drives.1.processor_queues.0.1"),
        Value::Integer(1)
    );
    assert_eq!(*of(&record, "drives.1.bytes"), Value::Integer(DRIVE_BYTES));
    assert_eq!(*of(&record, "drives.1.span_bytes"), Value::Integer(4 << 20));
    let rungs = items(of(&record, "rungs"));
    assert_eq!(rungs.len(), 2);
    for (rung, serial) in rungs.iter().zip(["SERIAL0", "SERIAL1"]) {
        assert_eq!(*of(rung, "serial"), text(serial));
        assert_eq!(*of(rung, "road"), text("kernel"));
        assert_eq!(*of(rung, "depth"), Value::Integer(2));
        assert_eq!(*of(rung, "nsid"), Value::Integer(1));
        assert_eq!(*of(rung, "asked_in_flight"), Value::Integer(2));
        assert_eq!(*of(rung, "load_ahead_s"), Value::Integer(2));
        assert_eq!(*of(rung, "device_in_flight"), Value::Integer(1));
        assert_eq!(*of(rung, "requests_per_s"), Value::Integer(2_000));
        assert_eq!(*of(rung, "bytes_per_s"), Value::Integer(2_000 * 8192));
        assert_eq!(*of(rung, "read.requests_per_s"), Value::Integer(1_900));
        assert_eq!(*of(rung, "write.requests_per_s"), Value::Integer(100));
        for figure in ["p50_ns", "p90_ns", "p99_ns"] {
            for (side, latency) in [("read", 8192 + 2), ("write", 8192 + 2 + 1)] {
                let path = format!("{side}.{figure}");
                assert_eq!(*of(rung, &path), Value::Integer(latency), "{path}");
            }
        }
        assert_eq!(
            *of(rung, "processor_percent"),
            Value::Decimal("3.50".to_owned())
        );
        assert_eq!(
            *of(rung, "parts.0.depth_levels.1"),
            Value::Decimal("60.5".to_owned())
        );
    }
}

#[test]
fn a_run_that_another_program_a_changed_drive_or_fio_spoils_is_refused_in_the_record() {
    let stat = "sys/dev/block/259:0/stat";
    let read = STAT.trim_end().replacen(" 72 ", " 72000000000000 ", 1);
    let written = STAT
        .trim_end()
        .replacen("72 1 0 1 1", "72000000000000 1 0 1 1", 1);
    let shared = STAT.trim_end().replacen(" 72 ", " 82 ", 1);
    let trimmed = STAT.trim_end().replace("9 0 72 1 0 0", "9 0 80 1 0 0");
    let cases = [
        (
            format!("echo '{read}' > \"$dir/{stat}\""),
            "another program used the drive",
        ),
        (
            format!("echo '{written}' > \"$dir/{stat}\""),
            "another program used the drive",
        ),
        (
            format!("echo '{shared}' > \"$dir/{stat}\"; echo 9 > \"$dir/own\""),
            "counts 10 sectors moved and 0 discarded, and fio's own are 9 and 0",
        ),
        (
            format!("echo '{trimmed}' > \"$dir/{stat}\""),
            "and 8 discarded",
        ),
        (
            "echo NEW > \"$dir/sys/dev/block/259:0/device/serial\"".to_owned(),
            "is another drive",
        ),
        (
            "echo 'no engine' >&2; exit 3".to_owned(),
            "fio ended with exit status: 3: no engine",
        ),
        ("error=5".to_owned(), "it ended with error 5"),
    ];
    for (behavior, cause) in cases {
        let cell = Cell::new("measure-raw-spoiled");
        cell.write("behavior", &format!("{behavior}\n"));
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = cell.run(Word::Point, &line).expect_err(cause);
        assert!(refusal.contains(cause), "{cause}: {refusal}");
        let record = cell.record();
        assert_eq!(*of(&record, "exit"), Value::Integer(1), "{cause}");
        assert_eq!(*of(&record, "refusal"), text(&refusal), "{cause}");
        assert!(items(of(&record, "rungs")).is_empty(), "{cause}");
    }
}

#[test]
fn the_command_s_limit_ends_fio_and_leaves_no_process() {
    let cell = Cell::new("measure-raw-limit");
    cell.write("behavior", "exec sleep 600\n");
    let line = format!("{} --cpus 0 --limit-s 2 {POINT}", cell.drive(0));
    let refusal = cell
        .run(Word::Point, &line)
        .expect_err("a run past the limit");
    assert_eq!(refusal, "the command reached its 2 s and killed fio");
    let id = fs::read_to_string(cell.at("fio.pid")).expect("the stand-in's id");
    assert!(
        !Path::new("/proc").join(id.trim()).exists(),
        "fio is reaped"
    );
    assert_eq!(*of(&cell.record(), "refusal"), text(&refusal));
}

#[test]
fn a_condition_is_made_by_the_command_in_its_order() {
    let steps = |condition: &str| {
        let cell = Cell::new("measure-raw-condition");
        cell.write("behavior", "echo \"$*\" >> \"$dir/words\"\n");
        let line = format!(
            "{} --condition {condition} --span 2097152 {COMMON}",
            cell.drive(0)
        );
        cell.run(Word::Condition, &line)
            .expect("the condition is made");
        let record = cell.record();
        let steps = items(of(&record, "condition.steps")).iter();
        let steps: Vec<Value> = steps.map(|step| of(step, "step").clone()).collect();
        let words = fs::read_to_string(cell.at("words")).expect("the stand-in's words");
        let sized = |line: &str| {
            let kept = line.split(' ').filter(|word| {
                ["--rw=", "--bs=", "--size="]
                    .iter()
                    .any(|key| word.starts_with(key))
            });
            kept.collect::<Vec<_>>().join(" ")
        };
        (steps, words.lines().map(sized).collect::<Vec<_>>())
    };
    let fresh = [
        "--rw=trim --bs=1073741824 --size=1073741824",
        "--rw=write --bs=131072 --size=2097152",
    ];
    assert_eq!(
        steps("fresh"),
        (
            ["discard", "fill"].map(text).to_vec(),
            fresh.map(String::from).to_vec()
        )
    );
    let pass = ["--rw=write --bs=131072 --size=1073741824"; 2];
    let made = (
        ["pass", "pass"].map(text).to_vec(),
        pass.map(String::from).to_vec(),
    );
    assert_eq!(steps("preconditioned"), made);
}

fn workload() -> String {
    let path = "../../verification/measurement/targets/workload-nvme.json";
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    path.to_str().expect("UTF-8").to_owned()
}

#[test]
fn a_sweep_climbs_every_load_and_size_to_its_plateau_in_the_condition_it_made() {
    let cell = Cell::new("measure-raw-sweep");
    cell.write("behavior", "echo \"$2\" >> \"$dir/order\"\n");
    let (drive, workload) = (cell.drive(0), workload());
    let line = format!("{drive} --condition fresh --workload {workload} {COMMON}");
    cell.run(Word::Sweep, &line).expect("the sweep ends");
    let record = cell.record();
    let climbs = items(of(&record, "climbs"));
    let loads = ["random-read", "sequential-write", "mixed-95-5"].map(text);
    let sizes = (12..=20).map(|power| Value::Integer(1 << power));
    let sizes: Vec<Value> = sizes.chain([text("workload")]).collect();
    assert_eq!(climbs.len(), loads.len() * sizes.len());
    let asked = loads
        .iter()
        .flat_map(|load| sizes.iter().map(move |size| (load, size)));
    let walked = [(1, 1), (2, 1), (4, 1), (8, 1), (4, 2), (4, 1)];
    for (climb, asked) in climbs.iter().zip(asked) {
        assert_eq!((of(climb, "load"), of(climb, "size")), asked);
        assert_eq!(*of(climb, "bound"), text("drive"));
        assert_eq!(*of(climb, "least_in_flight"), Value::Integer(4));
        assert_eq!(*of(climb, "held_rung"), Value::Integer(5));
        assert_eq!(*of(climb, "rungs.2.load_ahead_s"), Value::Integer(2));
        assert_eq!(*of(climb, "rungs.5.load_ahead_s"), Value::Integer(38));
        assert_eq!(*of(climb, "ceiling.requests_per_s"), Value::Integer(4_000));
        let rungs = items(of(climb, "rungs")).iter();
        let rungs = rungs.map(|rung| (of(rung, "depth").clone(), of(rung, "queues").clone()));
        let expected =
            walked.map(|(depth, queues)| (Value::Integer(depth), Value::Integer(queues)));
        assert_eq!(rungs.collect::<Vec<_>>(), expected);
    }
    let payload = |at: usize| of(&climbs[at], "ceiling.payload_bytes_per_s");
    assert_eq!(*payload(0), Value::Null);
    assert!(matches!(payload(sizes.len() - 1), Value::Integer(1..)));
    let steps = items(of(&record, "condition.steps")).iter();
    let steps: Vec<_> = steps
        .map(|step| (of(step, "step"), of(step, "ahead_of")))
        .collect();
    let (discard, fill) = (text("discard"), text("fill"));
    let ahead = [&Value::Null, &loads[1], &loads[2]];
    let made = ahead
        .into_iter()
        .flat_map(|load| [(&discard, load), (&fill, load)]);
    assert_eq!(steps, made.collect::<Vec<_>>());
    let order = fs::read_to_string(cell.at("order")).expect("the stand-in's order");
    let order: Vec<&str> = order.lines().collect();
    let load = 2 + walked.len() * sizes.len();
    assert_eq!(order.len(), 3 * load);
    for first in [0, load, 2 * load] {
        let expected = ["--name=drive-0-discard", "--name=drive-0-fill"];
        assert_eq!(order[first..first + 2], expected);
    }
}

#[test]
fn a_sweep_on_queues_of_one_half_goes_on_to_the_plateau_of_both() {
    let cell = Cell::new("measure-raw-halves");
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-7\n");
    cell.fact(0, "mq/0/cpu_list", "0, 1\n");
    cell.fact(0, "mq/1/cpu_list", "2, 3, 4, 5, 6, 7\n");
    let served = "[[ \"$*\" == *--numjobs=[48]\\ * ]] && cap=8";
    cell.write(
        "behavior",
        &format!("{served}\n[ \"$count\" = 12 ] && error=5\n"),
    );
    let line = format!(
        "{} --condition fresh --cpus 0-7 --limit-s 600",
        cell.drive(0)
    );
    cell.run(Word::Sweep, &line)
        .expect_err("the first climb's end");
    let record = cell.record();
    let climb = of(&record, "climbs.0");
    assert_eq!(*of(climb, "bound"), text("drive"));
    assert_eq!(*of(climb, "ceiling.requests_per_s"), Value::Integer(8_000));
    assert_eq!(*of(climb, "least_in_flight"), Value::Integer(16));
    assert_eq!(*of(climb, "rungs.4.queues"), Value::Integer(2));
    assert_eq!(*of(climb, "rungs.4.requests_per_s"), Value::Integer(4_000));
}

#[test]
fn an_unsettled_climb_names_what_ran_out_and_the_sweep_goes_on_to_exit_1() {
    let cell = Cell::new("measure-raw-unsettled");
    let line = format!("{} --condition fresh --cpus 0 --limit-s 600", cell.drive(0));
    let refusal = cell
        .run(Word::Sweep, &line)
        .expect_err("one processor ends no climb");
    assert_eq!(refusal, "27 climbs read unsettled and hold no ceiling");
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
    for climb in items(of(&record, "climbs")) {
        assert_eq!(*of(climb, "bound"), text("unsettled"));
        assert_eq!(*of(climb, "ran_out"), text("processors"));
        assert_eq!(*of(climb, "ceiling"), Value::Null);
        assert_eq!(*of(climb, "held_rung"), Value::Null);
        assert_eq!(*of(climb, "least_in_flight"), Value::Integer(4));
    }
}

#[test]
fn a_sustained_sweep_overwrites_ahead_of_each_load_until_the_drive_settles() {
    let mut cell = Cell::new("measure-raw-sustained");
    cell.write("behavior", "echo \"$*\" >> \"$dir/words\"\n");
    let line = format!(
        "{} --condition sustained --span 4194304 {COMMON}",
        cell.drive(0)
    );
    cell.run(Word::Sweep, &line).expect("the sweep ends");
    let record = cell.record();
    let steps = items(of(&record, "condition.steps"));
    let read = steps
        .iter()
        .map(|step| (of(step, "step").clone(), of(step, "ahead_of").clone()));
    let (pass, over) = (text("pass"), text("overwrite"));
    let loads = ["sequential-write", "mixed-95-5"].map(text);
    let mut made = vec![
        (pass.clone(), Value::Null),
        (pass, Value::Null),
        (over.clone(), Value::Null),
    ];
    made.extend(loads.map(|load| (over.clone(), load)));
    assert_eq!(read.collect::<Vec<_>>(), made);
    let words = fs::read_to_string(cell.at("words")).expect("the stand-in's words");
    let over: Vec<&str> = words
        .lines()
        .filter(|line| line.contains("--rw=randwrite"))
        .collect();
    let asked = [
        "--bs=4096",
        "--iodepth=32",
        "--numjobs=2",
        "--size=2097152",
        "--runtime=75",
    ];
    assert!(
        asked.iter().all(|word| over[0].contains(word)),
        "{}",
        over[0]
    );
    let runs = |at: usize| match of(&steps[at], "runs") {
        Value::Integer(runs) => *runs as usize,
        other => panic!("{other:?}"),
    };
    assert!(runs(2) > 5, "a second of overwrites opens the condition");
    assert_eq!((runs(3), runs(4)), (5, 5));
    assert_eq!(over.len(), runs(2) + runs(3) + runs(4));
    assert_eq!(*of(&steps[3], "settled"), Value::Bool(true));
    assert_eq!(
        *of(&steps[3], "last_bytes_per_s.0.4"),
        Value::Integer(4_000 * 4096)
    );

    fs::remove_file(cell.at("record")).expect("the record goes");
    cell.write("behavior", "cap=$((count % 2 * 2 + 2))\n");
    cell.host.overwrites = (Duration::ZERO, Duration::ZERO);
    let refusal = cell
        .run(Word::Sweep, &line)
        .expect_err("a drive that never settles");
    assert!(refusal.contains("a drive has not settled"), "{refusal}");
    let record = cell.record();
    assert!(items(of(&record, "climbs")).is_empty());
    assert_eq!(
        *of(&record, "condition.steps.2.settled"),
        Value::Bool(false)
    );
}

#[test]
fn a_cut_sweep_keeps_its_finished_climbs_and_reads_the_open_one_as_cut() {
    let cell = Cell::new("measure-raw-cut");
    cell.write("behavior", "[ \"$count\" = 10 ] && error=5\n");
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    let refusal = cell
        .run(Word::Sweep, &line)
        .expect_err("the tenth run fails");
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
    assert_eq!(*of(&record, "refusal"), text(&refusal));
    let climbs = items(of(&record, "climbs"));
    let read = climbs
        .iter()
        .map(|climb| (of(climb, "bound"), items(of(climb, "rungs")).len()));
    assert_eq!(
        read.collect::<Vec<_>>(),
        [(&text("drive"), 6), (&text("cut"), 1)]
    );
    assert_eq!(*of(&climbs[1], "ceiling"), Value::Null);
}

#[test]
fn a_paced_split_runs_one_job_a_size_and_holds_each_size_s_p99() {
    let cell = Cell::new("measure-raw-paced");
    cell.write("behavior", "echo \"$*\" > \"$dir/words\"\n");
    let (drive, workload) = (cell.drive(0), workload());
    let shape = "--load mixed-95-5 --depth 2 --queues 2";
    let point = |rate: u64| format!("{drive} {COMMON} --workload {workload} {shape} --rate {rate}");
    cell.run(Word::Point, &point(1_000))
        .expect("the point is taken");
    let words = fs::read_to_string(cell.at("words")).expect("the stand-in's words");
    let rates = words
        .split_whitespace()
        .filter_map(|word| word.strip_prefix("--rate_iops="));
    assert_eq!(rates.collect::<Vec<_>>(), ["237,12", "118,6", "118,6"]);
    let record = cell.record();
    let rung = of(&record, "rungs.0");
    assert_eq!(*of(rung, "asked_in_flight"), Value::Integer(12));
    assert_eq!(*of(rung, "device_in_flight"), Value::Integer(2));
    assert_eq!(*of(rung, "pacing.form"), text("linear"));
    let offered = 2 * (237 + 12 + 118 + 6 + 118 + 6);
    assert_eq!(*of(rung, "pacing.offered_per_s"), Value::Integer(offered));
    let parts = items(of(rung, "parts"));
    assert_eq!(parts.len(), 3);
    for (part, size) in parts.iter().zip([8192, 16_384, 241_664]) {
        assert_eq!(*of(part, "size"), Value::Integer(size));
        assert_eq!(*of(part, "read.requests_per_s"), Value::Integer(3_800));
        assert_eq!(*of(part, "read.p99_ns"), Value::Integer(size + 4));
        assert_eq!(*of(part, "write.p99_ns"), Value::Integer(size + 4 + 1));
    }
    assert_eq!(*of(rung, "read.p50_ns"), Value::Integer(16_384 + 4));
    assert_eq!(*of(rung, "read.p99_ns"), Value::Integer(241_664 + 4));
    fs::remove_file(cell.at("record")).expect("the record goes");
    let refusal = cell
        .run(Word::Point, &point(100))
        .expect_err("a queue under one a second");
    assert!(refusal.contains("under one request a second"), "{refusal}");
    assert_eq!(cell.starts(), 1);
}

#[test]
fn a_raw_side_waits_for_its_instant_and_counts_its_seconds_behind_the_burst() {
    let cell = Cell::new("measure-raw-side");
    cell.write("behavior", "echo \"$*\" > \"$dir/words\"\n");
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    let at = now_us().expect("the clock") + 300_000;
    let side = format!("--start-at-us {at} --seconds 30 --burst-s 20");
    let line = format!(
        "{drives} {COMMON} --workload {} --load random-read --depth 2 --queues 1 {side}",
        workload()
    );
    cell.run(Word::Point, &line).expect("the side runs");
    let words = fs::read_to_string(cell.at("words")).expect("the stand-in's words");
    assert_eq!(
        words.matches("--ramp_time=20 --runtime=10").count(),
        2,
        "{words}"
    );
    let record = cell.record();
    let started = match of(&record, "fio_start_us") {
        Value::Integer(started) => *started,
        other => panic!("{other:?}"),
    };
    assert!(
        (at..at + 5_000_000).contains(&started),
        "{started} for {at}"
    );
    for (path, value) in [
        ("length.seconds", Value::Integer(30)),
        ("length.bytes", Value::Null),
        ("settled.burst_s", Value::Integer(20)),
        ("settled.burst_bytes", Value::Null),
        ("settled.requests_per_s", Value::Integer(4_000)),
        ("settled.bytes_per_s", Value::Integer(4_000 * 8192)),
    ] {
        assert_eq!(*of(&record, path), value, "{path}");
    }
    let payload = |path: &str| match of(&record, path) {
        Value::Integer(payload) => *payload,
        other => panic!("{path}: {other:?}"),
    };
    let rungs = [0, 1].map(|at| payload(&format!("rungs.{at}.payload_bytes_per_s")));
    assert_eq!(payload("settled.payload_bytes_per_s"), rungs[0] + rungs[1]);
    fs::remove_file(cell.at("record")).expect("the record goes");
    let short = line.replace("--burst-s 20", "--burst-s 26");
    cell.run(Word::Point, &short).expect("the side runs");
    assert_eq!(*of(&cell.record(), "settled"), Value::Null);
}

#[test]
fn a_side_of_bytes_writes_the_burst_ahead_and_counts_the_rest_from_where_it_ended() {
    let cell = Cell::new("measure-raw-bytes");
    cell.write("behavior", "pass_s=7\necho \"$*\" > \"$dir/words\"\n");
    let shape =
        "--load sequential-write --depth 2 --queues 2 --bytes 400000000 --burst-bytes 100000000";
    let line = format!(
        "{} {COMMON} --workload {} {shape}",
        cell.drive(0),
        workload()
    );
    cell.run(Word::Point, &line).expect("the side runs");
    assert_eq!(cell.starts(), 1);
    let words = fs::read_to_string(cell.at("words")).expect("the stand-in's words");
    let given = |key: &str| {
        let given = words.split_whitespace();
        let given = given.filter_map(|word| word.strip_prefix(key)?.parse::<u64>().ok());
        given.collect::<Vec<_>>()
    };
    let (ahead, whole) = (48 << 20, 192 << 20);
    assert_eq!(given("--size="), [ahead, whole - ahead]);
    assert_eq!(given("--offset="), [0, ahead]);
    assert_eq!(given("--offset_increment="), [whole; 2]);
    let stone = words
        .find("--stonewall=1")
        .expect("the count waits for the burst");
    assert!(
        stone > words.find("-count").expect("the counted job"),
        "{words}"
    );
    let record = cell.record();
    assert_eq!(*of(&record, "length.bytes"), Value::Integer(400_000_000));
    assert_eq!(
        *of(&record, "settled.burst_bytes"),
        Value::Integer(100_000_000)
    );
    let counted = 2 * (whole - ahead) / 7;
    assert_eq!(*of(&record, "settled.bytes_per_s"), Value::Integer(counted));
    let rungs = items(of(&record, "rungs"));
    assert_eq!(rungs.len(), 1);
    fs::remove_file(cell.at("record")).expect("the record goes");
    let past = line.replace("--bytes 400000000", "--bytes 1100000000");
    let refusal = cell.run(Word::Point, &past).expect_err("past the span");
    assert!(refusal.contains("in a span of 1073741824"), "{refusal}");
}

#[test]
fn a_condition_again_makes_its_last_step_alone_and_states_its_end() {
    let steps = |condition: &str| {
        let cell = Cell::new("measure-raw-again");
        let line = format!(
            "{} --condition {condition} --again --span 2097152 {COMMON}",
            cell.drive(0)
        );
        let before = now_us().expect("the clock");
        cell.run(Word::Condition, &line)
            .expect("the condition is made");
        let record = cell.record();
        let end = of(&record, "conditioned_us").clone();
        assert!(
            matches!(end, Value::Integer(end) if end >= before),
            "{end:?}"
        );
        assert_eq!(*of(&record, "condition.name"), text(condition));
        let steps = items(of(&record, "condition.steps")).iter();
        steps
            .map(|step| of(step, "step").clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(steps("fresh"), ["discard", "fill"].map(text));
    assert_eq!(steps("preconditioned"), [text("fill")]);
}
