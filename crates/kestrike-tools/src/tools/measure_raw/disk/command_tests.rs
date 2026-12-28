use super::super::drive::elf;
use super::*;
use crate::measure::reader::{Value, parse};
use crate::paths::tests::Scratch;
use crate::tools::measure_judge::DeviceHold;

const STAND_IN: &str = r##"#!/bin/bash
dir=${0%/*}
if [ "$1" = --version ]; then
  cat "$dir/release"
  exit
fi
echo start >> "$dir/starts"
echo $$ > "$dir/fio.pid"
count=$(wc -l < "$dir/starts")
[ -f "$dir/behavior" ] && . "$dir/behavior"
declare -A held
options=
groups=()
side() {
  local bytes=$((${2} * unit)) count=$2
  echo "\"$1\": {\"total_ios\": $count, \"io_bytes\": $bytes, \"runtime\": $span, \"short_ios\": 0," \
    "\"drop_ios\": 0, \"lat_ns\": {\"N\": $count, \"bins\": {\"$((latency + $3))\": $((count - count / 2))," \
    "\"$((latency + $3 + 10))\": $((count / 2 - count / 20)), \"$((latency + $3 + 20))\": $((count / 20))}}}"
}
trimmed() {
  local file=$(readlink -f "${held[filename]}")
  local stat=$dir/sys/dev/block/259:${file: -1}/stat
  local -a fields=($(<"$stat"))
  fields[13]=$((fields[13] + ${lost:-0} + held[size] / 512))
  echo "${fields[*]}" > "$stat"
}
group() {
  [ -z "$options" ] && return
  local flight=$((held[iodepth] * held[numjobs])) reads=0 writes=0 trims=0
  declare -F paced > /dev/null && pass_s=0 && paced > "$dir/pace" && pass_s=$(<"$dir/pace")
  unit=${held[bs]:-8192} span=$((${held[runtime]:-${pass_s:-1}} * 1000))
  latency=$((unit + flight))
  [ "$flight" -gt "${cap:-4}" ] && flight=${cap:-4}
  local all=$((flight * span))
  [ -z "${held[runtime]}" ] && all=$((held[size] / unit * held[numjobs]))
  case ${held[rw]} in
    randread) reads=$all ;;
    randrw) reads=$((all * 95 / 100)) writes=$((all * 5 / 100)) ;;
    trim)
      trims=$all
      trimmed ;;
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
const BOOT: &str = "0277bb5b-068b-4665-a6c7-dd39ec48f1cc\n";
const COMMON: &str = "--cpus 0-1 --limit-s 600";

struct Cell {
    scratch: Scratch,
    host: Host,
}

fn number(path: &Path) -> Result<u64, String> {
    let path = fs::canonicalize(path).map_err(|error| format!("{path:?}: {error}"))?;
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
                let mut own = own
                    .split_whitespace()
                    .map(|count| count.parse().unwrap_or(0));
                Ok([own.next().unwrap_or(0), own.next().unwrap_or(0)])
            },
            program: measure_judge::kernel_form,
            overwrites: (Duration::from_secs(1), Duration::from_secs(5_400)),
        };
        let cell = Cell { scratch, host };
        cell.write("sys/devices/virtual/dmi/id/product_name", "made.large\n");
        cell.write("proc/sys/kernel/random/boot_id", BOOT);
        cell.write("proc/self/io", "read_bytes: 0\n");
        cell.write("release", "fio-3.32\n");
        cell.write("proc/self/status", "Name:\tmade\nCpus_allowed_list:\t0-3\n");
        cell.write("proc/self/exe", "the tools");
        crate::stand_in::executable(&cell.at("fio"), STAND_IN);
        for minor in 0..2 {
            let drive = File::create_new(cell.at(&format!("drive{minor}"))).expect("a drive");
            drive.set_len(DRIVE_BYTES).expect("the drive's length");
            cell.fact(minor, "device/serial", &format!("SERIAL{minor}   \n"));
            cell.fact(minor, "nsid", "1\n");
            cell.fact(minor, &format!("device/nvme{minor}n1/nsid"), "1\n");
            cell.write(
                &format!("sys/class/nvme/nvme{minor}/serial"),
                &format!("SERIAL{minor}\n"),
            );
            cell.fact(minor, "queue/write_cache", "write through\n");
            cell.fact(minor, "queue/discard_max_bytes", "4096\n");
            cell.fact(minor, "stat", STAT);
            cell.fact(minor, "queue/iostats", "1\n");
            cell.fact(minor, "device/sqsize", "1\n");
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
        self.run_from(word, line, Instant::now())
    }

    fn run_from(&self, word: Word, line: &str, begun: Instant) -> Result<(), String> {
        let (fio, record) = (self.at("fio"), self.at("record"));
        let line = format!(
            "{line} --fio {} --record {}",
            fio.display(),
            record.display()
        );
        let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
        done(&self.host, word, &asked::read(word, &args)?, begun)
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
    let cases: [(Edit, &str); 19] = [
        (
            |cell| {
                cell.fact(0, "device/serial", "OTHER\n");
                cell.write("sys/class/nvme/nvme0/serial", "OTHER\n");
            },
            "the drive of serial \"OTHER\"",
        ),
        (
            |cell| cell.fact(0, "device/serial", " \n"),
            "device/serial\" states nothing",
        ),
        (
            |cell| cell.fact(0, "device/nvme0n2/nsid", "2\n"),
            "holds 2 namespaces, so the serial names no one drive",
        ),
        (
            |cell| cell.write("sys/class/nvme/nvme7/serial", "SERIAL0\n"),
            "2 NVMe controllers report the serial \"SERIAL0\"",
        ),
        (
            |cell| fs::remove_file(cell.at("proc/self/io")).expect("the counts"),
            "proc/self/io\" does not read",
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
            |cell| cell.host.program = elf,
            "is no program of its own but a script",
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
            "boot_id does not read",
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

fn kept(cell: &Cell, name: &str) -> String {
    fs::read_to_string(cell.at(name)).expect("the stand-in's file")
}

fn given(words: &str, key: &str) -> Vec<String> {
    let given = words
        .split_whitespace()
        .filter_map(|word| word.strip_prefix(key));
    given.map(str::to_owned).collect()
}

const NOTED: &str = "echo \"$*\" >> \"$dir/words\"
for word in \"$@\"; do
  [[ $word = --filename=* ]] && readlink -f \"${word#*=}\" >> \"$dir/opened\"
done
";

#[test]
fn a_point_behind_a_condition_drives_every_drive_and_queue_it_names() {
    let cell = Cell::new("measure-raw-point");
    let served = "[ \"$count\" = 3 ] && echo 10 > \"$dir/own\"
flock -sn \"$dir/drive1\" true; echo $? > \"$dir/lock\"
stat=$dir/sys/dev/block/259:1/stat
[ \"$count\" = 3 ] && { read -ra now < \"$stat\"; now[2]=82; echo \"${now[*]}\" > \"$stat\"; }
";
    cell.write("behavior", &format!("{served}{NOTED}"));
    cell.fact(1, "nsid", "7\n");
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    let shape = "--load mixed-95-5 --size 12288 --depth 1 --queues 2 --span 4194304";
    let line = format!("{drives} --condition fresh --cpus 3,0-2 --limit-s 600 {shape}");
    cell.run(Word::Point, &line).expect("the point is taken");
    assert_eq!(kept(&cell, "lock"), "1\n");
    let paths = ["drive0", "drive1"].map(|name| cell.at(name).display().to_string());
    let opened = kept(&cell, "opened");
    assert_eq!(opened.lines().collect::<Vec<_>>(), [&paths[..]; 3].concat());
    let words = kept(&cell, "words");
    let runs: Vec<&str> = words.lines().collect();
    assert_eq!(runs.len(), 3);
    for (run, cpus) in runs.iter().zip([["3", "1"], ["3", "1"], ["3,0", "1,2"]]) {
        assert_eq!(given(run, "--cpus_allowed="), cpus);
    }
    let region = 170 * 12_288;
    assert_eq!(
        given(runs[2], "--size="),
        [region.to_string(), region.to_string()]
    );
    assert_eq!(
        given(runs[2], "--offset_increment="),
        given(runs[2], "--size=")
    );
    assert_eq!(given(runs[2], "--ramp_time="), ["2"; 2]);
    assert_eq!(given(runs[2], "--runtime="), ["10"; 2]);
    let record = cell.record();
    let stated = [
        ("form", Value::Integer(1)),
        ("word", text("point")),
        ("exit", Value::Integer(0)),
        ("refusal", Value::Null),
        ("instance_type", text("made.large")),
        ("boot_id", text(BOOT.trim_end())),
        ("tools_sha256", text(&sha256::hex(b"the tools"))),
        ("condition.name", text("fresh")),
        ("condition.steps.0.step", text("discard")),
        ("condition.steps.1.step", text("fill")),
        ("drives.1.path", text(&paths[1])),
        ("drives.1.serial", text("SERIAL1")),
        ("drives.1.nsid", Value::Integer(7)),
        ("drives.1.queue_entries", Value::Integer(2)),
        ("drives.1.write_cache", text("write through")),
        ("drives.1.bytes", Value::Integer(DRIVE_BYTES)),
        ("drives.1.span_bytes", Value::Integer(4 << 20)),
        ("drives.0.processor_queues.0.0", Value::Integer(3)),
        ("drives.0.processor_queues.0.1", Value::Integer(1)),
        ("drives.0.processor_queues.1.1", Value::Integer(0)),
        ("rungs.0.serial", text("SERIAL0")),
        ("rungs.0.nsid", Value::Integer(1)),
        ("rungs.1.serial", text("SERIAL1")),
        ("rungs.1.nsid", Value::Integer(7)),
        ("rungs.1.road", text("kernel")),
        ("rungs.1.load", text("mixed-95-5")),
        ("rungs.1.size", Value::Integer(12_288)),
        ("rungs.1.depth", Value::Integer(1)),
        ("rungs.1.queues", Value::Integer(2)),
        ("rungs.1.region_bytes", Value::Integer(region)),
        ("rungs.1.asked_in_flight", Value::Integer(2)),
        ("rungs.1.device_in_flight", Value::Integer(2)),
        ("rungs.1.load_ahead_s", Value::Integer(2)),
        ("rungs.1.requests_per_s", Value::Integer(2_000)),
        ("rungs.1.bytes_per_s", Value::Integer(2_000 * 12_288)),
        ("rungs.1.read.requests", Value::Integer(19_000)),
        ("rungs.1.read.ran_ms", Value::Integer(10_000)),
        ("rungs.1.read.requests_per_s", Value::Integer(1_900)),
        ("rungs.1.write.requests_per_s", Value::Integer(100)),
        ("rungs.1.read.p50_ns", Value::Integer(12_290)),
        ("rungs.1.read.p90_ns", Value::Integer(12_300)),
        ("rungs.1.read.p99_ns", Value::Integer(12_310)),
        ("rungs.1.write.p50_ns", Value::Integer(12_291)),
        ("rungs.1.write.p90_ns", Value::Integer(12_301)),
        ("rungs.1.write.p99_ns", Value::Integer(12_311)),
        (
            "rungs.1.processor_percent",
            Value::Decimal("3.50".to_owned()),
        ),
        (
            "rungs.1.parts.0.depth_levels.1",
            Value::Decimal("60.5".to_owned()),
        ),
    ];
    for (path, value) in stated {
        assert_eq!(*of(&record, path), value, "{path}");
    }
    assert_eq!(items(of(&record, "rungs")).len(), 2);
}

#[test]
fn a_load_of_one_side_states_the_other_as_null_on_a_drive_that_takes_no_discard() {
    for (load, word, asked, other) in [
        ("random-read", "randread", "read", "write"),
        ("sequential-write", "write", "write", "read"),
    ] {
        let cell = Cell::new("measure-raw-side");
        cell.write("behavior", NOTED);
        cell.fact(0, "queue/discard_max_bytes", "0\n");
        let shape = "--size 4096 --depth 2 --queues 1 --condition preconditioned";
        let line = format!("{} {COMMON} --load {load} {shape}", cell.drive(0));
        cell.run(Word::Point, &line).expect(load);
        assert_eq!(
            given(&kept(&cell, "words"), "--rw="),
            ["write", "write", word]
        );
        let record = cell.record();
        let rung = of(&record, "rungs.0");
        assert_eq!(*of(rung, other), Value::Null, "{load}");
        assert_eq!(
            *of(of(rung, asked), "requests_per_s"),
            Value::Integer(2_000)
        );
    }
}

#[test]
fn a_run_that_another_program_a_changed_drive_or_fio_spoils_is_refused_in_the_record() {
    let stat = "sys/dev/block/259:0/stat";
    let read = |sectors| format!("9 0 {sectors} 1 9 0 72 1 0 1 1 9 0 72 1 0 0");
    let written = "9 0 72 1 9 0 73 1 0 1 1 9 0 72 1 0 0";
    let flying = "9 0 72 1 9 0 72 1 3 1 1 9 0 72 1 0 0";
    let trimmed = "9 0 72 1 9 0 72 1 0 1 1 9 0 80 1 0 0";
    let put = |text: &str| format!("echo '{text}' > \"$dir/{stat}\"");
    let cases = [
        (
            format!("{}; echo 9 > \"$dir/own\"", put(&read(82))),
            "counts 10 sectors read, and fio's own are 9",
        ),
        (
            format!("{}; echo 9000 0 > \"$dir/own\"", put(written)),
            "counts 1 sectors written, and fio's own are 0",
        ),
        (put(flying), "has 3 requests in flight"),
        (put(trimmed), "8 sectors discarded of 0"),
        (
            "echo NEW > \"$dir/sys/class/nvme/nvme0/serial\"
echo NEW > \"$dir/sys/dev/block/259:0/device/serial\""
                .to_owned(),
            "is another drive",
        ),
        (
            "truncate -s 2G \"$dir/drive0\"".to_owned(),
            "of 2147483648 now",
        ),
        (
            "echo 'no engine' >&2; exit 3".to_owned(),
            "fio ended with exit status: 3: no engine",
        ),
        ("error=5".to_owned(), "it ended with error 5"),
        (
            "mv \"$dir/record\" \"$dir/moved\"; echo other > \"$dir/record\"".to_owned(),
            "the name holds another file than the one made",
        ),
    ];
    for (behavior, cause) in cases {
        let cell = Cell::new("measure-raw-spoiled");
        cell.write("behavior", &format!("{behavior}\n"));
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = cell.run(Word::Point, &line).expect_err(cause);
        assert!(refusal.contains(cause), "{cause}: {refusal}");
        if cell.at("moved").exists() {
            assert_eq!(
                (kept(&cell, "record"), kept(&cell, "moved")),
                ("other\n".into(), String::new())
            );
            continue;
        }
        let record = cell.record();
        assert_eq!(*of(&record, "exit"), Value::Integer(1), "{cause}");
        assert_eq!(*of(&record, "refusal"), text(&refusal), "{cause}");
        assert!(items(of(&record, "rungs")).is_empty(), "{cause}");
    }
}

fn number_behind_a_run(path: &Path) -> Result<u64, String> {
    let root = fs::canonicalize(path).map_err(|error| error.to_string())?;
    let root = root.parent().expect("the cell").to_owned();
    if root.join("late").exists() {
        fs::remove_file(root.join("late")).expect("the mark goes");
        let late = "9 0 72 1 9 0 73 1 0 1 1 9 0 2097224 1 0 0\n";
        fs::write(root.join("sys/dev/block/259:0/stat"), late).expect("the counters");
    }
    number(path)
}

#[test]
fn a_later_run_is_refused_for_what_it_finds_and_the_finished_steps_stay() {
    type Later<'c> = (&'c str, fn(&mut Cell), &'c str, usize, &'c [&'c str]);
    let cases: [Later<'_>; 4] = [
        ("[ \"$count\" = 2 ] && error=5", |_| {}, "it ended with error 5", 2, &["discard"]),
        ("[ \"$count\" = 1 ] && lost=-1", |_| {}, "2097151 discarded sectors of the 2097152", 1, &[]),
        (
            "touch \"$dir/late\"",
            |cell| cell.host.number = number_behind_a_run,
            "another program used a drive between two runs of fio",
            1,
            &["discard"],
        ),
        (
            "echo 9000 > \"$dir/own\"
[ \"$count\" = 3 ] && echo '9 0 73 1 9 0 72 1 0 1 1 9 0 2097224 1 0 0' > \"$dir/sys/dev/block/259:0/stat\"",
            |_| {},
            "counts 1 sectors read, and fio's own are 0",
            3,
            &["discard", "fill"],
        ),
    ];
    for (behavior, edit, cause, starts, steps) in cases {
        let mut cell = Cell::new("measure-raw-later");
        cell.write("behavior", &format!("{behavior}\n"));
        edit(&mut cell);
        let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
        let refusal = cell.run(Word::Point, &line).expect_err(cause);
        assert!(refusal.contains(cause), "{cause}: {refusal}");
        assert_eq!(cell.starts(), starts, "{cause}");
        let record = cell.record();
        let done = items(of(&record, "condition.steps")).iter();
        let done: Vec<Value> = done.map(|step| of(step, "step").clone()).collect();
        assert_eq!(
            done,
            steps.iter().copied().map(text).collect::<Vec<_>>(),
            "{cause}"
        );
        assert!(items(of(&record, "rungs")).is_empty(), "{cause}");
    }
}

#[test]
fn a_name_that_moves_behind_the_admission_leads_fio_to_the_marked_drive_alone() {
    let cell = Cell::new("measure-raw-moved");
    let alias = cell.at("alias");
    std::os::unix::fs::symlink(cell.at("drive0"), &alias).expect("the alias");
    let moved = "ln -sfn \"$dir/drive1\" \"$dir/alias\"\n";
    cell.write("behavior", &format!("{moved}{NOTED}"));
    let line = format!("--drive {}=SERIAL0 {COMMON} {POINT}", alias.display());
    let refusal = cell.run(Word::Point, &line).expect_err("the name moved");
    assert!(
        refusal.contains("is another drive than the one held"),
        "{refusal}"
    );
    assert_eq!(
        kept(&cell, "opened"),
        format!("{}\n", cell.at("drive0").display())
    );
}

#[test]
fn a_drive_that_another_program_locks_ends_the_wait_at_the_command_s_limit() {
    let cell = Cell::new("measure-raw-locked");
    let other = File::open(cell.at("drive0")).expect("the drive");
    other.lock().expect("the other program's lock");
    let begun = Instant::now();
    let line = format!("{} --cpus 0 --limit-s 1 {POINT}", cell.drive(0));
    let refusal = cell.run(Word::Point, &line).expect_err("a locked drive");
    assert!(
        refusal.contains("locked by another program: the command's limit"),
        "{refusal}"
    );
    assert!(
        begun.elapsed() < Duration::from_secs(8),
        "the limit ends the wait"
    );
    assert!(cell.starts() == 0 && !cell.at("record").exists());
}

#[test]
fn a_fio_of_another_release_or_a_limit_that_has_passed_writes_no_drive() {
    let cell = Cell::new("measure-raw-release");
    cell.write("release", "fio-3.33\n");
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = cell.run(Word::Point, &line).expect_err("another release");
    assert_eq!(
        refusal,
        "fio answers --version with \"fio-3.33\" and not \"fio-3.32\""
    );
    assert_eq!(cell.starts(), 0);
    assert_eq!(*of(&cell.record(), "refusal"), text(&refusal));

    let cell = Cell::new("measure-raw-passed");
    let begun = Instant::now()
        .checked_sub(Duration::from_secs(601))
        .expect("an earlier start");
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = cell
        .run_from(Word::Point, &line, begun)
        .expect_err("a limit that passed");
    assert_eq!(refusal, "the command reached its 600 s");
    assert_eq!(cell.starts(), 0);
    assert_eq!(*of(&cell.record(), "refusal"), text(&refusal));
}

#[test]
fn the_command_s_limit_ends_fio_and_leaves_no_process() {
    let cell = Cell::new("measure-raw-limit");
    cell.write("behavior", "exec sleep 600\n");
    let line = format!("{} --cpus 0 --limit-s 5 {POINT}", cell.drive(0));
    let refusal = cell
        .run(Word::Point, &line)
        .expect_err("a run past the limit");
    assert_eq!(refusal, "the command reached its 5 s and killed fio");
    let id = kept(&cell, "fio.pid");
    assert!(
        !Path::new("/proc").join(id.trim()).exists(),
        "fio is reaped"
    );
    assert_eq!(*of(&cell.record(), "refusal"), text(&refusal));
}

#[test]
fn a_condition_is_made_by_the_command_in_its_order_on_every_drive() {
    let made = |condition: &str| {
        let cell = Cell::new("measure-raw-condition");
        cell.write("behavior", NOTED);
        let drives = format!("{} {}", cell.drive(0), cell.drive(1));
        let line = format!("{drives} --condition {condition} --span 2097152 {COMMON}");
        cell.run(Word::Condition, &line)
            .expect("the condition is made");
        let words = kept(&cell, "words");
        assert_eq!(given(&words, "--cpus_allowed="), ["0", "1", "0", "1"]);
        assert_eq!(given(&words, "--numjobs="), ["1"; 4]);
        assert!(given(&words, "--runtime=").is_empty(), "{words}");
        let paths = ["drive0", "drive1", "drive0", "drive1"].map(|name| cell.at(name));
        assert_eq!(
            kept(&cell, "opened")
                .lines()
                .map(Path::new)
                .collect::<Vec<_>>(),
            paths
        );
        ["--rw=", "--bs=", "--size="].map(|key| given(&words, key))
    };
    let (drive, span, block) = ("1073741824", "2097152", "131072");
    let fresh = [["trim", "write"], [drive, block], [drive, span]];
    assert_eq!(
        made("fresh"),
        fresh.map(|[first, then]| [first, first, then, then].to_vec())
    );
    let pass = ["write", block, drive].map(|word| vec![word; 4]);
    assert_eq!(made("preconditioned"), pass);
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
        assert_eq!(*of(part, "read.p99_ns"), Value::Integer(size + 24));
        assert_eq!(*of(part, "write.p99_ns"), Value::Integer(size + 25));
    }
    assert_eq!(*of(rung, "read.p50_ns"), Value::Integer(16_384 + 4));
    assert_eq!(*of(rung, "read.p99_ns"), Value::Integer(241_664 + 24));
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
    let whole = line.replace("--queues 2", "--queues 1");
    for (from, to, reason) in [
        ("400000000", "1100000000", "in a span of 1073741824"),
        (
            "400000000",
            "18446744073709551615",
            "in a span of 1073741824",
        ),
        ("100000000", "1000000", "by over 1 percent"),
    ] {
        let line = format!("{whole} --condition preconditioned").replace(from, to);
        let refusal = cell.run(Word::Point, &line).expect_err(to);
        assert!(refusal.contains(reason), "{to}: {refusal}");
    }
    assert_eq!(cell.starts(), 1, "no refused length reaches a drive");
    assert!(!cell.at("record").exists());
}

#[test]
fn a_side_counts_five_seconds_of_a_drive_and_not_of_its_queues_together() {
    let shape = "--load sequential-write --depth 2 --queues 2 --bytes 400000000";
    for (seconds, counted) in [(4, false), (5, true)] {
        let cell = Cell::new("measure-raw-short");
        cell.write("behavior", &format!("pass_s={seconds}\n"));
        let (drive, workload) = (cell.drive(0), workload());
        let line = format!("{drive} {COMMON} --workload {workload} {shape}");
        cell.run(Word::Point, &line).expect("the side runs");
        let settled = of(&cell.record(), "settled").clone();
        assert_eq!(settled != Value::Null, counted, "{seconds}: {settled:?}");
    }
}

#[test]
fn drives_that_counted_for_unlike_times_give_no_joint_rate() {
    let shape = "--load sequential-write --depth 2 --queues 1 --bytes 400000000";
    for (slow, joint) in [(10, true), (9, true), (8, false)] {
        let cell = Cell::new("measure-raw-apart");
        let behavior = format!(
            "runs=0\npaced() {{ runs=$((runs + 1)); [ $runs = 1 ] && echo {slow} || echo 10; }}\n"
        );
        cell.write("behavior", &behavior);
        let drives = format!("{} {}", cell.drive(0), cell.drive(1));
        let line = format!("{drives} {COMMON} --workload {} {shape}", workload());
        let ran = cell.run(Word::Point, &line);
        assert_eq!(ran.is_ok(), joint, "{slow}: {ran:?}");
        if let Err(why) = ran {
            assert!(
                why.contains("one drive counted 8000 ms and another 10000"),
                "{why}"
            );
        }
    }
}

#[test]
fn a_start_is_read_at_the_spawn_and_one_behind_the_limit_reaches_no_drive() {
    let cell = Cell::new("measure-raw-start");
    cell.write("behavior", "date +%s%N > \"$dir/began\"\n");
    let line = format!(
        "{} {COMMON} --size 8192 --load random-read --depth 2 --queues 1",
        cell.drive(0)
    );
    let mut slow = Cell::new("measure-raw-start-slow");
    slow.host.moved = |_| {
        std::thread::sleep(Duration::from_millis(400));
        Ok([1 << 40, 1 << 40])
    };
    let at = now_us().expect("the clock") + 100_000;
    let waits = line.replace(&cell.drive(0), &slow.drive(0));
    slow.run(Word::Point, &format!("{waits} --start-at-us {at}"))
        .expect("the point runs");
    let started = of(&slow.record(), "fio_start_us").clone();
    let behind = matches!(started, Value::Integer(started) if started >= at + 400_000);
    assert!(
        behind,
        "the work ahead of the spawn counts: {started:?} for {at}"
    );
    assert_eq!(*of(&slow.record(), "conditioned_us"), Value::Null);
    let late = now_us().expect("the clock") + 601_000_000;
    let late = format!("{line} --condition preconditioned --start-at-us {late}");
    let refusal = cell.run(Word::Point, &late).expect_err("past the limit");
    assert!(refusal.contains("behind the end of --limit-s"), "{refusal}");
    assert_eq!(cell.starts(), 0);
}

#[test]
fn a_condition_again_makes_its_last_step_alone_and_states_its_end() {
    let steps = |condition: &str| {
        let cell = Cell::new("measure-raw-again");
        cell.write("behavior", "[ \"$1\" = --version ] || sleep 0.2\n");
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
            matches!(end, Value::Integer(end) if end >= before + 200_000),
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
