use super::super::drive::elf;
use super::*;
use crate::measure::reader::{Value, parse};
use crate::paths::tests::Scratch;
use crate::tools::measure_judge::DeviceHold;

const STAND_IN: &str = r##"#!/bin/bash
dir=${0%/*}
if [ "$1" = --version ]; then
  echo asked >> "$dir/asked"
  cat "$dir/release"
  exit
fi
echo start >> "$dir/starts"
echo $$ > "$dir/fio.pid"
count=$(wc -l < "$dir/starts")
foreign() {
  local stat=$dir/sys/dev/block/259:$1/stat
  local -a fields=($(<"$stat"))
  fields[$2]=$((fields[$2] + $3))
  echo "${fields[*]}" > "$stat"
}
own() {
  local -a sums=(0 0)
  [ -f "$dir/own" ] && sums=($(<"$dir/own"))
  echo "$((sums[0] + $1)) $((sums[1] + $2))" > "$dir/own"
}
[ -f "$dir/behavior" ] && . "$dir/behavior"
declare -A held
options=
entries=()
number=0
side() {
  local bytes=$((${2} * unit)) count=$2
  echo "\"$1\": {\"total_ios\": $count, \"io_bytes\": $bytes, \"runtime\": $span, \"short_ios\": 0," \
    "\"drop_ios\": 0, \"lat_ns\": {\"N\": $count, \"bins\": {\"$((latency + $3))\": $((count - count / 2))," \
    "\"$((latency + $3 + 10))\": $((count / 2 - count / 20)), \"$((latency + $3 + 20))\": $((count / 20))}}}"
}
group() {
  [ -z "$options" ] && return
  local flight=$((held[iodepth] * held[numjobs])) reads=0 writes=0 trims=0
  unit=${held[bs]:-8192} span=$((${held[runtime]:-1} * 1000))
  latency=$((unit + flight + 100 * number))
  [ "$flight" -gt "${cap:-4}" ] && flight=${cap:-4}
  local all=$((flight * span / held[numjobs]))
  [ -z "${held[runtime]}" ] && all=$((held[size] / unit))
  case ${held[rw]} in
    randread) reads=$all ;;
    randrw) reads=$((all * 95 / 100)) writes=$((all * 5 / 100)) ;;
    trim) trims=$all ;;
    *) writes=$all ;;
  esac
  local file=$(readlink -f "${held[filename]}") sectors=$((held[numjobs] * unit / 512))
  foreign ${file: -1} 2 $((reads * sectors - ${short:-0}))
  foreign ${file: -1} 6 $((writes * sectors))
  foreign ${file: -1} 13 $((trims * sectors + ${lost:-0}))
  own $((reads * sectors)) $((writes * sectors))
  local entry="{\"groupid\": $number, \"error\": ${error:-0}, \"job options\": {${options%, }},
    $(side read $reads 0), $(side write $writes 1), $(side trim $trims 0),
    \"job_runtime\": $span, \"usr_cpu\": 1.5, \"sys_cpu\": 2.0,
    \"sync\": {\"total_ios\": 0}, \"iodepth_level\": {\"1\": 60.5, \"2\": 39.5, \"4\": 0.0, \"8\": 0.0,
    \"16\": 0.0, \"32\": 0.0, \">=64\": 0.0}}"
  for ((queue = 0; queue < held[numjobs]; queue++)); do entries+=("$entry"); done
  number=$((number + 1))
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
echo "{\"fio version\": \"fio-3.32\", \"jobs\": [${entries[*]}]}"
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
            clock: |begun, asked| begun.elapsed().max(asked).max(Duration::from_secs(1)),
        };
        let cell = Cell { scratch, host };
        cell.write("sys/devices/virtual/dmi/id/product_name", "made.large\n");
        cell.write("proc/sys/kernel/random/boot_id", BOOT);
        cell.write("proc/self/io", "read_bytes: 0\n");
        cell.write("sys/devices/system/cpu/online", "0-3\n");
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
            cell.fact(minor, "inflight", "       0        0\n");
            cell.fact(minor, "queue/iostats", "1\n");
            cell.fact(minor, "queue/logical_block_size", "512\n");
            cell.fact(minor, "ro", "0\n");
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
    let cases: [(Edit, &str); 21] = [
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
            "its stat reads \"1 2 3\"",
        ),
        (
            |cell| cell.fact(0, "inflight", "2 1\n"),
            "has 3 requests in flight",
        ),
        (
            |cell| {
                let nsid = cell.at("sys/dev/block/259:0/device/nvme0n2/nsid");
                fs::create_dir(nsid.parent().expect("a directory")).expect("a namespace");
                std::os::unix::fs::symlink("nsid", nsid).expect("a loop");
            },
            "nvme0n2/nsid\" does not read",
        ),
        (
            |cell| cell.fact(0, "queue/iostats", "0\n"),
            "its queue/iostats reads 0 and not 1",
        ),
        (|cell| cell.fact(0, "ro", "1\n"), "its ro reads 1 and not 0"),
        (
            |cell| cell.fact(0, "queue/logical_block_size", "8192\n"),
            "takes blocks of 8192 bytes",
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
        assert!(!cell.at("asked").exists(), "{cause}");
        assert!(!cell.at("record").exists(), "{cause}");
    }
}

#[test]
fn a_shape_or_a_record_s_place_that_cannot_serve_writes_no_drive() {
    let cell = Cell::new("measure-raw-place");
    let line = |shape: &str| format!("{} --condition fresh {COMMON} {shape}", cell.drive(0));
    let queues = line("--load random-read --size 4096 --depth 1 --queues 3");
    let refusal = cell.run(Word::Point, &queues).expect_err("two processors");
    assert!(
        refusal.contains("2 processors for its 3 queues"),
        "{refusal}"
    );
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-2047\n");
    for (online, cpus, cause) in [
        ("0-1", "0,3", "names 3, and fio takes numbers below 2,"),
        ("0-1", "0,2", "names 2, and fio takes numbers below 2,"),
        (
            "0-2047",
            "0,1024",
            "names 1024, and fio takes numbers below 2048, the count online, and below 1024",
        ),
    ] {
        cell.write("sys/devices/system/cpu/online", &format!("{online}\n"));
        let apart = line(POINT).replace("--cpus 0-1", &format!("--cpus {cpus}"));
        let refusal = cell.run(Word::Point, &apart).expect_err(cause);
        assert!(refusal.contains(cause), "{refusal}");
    }
    let pipe = std::ffi::CString::new(cell.at("pipe").into_os_string().into_encoded_bytes());
    let pipe = pipe.expect("no NUL in the path");
    // SAFETY: `pipe` is a NUL-terminated string that lives until `mkfifo` returns.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    for (record, cause) in [
        ("pipe/record", "Not a directory"),
        ("absent/record", "No such file"),
        ("made/", "Not a directory"),
    ] {
        let record = cell.at(record);
        let rest = format!(
            "--fio {} --record {}",
            cell.at("fio").display(),
            record.display()
        );
        let line = format!("{} {rest}", line(POINT));
        let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
        let asked = asked::read(Word::Point, &args).expect("the line reads");
        let refusal = done(&cell.host, Word::Point, &asked, Instant::now()).expect_err(cause);
        assert!(refusal.contains(cause), "{refusal}");
    }
    assert_eq!(cell.starts(), 0);
    assert!(!cell.at("made").exists());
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
    let served = "[ \"$count\" = 3 ] && { own 10 0; foreign 1 2 10; }
flock -sn \"$dir/drive1\" true; echo $? > \"$dir/lock\"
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
        ("drives.1.queue_entries", Value::Integer(1)),
        ("drives.1.write_cache", text("write through")),
        ("drives.1.bytes", Value::Integer(DRIVE_BYTES)),
        ("drives.1.span_bytes", Value::Integer(4 << 20)),
        ("cpus.0", Value::Integer(3)),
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
        ("rungs.1.requests_per_s", Value::Integer(2_000)),
        ("rungs.1.bytes_per_s", Value::Integer(2_000 * 12_288)),
        ("rungs.1.read.requests", Value::Integer(19_000)),
        ("rungs.1.read.ran_ms", Value::Integer(10_000)),
        ("rungs.1.read.requests_per_s", Value::Integer(1_900)),
        ("rungs.1.write.requests_per_s", Value::Integer(100)),
        ("rungs.0.read.p50_ns", Value::Integer(12_290)),
        ("rungs.1.read.p50_ns", Value::Integer(12_390)),
        ("rungs.0.read.p90_ns", Value::Integer(12_300)),
        ("rungs.1.read.p90_ns", Value::Integer(12_400)),
        ("rungs.0.read.p99_ns", Value::Integer(12_310)),
        ("rungs.1.read.p99_ns", Value::Integer(12_410)),
        ("rungs.0.write.p50_ns", Value::Integer(12_291)),
        ("rungs.1.write.p50_ns", Value::Integer(12_391)),
        ("rungs.0.write.p90_ns", Value::Integer(12_301)),
        ("rungs.1.write.p90_ns", Value::Integer(12_401)),
        ("rungs.0.write.p99_ns", Value::Integer(12_311)),
        ("rungs.1.write.p99_ns", Value::Integer(12_411)),
        (
            "rungs.1.processor_percent",
            Value::Decimal("3.50".to_owned()),
        ),
        (
            "rungs.1.depth_levels.1",
            Value::Decimal("60.500000".to_owned()),
        ),
    ];
    for (path, value) in stated {
        assert_eq!(*of(&record, path), value, "{path}");
    }
    assert_eq!(items(of(&record, "rungs")).len(), 2);
}

#[test]
fn a_load_of_one_side_states_the_other_as_null_on_a_drive_that_takes_no_discard() {
    for (load, asked, other, condition, ran) in [
        (
            "random-read",
            "read",
            "write",
            "as-found",
            &["randread"][..],
        ),
        (
            "sequential-write",
            "write",
            "read",
            "preconditioned",
            &["write"; 3],
        ),
    ] {
        let cell = Cell::new("measure-raw-side");
        cell.write("behavior", NOTED);
        cell.fact(0, "queue/discard_max_bytes", "0\n");
        let shape = "--size 4096 --depth 2 --queues 1";
        let mut line = format!("{} {COMMON} --load {load} {shape}", cell.drive(0));
        if condition != "as-found" {
            line = format!("{line} --condition {condition}");
        }
        cell.run(Word::Point, &line).expect(load);
        assert_eq!(given(&kept(&cell, "words"), "--rw="), ran);
        let record = cell.record();
        assert_eq!(*of(&record, "condition.name"), text(condition));
        assert_eq!(items(of(&record, "condition.steps")).len(), ran.len() - 1);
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
    let cases = [
        (
            "foreign 0 2 10".to_owned(),
            "counts 160010 sectors read, and fio's own are 160000",
        ),
        (
            "own 0 9000; foreign 0 6 1".to_owned(),
            "1 sectors written, and no write was asked",
        ),
        (
            "short=8; own 8 0".to_owned(),
            "the kernel counts 159992 sectors read on",
        ),
        ("foreign 0 8 3".to_owned(), "has 3 requests in flight"),
        (
            "echo 1 0 > \"$dir/sys/dev/block/259:0/inflight\"".to_owned(),
            "has 1 requests in flight",
        ),
        ("foreign 0 13 8".to_owned(), "8 sectors discarded of 0"),
        ("foreign 0 15 1".to_owned(), "it flushed the drive 1 times"),
        (
            "echo NEW > \"$dir/sys/class/nvme/nvme0/serial\"
echo NEW > \"$dir/sys/dev/block/259:0/device/serial\""
                .to_owned(),
            "is not as it was at the hold",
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
        (
            "error=5; mv \"$dir/record\" \"$dir/moved\"; echo other > \"$dir/record\"".to_owned(),
            "it ended with error 5 in group 0; --record",
        ),
    ];
    for (behavior, cause) in cases {
        let cell = Cell::new("measure-raw-spoiled");
        cell.write("behavior", &format!("{behavior}\n"));
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = cell.run(Word::Point, &line).expect_err(cause);
        assert!(refusal.contains(cause), "{cause}: {refusal}");
        if cell.at("moved").exists() {
            assert_eq!(kept(&cell, "record"), "other\n");
            let moved = kept(&cell, "moved");
            let refused = behavior.starts_with("error=5");
            assert_eq!(moved.contains("it ended with error 5"), refused, "{moved}");
            assert_eq!(moved.is_empty(), !refused, "{moved}");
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
        let stat = root.join("sys/dev/block/259:0/stat");
        let held = fs::read_to_string(&stat).expect("the counters");
        let mut fields: Vec<&str> = held.split_whitespace().collect();
        assert_eq!(fields[6], "72");
        fields[6] = "73";
        fs::write(stat, fields.join(" ")).expect("the counters");
    }
    number(path)
}

#[test]
fn a_later_run_is_refused_for_what_it_finds_and_the_finished_steps_stay() {
    type Later<'c> = (&'c str, fn(&mut Cell), &'c str, usize, &'c [&'c str]);
    let cases: [Later<'_>; 6] = [
        (
            "[ \"$count\" = 2 ] && error=5",
            |_| {},
            "it ended with error 5",
            2,
            &["discard"],
        ),
        (
            "[ \"$count\" = 1 ] && lost=-1",
            |_| {},
            "2097151 discarded sectors of the 2097152",
            1,
            &[],
        ),
        (
            "[ \"$count\" = 1 ] && lost=1",
            |_| {},
            "2097153 sectors discarded of 2097152",
            1,
            &[],
        ),
        (
            "touch \"$dir/late\"",
            |cell| cell.host.number = number_behind_a_run,
            "another program used a drive between two runs of fio",
            1,
            &["discard"],
        ),
        (
            "[ \"$count\" = 2 ] && foreign 0 6 1",
            |_| {},
            "counts 2097153 sectors written, and fio's own are 2097152",
            2,
            &["discard"],
        ),
        (
            "[ \"$count\" = 3 ] && foreign 0 2 1",
            |_| {},
            "counts 160001 sectors read, and fio's own are 160000",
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
        assert_eq!(*of(&record, "exit"), Value::Integer(1), "{cause}");
        assert_eq!(*of(&record, "refusal"), text(&refusal), "{cause}");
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
fn each_drive_s_counters_are_held_to_its_own_work() {
    for (behavior, cause) in [
        (
            "foreign 0 13 -8; foreign 1 13 8",
            "counts 2097144 discarded sectors",
        ),
        (
            "[ \"$count\" = 3 ] && { foreign 0 2 -8; foreign 1 2 8; }",
            "counts 159992 sectors read on",
        ),
        (
            "[ \"$count\" = 2 ] && { foreign 0 6 -8; foreign 1 6 8; }",
            "counts 2097144 sectors written on",
        ),
    ] {
        let cell = Cell::new("measure-raw-each");
        cell.write("behavior", &format!("{behavior}\n"));
        let drives = format!("{} {}", cell.drive(0), cell.drive(1));
        let line = format!("{drives} --condition fresh {COMMON} {POINT}");
        let refusal = cell.run(Word::Point, &line).expect_err(cause);
        assert!(refusal.contains(cause), "{cause}: {refusal}");
        assert!(items(of(&cell.record(), "rungs")).is_empty(), "{cause}");
    }
}

fn number_that_moves_the_name(path: &Path) -> Result<u64, String> {
    let read = number(path);
    let drive = fs::canonicalize(path).map_err(|error| error.to_string())?;
    let root = drive.parent().expect("the cell");
    fs::remove_file(root.join("alias")).expect("the alias goes");
    std::os::unix::fs::symlink(root.join("drive1"), root.join("alias")).expect("another drive");
    read
}

#[test]
fn a_name_that_moves_behind_the_read_of_its_serial_starts_no_fio() {
    let mut cell = Cell::new("measure-raw-swapped");
    let alias = cell.at("alias");
    std::os::unix::fs::symlink(cell.at("drive0"), &alias).expect("the alias");
    cell.host.number = number_that_moves_the_name;
    cell.host.hold = |path| {
        let held = fs::canonicalize(path).expect("the held drive");
        assert!(held.ends_with("drive0"), "{held:?}");
        measure_judge::admitted(path)
    };
    let line = format!("--drive {}=SERIAL0 {COMMON} {POINT}", alias.display());
    let refusal = cell.run(Word::Point, &line).expect_err("the name moved");
    assert!(
        refusal.contains("is not as it was at the hold"),
        "{refusal}"
    );
    assert!(!cell.at("asked").exists() && !cell.at("record").exists());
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
        refusal.contains("is not as it was at the hold"),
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
    for release in ["fio-3.33", "fio-3.32-7-g1c2e"] {
        let cell = Cell::new("measure-raw-release");
        cell.write("release", &format!("{release}\n"));
        let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
        let refusal = cell.run(Word::Point, &line).expect_err(release);
        let cause = format!("fio answers --version with {release:?} and not \"fio-3.32\"");
        assert_eq!(refusal, cause);
        assert_eq!(cell.starts(), 0);
        assert_eq!(*of(&cell.record(), "refusal"), text(&refusal));
    }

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
        let record = cell.record();
        assert_eq!(*of(&record, "word"), text("condition"));
        assert_eq!(*of(&record, "exit"), Value::Integer(0));
        assert_eq!(*of(&record, "condition.name"), text(condition));
        assert_eq!(items(of(&record, "condition.steps")).len(), 2);
        assert!(items(of(&record, "rungs")).is_empty());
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
