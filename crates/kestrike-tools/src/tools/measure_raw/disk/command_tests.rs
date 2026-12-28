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
  unit=${held[bs]:-8192} whole= span=$((${held[runtime]:-1} * 1000))
  latency=$((unit + flight))
  [ "$flight" -gt "${cap:-4}" ] && flight=${cap:-4}
  local all=$((flight * span))
  [ -z "${held[runtime]}" ] && whole=$((held[size] / unit * unit)) all=1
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
    let cases: [(Edit, &str); 13] = [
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
    assert_eq!(*of(&record, "drives.1.queue_entries"), Value::Integer(1));
    assert_eq!(*of(&record, "cpus.1"), Value::Integer(1));
    assert_eq!(*of(&record, "drives.1.bytes"), Value::Integer(DRIVE_BYTES));
    assert_eq!(*of(&record, "drives.1.span_bytes"), Value::Integer(4 << 20));
    let rungs = items(of(&record, "rungs"));
    assert_eq!(rungs.len(), 2);
    for (rung, serial) in rungs.iter().zip(["SERIAL0", "SERIAL1"]) {
        assert_eq!(*of(rung, "serial"), text(serial));
        assert_eq!(*of(rung, "road"), text("kernel"));
        assert_eq!(*of(rung, "depth"), Value::Integer(2));
        assert_eq!(*of(rung, "nsid"), Value::Integer(1));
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
            *of(rung, "depth_levels.1"),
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
