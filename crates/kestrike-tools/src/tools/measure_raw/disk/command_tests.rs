use super::super::drive::{descriptors, elf, now_us};
use super::*;
use crate::measure::reader::{Value, parse};
use crate::paths::tests::Scratch;
use crate::tools::measure_judge::DeviceHold;

const STAND_IN: &str = r##"#!/bin/bash
dir=$(readlink -f "$0")
dir=${dir%/*}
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
  echo "\"$1\": {\"total_ios\": $count, \"io_bytes\": $bytes, \"runtime\": $((span + ${late[number]:-0})), \"short_ios\": 0," \
    "\"drop_ios\": 0, \"lat_ns\": {\"N\": $count, \"max\": $((latency + $3 + 20)), \"bins\": {\"$((latency + $3))\": $((count - count / 2))," \
    "\"$((latency + $3 + 10))\": $((count / 2 - count / 20)), \"$((latency + $3 + 20))\": $((count / 20))}}}"
}
group() {
  [ -z "$options" ] && return
  local flight=$((held[iodepth] * held[numjobs])) reads=0 writes=0 trims=0
  declare -F paced > /dev/null && pass_s=0 && paced > "$dir/pace" && pass_s=$(<"$dir/pace")
  unit=${held[bs]:-8192} span=$((${held[runtime]:-${pass_s:-1}} * 1000))
  latency=$((unit + flight + 100 * number))
  [ -z "${held[runtime]}" ] && latency=4096
  flight=$((flight * ${gain:-1}))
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

const DRIVE_BYTES: u64 = 1 << 31;
const STAT: &str = "9 0 72 1 9 0 72 1 0 1 1 9 0 72 1 0 0\n";
pub(in crate::tools) const BOOT: &str = "0277bb5b-068b-4665-a6c7-dd39ec48f1cc\n";
pub(in crate::tools) const PRODUCT: &str = "made.large\n";
const COMMON: &str = "--cpus 0-1 --limit-s 600";
/// The limit of a sweep whose case holds nothing of the limit. Such a sweep starts fio dozens of
/// times, and well over a hundred where it runs to its end, and the limit counts each start, so
/// it stands an hour off.
const SWEEP_LIMIT_S: u64 = 3_600;

pub(in crate::tools) struct Cell {
    scratch: Scratch,
    host: Host,
}

fn number(path: &Path) -> Result<u64, String> {
    let path = fs::canonicalize(path).map_err(|error| format!("{path:?}: {error}"))?;
    let name = path.to_str().unwrap_or_default();
    let ahead = name.trim_end_matches(|last: char| last.is_ascii_digit());
    let minor = name[ahead.len()..].parse::<u32>().ok();
    minor
        .map(|minor| libc::makedev(259, minor))
        .ok_or_else(|| format!("{path:?} is no made drive"))
}

fn held_elsewhere(path: &Path) -> Result<(DeviceHold, u64), String> {
    Err(format!("{path:?} is mounted or held open exclusively"))
}

fn moved(root: &Path) -> io::Result<[u64; 2]> {
    let own = fs::read_to_string(root.join("own")).unwrap_or_default();
    let mut own = own
        .split_whitespace()
        .map(|count| count.parse().unwrap_or(0));
    Ok([own.next().unwrap_or(0), own.next().unwrap_or(0)])
}

fn twenty_seconds(_: Instant, _: Duration) -> Duration {
    Duration::from_secs(20)
}

/// The seconds of bounds that one case goes through at the most: the bounds that missed, and the
/// one that `bounded` tries next, so 10 s, 20 s, 40 s and 80 s where each misses. The guard
/// `the_cases_of_measure_raw_leave_the_standard_error_of_their_process_empty` runs every case of
/// the module once more in one child, which it stops at 300 s. The sum is a ceiling on the
/// bounds that a case names, and no promise that the child ends in time: it counts no clock, so
/// a slow start lengthens an attempt and takes none of the bounds that are left, and it counts
/// neither a row that hit nor the wait for a thread of cases.
const BOUNDS_S: u64 = 150;

thread_local! {
    /// The seconds of the bounds that missed in the case on this thread. libtest runs each case
    /// on a thread of its own.
    static MISSED_S: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `case` returns `false` when the bound expires before the event. `bounded` starts at 10 s and
/// doubles the bound behind each such attempt. It panics where the bounds that missed on the
/// case's thread and the bound that comes next pass `BOUNDS_S` together.
fn bounded(mut case: impl FnMut(u64) -> bool) {
    let mut bound = 10;
    while !case(bound) {
        let missed = MISSED_S.get() + bound;
        MISSED_S.set(missed);
        bound *= 2;
        assert!(
            missed + bound <= BOUNDS_S,
            "no bound under {bound} s held the event, and the bounds that missed come to \
             {missed} s of the {BOUNDS_S} s that a case goes through"
        );
    }
}

/// `missed` holds an attempt whose event stayed out to what a slow start alone does to it: the
/// command ran to its limit and refused with the limit's sentence, whole, alone or with the
/// words for a child that it killed there, and its record ends 1 with that sentence. A command
/// that refused ahead of its limit, for another cause or with a second cause behind the limit's
/// is no attempt to run again. `missed` returns the record, which it read ahead of the discard,
/// for what else the case holds of a missed attempt.
fn missed(cell: &Cell, limit: u64, took: Duration, refusal: &str) -> Value {
    let reached = format!("the command reached its {limit} s");
    let whole = refusal == reached || refusal == format!("{reached} and killed fio");
    assert!(
        took >= Duration::from_secs(limit) && whole,
        "{refusal:?} behind {took:?} is no limit of {limit} s that passed ahead of its event"
    );
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
    assert_eq!(*of(&record, "refusal"), text(refusal));
    record
}

/// `written` reads a file that a stand-in or a check writes at an event. An absent file is
/// `None`. Any other failure of the read fails the case, so that no unread file passes for an
/// event that stayed out.
fn written(path: &Path) -> Option<String> {
    match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("{path:?}: {error}"),
    }
}

impl Cell {
    pub(in crate::tools) fn new(label: &str) -> Cell {
        let scratch = Scratch::new(label);
        let host = Host {
            root: scratch.0.clone(),
            number,
            hold: measure_judge::admitted,
            moved,
            files: |root| {
                let stated = fs::read_to_string(root.join("nofile"));
                Ok(stated.map_or(1_024, |text| text.trim().parse().unwrap_or(0)))
            },
            program: measure_judge::kernel_form,
            read: input::file,
            overwrites: Limits {
                runs_least: 6,
                most: Duration::from_secs(5_400),
            },
            // The clock gives the command the seconds it asked of fio, warm seconds among them
            // and one at the least, and none of the time that a start took. The command's limit
            // and the end of the overwrites read the host's clock and not this one.
            clock: |_, asked| asked.max(Duration::from_secs(1)),
            now_us,
            pause: std::thread::sleep,
            file_size: || Ok(u64::MAX),
        };
        let cell = Cell { scratch, host };
        cell.write("sys/devices/virtual/dmi/id/product_name", PRODUCT);
        cell.write("proc/sys/kernel/random/boot_id", BOOT);
        cell.write("proc/self/io", "read_bytes: 0\n");
        cell.write(
            "proc/meminfo",
            "MemTotal: 9 kB\nMemAvailable:   16777216 kB\n",
        );
        cell.write("sys/devices/system/cpu/online", "0-3\n");
        cell.write("proc/sys/fs/aio-max-nr", "65536\n");
        cell.write("proc/sys/fs/aio-nr", "0\n");
        cell.write("release", "fio-3.32\n");
        cell.write("proc/self/status", "Name:\tmade\nCpus_allowed_list:\t0-3\n");
        cell.write("proc/self/exe", "the tools");
        crate::stand_in::executable(&cell.at("fio"), STAND_IN);
        for minor in 0..2 {
            cell.made(minor);
        }
        cell
    }

    fn made(&self, minor: u32) {
        let drive = File::create_new(self.at(&format!("drive{minor}"))).expect("a drive");
        drive.set_len(DRIVE_BYTES).expect("the drive's length");
        self.fact(minor, "device/serial", &format!("SERIAL{minor}   \n"));
        self.fact(minor, "nsid", "1\n");
        self.fact(minor, &format!("device/nvme{minor}n1/nsid"), "1\n");
        self.write(
            &format!("sys/class/nvme/nvme{minor}/serial"),
            &format!("SERIAL{minor}\n"),
        );
        self.fact(minor, "queue/write_cache", "write through\n");
        self.fact(minor, "queue/discard_max_bytes", "4096\n");
        self.fact(minor, "stat", STAT);
        self.fact(minor, "inflight", "       0        0\n");
        self.fact(minor, "queue/iostats", "1\n");
        self.fact(minor, "device/sqsize", "1\n");
        self.fact(minor, "queue/max_sectors_kb", "128\n");
        for cpu in 0..4 {
            self.fact(minor, &format!("mq/{}/cpu{cpu}", cpu % 2), "");
        }
        self.fact(minor, "mq/0/cpu_list", "\n");
        self.fact(minor, "queue/logical_block_size", "512\n");
        self.fact(minor, "queue/zoned", "none\n");
        self.fact(minor, "ro", "0\n");
    }

    pub(in crate::tools) fn at(&self, name: &str) -> std::path::PathBuf {
        self.scratch.0.join(name)
    }

    pub(in crate::tools) fn write(&self, name: &str, text: &str) {
        let path = self.at(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory");
        fs::write(path, text).expect("the file");
    }

    fn fact(&self, minor: u32, name: &str, text: &str) {
        self.write(&format!("sys/dev/block/259:{minor}/{name}"), text);
    }

    fn mapped(&self, queues: [u32; 8]) {
        let map = self.at("sys/dev/block/259:0/mq");
        fs::remove_dir_all(map).expect("the first map");
        self.write("sys/devices/system/cpu/online", "0-7\n");
        for (cpu, queue) in queues.into_iter().enumerate() {
            self.fact(0, &format!("mq/{queue}/cpu{cpu}"), "");
        }
    }

    fn drive(&self, minor: u32) -> String {
        format!(
            "--drive {}=SERIAL{minor}",
            self.at(&format!("drive{minor}")).display()
        )
    }

    pub(in crate::tools) fn timed(
        &mut self,
        now_us: fn() -> Result<u64, String>,
        pause: fn(Duration),
    ) {
        (self.host.now_us, self.host.pause) = (now_us, pause);
        self.host.clock = |_, asked| match asked.is_zero() {
            true => Duration::from_secs(60),
            false => asked,
        };
    }

    pub(in crate::tools) fn worded(&self, args: &[OsString]) -> Result<(), String> {
        let word = Word::ALL.into_iter().find(|word| args[0] == word.name());
        let word = word.expect("a word of the tool");
        done(
            &self.host,
            word,
            &asked::read(word, &args[1..])?,
            Instant::now(),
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
        written(&self.at("starts")).map_or(0, |text| text.lines().count())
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
    let cases: [(Edit, &str); 33] = [
        (
            |cell| {
                cell.fact(0, "device/serial", "OTHER\n");
                cell.write("sys/class/nvme/nvme0/serial", "OTHER\n");
            },
            "the drive of serial \"OTHER\"",
        ),
        (
            |cell| {
                cell.fact(0, "device/serial", "SERIAL0\t   \n");
                cell.write("sys/class/nvme/nvme0/serial", "SERIAL0\t   \n");
            },
            "the drive of serial \"SERIAL0\\t\", and --drive names \"SERIAL0\"",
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
        (|cell| cell.fact(0, "mq/01/cpu9", ""), "is no queue"),
        (
            |cell| fs::remove_file(cell.at("sys/dev/block/259:0/mq/1/cpu1")).expect("a queue"),
            "has no queue for one of [1]",
        ),
        (
            |cell| cell.fact(1, "mq/1/cpu0", ""),
            "gives processor 0 its queues 0 and 1",
        ),
        (
            |cell| fs::remove_dir_all(cell.at("sys/dev/block/259:0/mq")).expect("the queues"),
            "its queues do not read",
        ),
        (
            |cell| cell.write("proc/sys/fs/aio-nr", "65533\n"),
            "takes 4 events of the kernel's asynchronous I/O, and 3 are left",
        ),
        (
            |cell| cell.write("proc/meminfo", "MemAvailable: 31 kB\n"),
            "take 16384 bytes at depth 2 on 1 queues of each drive, above 15872,",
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
        (
            |cell| cell.write("proc/sys/fs/aio-max-nr", "3\n"),
            "takes 4 events of the kernel's asynchronous I/O, and 3 are left",
        ),
        (
            |cell| cell.write("proc/sys/fs/aio-nr", "many\n"),
            "the kernel's aio-nr reads \"many\", which is no count",
        ),
        (
            |cell| fs::remove_file(cell.at("proc/sys/fs/aio-max-nr")).expect("the bound"),
            "aio-max-nr\" does not read",
        ),
        (
            |cell| cell.fact(0, "queue/zoned", "host-managed\n"),
            "its queue/zoned reads \"host-managed\" and not \"none\"",
        ),
        (
            |cell| cell.fact(0, "inflight", "18446744073709551615 1\n"),
            "has 18446744073709551615 requests in flight",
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
        ("0,2-4", "0,1", "names 1, which is not online"),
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
    let part = (2_u64 << 20).to_string();
    assert_eq!(given(runs[2], "--offset_increment="), [&*part, &*part]);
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
            "rungs.1.parts.0.depth_levels.1",
            Value::Decimal("60.500000".to_owned()),
        ),
    ];
    for (path, value) in stated {
        assert_eq!(*of(&record, path), value, "{path}");
    }
    assert_eq!(items(of(&record, "rungs")).len(), 2);
}

#[test]
fn fio_starts_and_reads_each_drive_through_a_name_of_its_own_descriptors() {
    let cell = Cell::new("measure-raw-name");
    for minor in 0..2 {
        let drive = OpenOptions::new()
            .write(true)
            .open(cell.at(&format!("drive{minor}")));
        let mark = format!("the made drive {minor}\n");
        drive
            .expect("the drive")
            .write_all(mark.as_bytes())
            .expect("its mark");
    }
    let read = "echo \"$0\" >> \"$dir/names\"
for word in \"$@\"; do
  [[ $word = --filename=* ]] || continue
  echo \"${word#*=}\" >> \"$dir/names\"
  head -n 1 \"${word#*=}\" >> \"$dir/marks\"
  held=0
  for own in /proc/$$/fd/*; do
    [ \"$own\" -ef \"${word#*=}\" ] && held=$((held + 1))
  done
  echo \"$held\" >> \"$dir/held\"
done
";
    cell.write("behavior", read);
    let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
    cell.run(Word::Point, &line).expect("the point is taken");
    assert_eq!(kept(&cell, "marks"), "the made drive 0\nthe made drive 1\n");
    let held = kept(&cell, "held");
    assert_eq!(held, "3\n3\n", "each drive's pin, claim and lock");
    let names = kept(&cell, "names");
    let numbers = names
        .lines()
        .map(|name| name.strip_prefix("/proc/self/fd/")?.parse::<u32>().ok());
    let numbers: Vec<Option<u32>> = numbers.collect();
    assert!(
        matches!(numbers[..], [Some(fio), Some(first), Some(second)]
            if fio != first && fio != second && first != second),
        "{names}"
    );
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
            "truncate -s 3G \"$dir/drive0\"".to_owned(),
            "of 3221225472 now",
        ),
        (
            "echo 'fio: bs_unaligned may not work with raw io' >&2
echo 'no engine' >&2; exit 3"
                .to_owned(),
            "fio ended with exit status: 3: no engine",
        ),
        ("error=5".to_owned(), "it ended with error 5"),
        (
            "printf 'Cpus_allowed_list:\\t0-2\\n' > \"$dir/proc/self/status\"".to_owned(),
            "those that the command may run on changed during the command",
        ),
        (
            "echo 0-4 > \"$dir/sys/devices/system/cpu/online\"".to_owned(),
            "the processors online or those",
        ),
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
            "4194303 discarded sectors of the 4194304",
            1,
            &[],
        ),
        (
            "[ \"$count\" = 1 ] && lost=1",
            |_| {},
            "4194305 sectors discarded of 4194304",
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
            "counts 4194305 sectors written, and fio's own are 4194304",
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
            "counts 4194296 discarded sectors",
        ),
        (
            "[ \"$count\" = 3 ] && { foreign 0 2 -8; foreign 1 2 8; }",
            "counts 159992 sectors read on",
        ),
        (
            "[ \"$count\" = 2 ] && { foreign 0 6 -8; foreign 1 6 8; }",
            "counts 4194296 sectors written on",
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
fn names_that_move_behind_the_admission_lead_to_the_marked_drive_and_the_checked_fio_alone() {
    for condition in ["", " --condition fresh"] {
        let cell = Cell::new("measure-raw-moved");
        let alias = cell.at("alias");
        std::os::unix::fs::symlink(cell.at("drive0"), &alias).expect("the alias");
        let moved = "ln -sfn \"$dir/drive1\" \"$dir/alias\"\n";
        cell.write("behavior", &format!("{moved}{NOTED}"));
        let line = format!(
            "--drive {}=SERIAL0 {COMMON} {POINT}{condition}",
            alias.display()
        );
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
    let cell = Cell::new("measure-raw-replaced");
    let swap = "mv \"$dir/fio\" \"$dir/checked\"\nprintf '#!/bin/sh\\ntouch %s/other\\n' \"$dir\" > \"$dir/fio\"
chmod 755 \"$dir/fio\"\n";
    cell.write("behavior", &format!("[ \"$count\" = 1 ] && {{ {swap}}}\n"));
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    cell.run(Word::Point, &line)
        .expect("the checked fio runs on");
    assert_eq!(cell.starts(), 3);
    assert!(!cell.at("other").exists());
}

const LEFT: &str = r#"#!/bin/bash
held=0
for name in /proc/$$/fd/*; do
  [ "$(readlink "$name")" = "$1" ] && held=$((held + 1))
done
echo "$held" > "$2.part"
mv "$2.part" "$2"
read -r _
exit 0
"#;

#[test]
fn a_child_that_outlives_the_command_keeps_the_drive_held_to_its_own_end() {
    let cell = Cell::new("measure-raw-left-child");
    let path = fs::canonicalize(cell.at("drive0")).expect("the drive");
    let named = path.to_str().expect("a path of UTF-8");
    let within = |millis: u64| Instant::now() + Duration::from_millis(millis);
    let end = |millis: u64| (within(millis), "the command's limit");
    let take = |millis: u64| Drive::marked(&cell.host, named, "SERIAL0", end(millis));
    let own = take(60_000).expect("the command's take");
    crate::stand_in::executable(&cell.at("left"), LEFT);
    let mut left = std::process::Command::new(cell.at("left"));
    left.args([&path, &cell.at("held")]).stdin(Stdio::piped());
    Drive::handed(std::slice::from_ref(&own), &mut left);
    let mut left = left.spawn().expect("the child");
    let ready = within(60_000);
    while !cell.at("held").exists() {
        assert!(Instant::now() < ready, "the child counts its descriptors");
        std::thread::sleep(Duration::from_millis(10));
    }
    let held = fs::read_to_string(cell.at("held")).expect("the count");
    assert_eq!(held, "3\n", "the pin, the claim and the lock");
    drop(own);
    let refusal = take(300).map(drop).expect_err("the child holds the lock");
    assert!(
        refusal.contains("stays locked by another program"),
        "{refusal}"
    );
    drop(left.stdin.take());
    assert!(left.wait().expect("the child's end").success());
    take(60_000)
        .map(drop)
        .expect("a take behind the child's end");
}

#[test]
fn a_drive_that_the_command_holds_by_a_further_descriptor_is_refused() {
    let cell = Cell::new("measure-raw-further");
    let fourth = File::open(cell.at("drive0")).expect("a fourth descriptor");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = cell.run(Word::Point, &line).expect_err("four descriptors");
    let named = "4 descriptors of the command name the drive, and it holds 3";
    assert!(refusal.contains(named), "{refusal}");
    assert!(cell.starts() == 0 && !cell.at("record").exists());
    drop(fourth);
    cell.run(Word::Point, &line).expect("three descriptors");
}

#[test]
fn a_descriptor_whose_lookup_fails_refuses_the_drive_and_one_that_is_gone_does_not() {
    let cell = Cell::new("measure-raw-lookup");
    let open = || File::open(cell.at("drive0")).expect("the drive");
    let (pin, lock) = (open(), open());
    let failed = descriptors("drive0", (&pin, &lock), |_| Err(io::Error::other("unread")));
    assert_eq!(
        failed.expect_err("a failed lookup"),
        "\"drive0\": its descriptors do not read: unread"
    );
    let first_gone = |name: &Path| match name.ends_with("0") {
        true => Err(io::ErrorKind::NotFound.into()),
        false => fs::metadata(name),
    };
    assert_eq!(
        descriptors("drive0", (&pin, &lock), first_gone).expect_err("no claim"),
        "\"drive0\": 2 descriptors of the command name the drive, and it holds 3"
    );
    let claim = open();
    let held = descriptors("drive0", (&pin, &lock), first_gone);
    let numbers = [&pin, &lock, &claim].map(AsRawFd::as_raw_fd);
    assert_eq!(
        held.expect("the claim behind the entry that is gone"),
        numbers
    );
}

#[test]
fn a_drive_that_another_program_locks_ends_the_wait_at_the_command_s_limit() {
    let cell = Cell::new("measure-raw-locked");
    let other = File::open(cell.at("drive0")).expect("the drive");
    other.lock().expect("the other program's lock");
    let begun = Instant::now();
    let line = format!("{} --cpus 0 --limit-s 11 {POINT}", cell.drive(0));
    let refusal = cell.run(Word::Point, &line).expect_err("a locked drive");
    assert!(
        refusal.contains("locked by another program: the command's limit"),
        "{refusal}"
    );
    let took = begun.elapsed();
    let within = Duration::from_secs(11)..Duration::from_secs(40);
    assert!(within.contains(&took), "the limit ends the wait: {took:?}");
    assert!(cell.starts() == 0 && !cell.at("record").exists());
}

#[test]
fn a_lock_that_another_program_releases_is_waited_for() {
    let cell = Cell::new("measure-raw-released");
    let other = File::open(cell.at("drive0")).expect("the drive");
    other.lock().expect("the other program's lock");
    let held = Duration::from_secs(2);
    let begun = Instant::now();
    let holder = std::thread::spawn(move || {
        std::thread::sleep(held);
        drop(other);
    });
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    cell.run(Word::Point, &line)
        .expect("the drive is taken behind the release");
    assert!(begun.elapsed() >= held, "the command waited for the lock");
    holder.join().expect("the holder ends");
    assert_eq!(cell.starts(), 1);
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

/// The schedule of `bounded`, under a closure that misses by script and waits for nothing: a
/// case that misses three times is handed 10 s, 20 s, 40 s and 80 s.
#[test]
fn a_case_that_misses_three_times_is_handed_10_20_40_and_80_s() {
    let mut handed = Vec::new();
    bounded(|bound| {
        handed.push(bound);
        bound == 80
    });
    assert_eq!(handed, [10, 20, 40, 80]);
}

/// A case whose every bound misses is ended where the 150 s of bounds are gone: it is not
/// handed 160 s, and it does not return as if a bound had held its event.
#[test]
#[should_panic(
    expected = "no bound under 160 s held the event, and the bounds that missed come to 150 s of \
                the 150 s that a case goes through"
)]
fn a_case_whose_every_bound_misses_fails_behind_150_s_of_bounds() {
    bounded(|bound| {
        assert!(bound <= 80, "a bound of {bound} s");
        false
    });
}

/// `found` runs `command` beside a thread that looks for `mark` every 5 ms until the command
/// has returned or unwound, and once more behind that, and returns what the command returned
/// and the instant at which that thread found the mark. The thread reads the clock behind the
/// look that found the mark, so a mark found ahead of an instant was made ahead of it, on the
/// clock of the `Instant` from which the command counts its limit. A guard tells the thread
/// that the command is over where it is dropped, so a command that panics ends the look as one
/// that returns does, and the panic goes on to the case. The look behind the command's end
/// finds a mark that was made ahead of that end and behind the look before it.
fn found<T>(mark: impl Fn() -> bool + Sync, command: impl FnOnce() -> T) -> (T, Option<Instant>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Over<'flag>(&'flag AtomicBool);
    impl Drop for Over<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let look = scope.spawn(|| {
            loop {
                if mark() {
                    return Some(Instant::now());
                }
                if over.load(Ordering::SeqCst) {
                    return mark().then(Instant::now);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let ran = {
            let _over = Over(&over);
            command()
        };
        (ran, look.join().expect("the look for the mark"))
    })
}

/// A command that panics ahead of the mark ends the look that `found` runs beside it: the
/// panic comes back to the case, which fails by it. The case runs that body in a process of
/// the test program of its own, which the crate's bounded rerun ends at its limit, so a look
/// with no end fails this case and does not hold the test program.
#[test]
fn a_command_that_panics_ahead_of_the_mark_ends_the_look_and_fails_its_case() {
    const UNWOUND: &str = "KESTRIKE_TEST_MEASURE_RAW_UNWOUND";
    let name = "a_command_that_panics_ahead_of_the_mark_ends_the_look_and_fails_its_case";
    if crate::restart::started_again(UNWOUND).is_some() {
        found(|| false, || panic!("the command panics ahead of the mark"));
        return;
    }
    let launcher = std::process::Command::new(std::env::current_exe().expect("this program"));
    let (stdout, _, report) = crate::restart::rerun_failed(launcher, module_path!(), name, UNWOUND);
    assert!(
        stdout.contains("the command panics ahead of the mark"),
        "the child's case fails by the command's panic:\n{report}"
    );
}

/// `seen` is `found` with the mark held against `end`: whether the mark was found ahead of it.
fn seen<T>(mark: impl Fn() -> bool + Sync, end: Instant, command: impl FnOnce() -> T) -> (T, bool) {
    let (ran, at) = found(mark, command);
    (ran, at.is_some_and(|at| at < end))
}

/// `Reaped` ends and reaps, where it is dropped, each child that the calling thread has left:
/// behind the case's last line, behind an attempt that `bounded` runs again, and behind an
/// assertion that fails. A case arms it ahead of a command that may leave a child, or of a
/// child it starts itself. The kernel says which processes are children of this thread, so no
/// file that a child writes is read: each process of `/proc` is asked for through `waitid`
/// with `__WNOTHREAD`, which answers for a child of the calling thread alone. A child that
/// leads a process group takes its group with it.
struct Reaped;

impl Drop for Reaped {
    fn drop(&mut self) {
        use crate::process::{Held, answered};
        let ids = fs::read_dir("/proc").into_iter().flatten().flatten();
        let ids = ids.filter_map(|entry| entry.file_name().to_str()?.parse::<libc::pid_t>().ok());
        for id in ids.filter(|id| *id > 1) {
            let own = answered(
                libc::P_PID,
                id.cast_unsigned(),
                libc::WNOHANG | libc::__WNOTHREAD,
            );
            if matches!(own, Ok(Held::Running | Held::Ended(_))) {
                let mut status = 0;
                // SAFETY: `waitid` answered for `id` as a child of this thread that nobody has
                // reaped, so `id` and the group `-id` name that child and no other process until
                // the `waitpid` below reaps it. `status` is writable storage for the `c_int`
                // that `waitpid` writes.
                unsafe {
                    libc::kill(-id, libc::SIGKILL);
                    libc::kill(id, libc::SIGKILL);
                    libc::waitpid(id, &mut status, libc::__WNOTHREAD);
                }
            }
        }
    }
}

/// `Reaped` leaves the thread no child behind an unwind: neither a child that runs in a group
/// of its own nor one that ended and stands unreaped.
#[test]
fn a_thread_s_children_are_ended_and_reaped_behind_an_unwind() {
    use crate::chaos_harness::tests::{childless, wait_gone};
    use std::os::unix::process::CommandExt;
    let unwound = std::panic::catch_unwind(|| {
        let _reaped = Reaped;
        let mut left = Vec::new();
        let mut led = std::process::Command::new("sleep");
        left.push(led.arg("600").process_group(0).spawn().expect("a child"));
        let mut ended = std::process::Command::new("true");
        left.push(ended.spawn().expect("a second child"));
        assert!(
            wait_gone(&left[1].id().to_string()),
            "the second child ends"
        );
        assert!(!childless(), "two children stand");
        std::panic::resume_unwind(Box::new(left[0].id()));
    });
    let led = unwound.expect_err("the unwind");
    let led = led.downcast_ref::<u32>().expect("the child's id");
    assert!(childless(), "no child is left behind the unwind");
    assert!(wait_gone(&led.to_string()), "the child that ran is gone");
}

/// The wait by which the limit's case asks whether its thread has a child left: it answers for
/// no child, for a child that runs and for one that ended and was not reaped.
#[test]
fn the_wait_for_no_child_tells_a_running_child_and_an_ended_one_that_nobody_reaped() {
    use crate::chaos_harness::tests::{childless, wait_gone};
    assert!(childless(), "a thread that started no child");
    let _reaped = Reaped;
    let mut child = std::process::Command::new("sleep");
    let mut child = child.arg("600").spawn().expect("a child");
    assert!(!childless(), "a child that runs");
    child.kill().expect("the child is ended");
    assert!(wait_gone(&child.id().to_string()), "the child ends");
    assert!(!childless(), "a child that ended and that nobody reaped");
    child.wait().expect("the child is reaped");
    assert!(childless(), "a child that was reaped");
}

/// The process id in `fio.pid`, where the stand-in wrote it whole, with its line's end.
fn started(cell: &Cell) -> Option<u32> {
    written(&cell.at("fio.pid"))?
        .strip_suffix('\n')?
        .parse()
        .ok()
}

thread_local! {
    /// The instant from which the command of the case on this thread counts its limit.
    static BEGUN: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// The microseconds since `BEGUN`, as the clock of a case whose point names a start instant: the
/// instant and the limit's end then count from one reading of the host's clock.
fn us_since_begun() -> Result<u64, String> {
    let begun = BEGUN.get().ok_or("the case set no instant to count from")?;
    Ok(begun.elapsed().as_micros() as u64)
}

#[test]
fn the_command_s_limit_ends_fio_and_leaves_no_process() {
    bounded(|bound| {
        // Every attempt is the default point, whose own bound is 42 s from behind its start,
        // under a limit of `bound + 1` s: a second more on the first than the tool gives
        // `fio --version`. The room that the start of the point's fio has ahead of the limit's
        // end rises with the attempts: 11 s, 21 s, then 31 s. Up to 21 s that is the whole
        // limit, and the line names no start instant, so the load starts as soon as the
        // command comes to it. At 41 s and 81 s `--start-at-us` holds the load back to 31 s
        // ahead of the limit's end, counted from `begun` as the limit is. The limit's end
        // stands ahead of the own bound on every attempt, and the command's return is held to
        // the seconds that end 2 s ahead of that bound: 29 s, 19 s, then 9 s.
        let limit = bound + 1;
        let room = limit.min(31);
        let mut cell = Cell::new("measure-raw-limit");
        cell.host.now_us = us_since_begun;
        cell.write("behavior", "exec sleep 600\n");
        let held = match limit - room {
            0 => String::new(),
            ahead => format!(" --start-at-us {}", ahead * 1_000_000),
        };
        let line = format!("{} --cpus 0 --limit-s {limit} {POINT}{held}", cell.drive(0));
        let begun = Instant::now();
        BEGUN.set(Some(begun));
        let end = begun + Duration::from_secs(limit);
        // The event is a process descriptor that a look opened on the process id that fio's
        // stand-in wrote, ahead of the limit's end on the clock of `begun`. An id that a look
        // read whole and could not open, since its process had ended and been reaped, is no
        // event, and the look goes on. The times of the file stand on another clock and are not
        // read. The descriptor names the process that holds the id at that open, whichever
        // thread started it, whether or not it is a child of this program, and whatever the id
        // names later. The command's time and what it left are taken on the command's thread as
        // it returns, ahead of the join with the thread that looks. The descriptor is asked two
        // things. The first is whether the process it names still stands, by a signal 0 through
        // it, which sends nothing: the kernel refuses that with `ESRCH` only once the process
        // has ended and its parent, this program or another, has reaped it, so a process that
        // runs on and one that ended and stands unreaped under another parent both fail the
        // attempt. The second is whether it is a child that a thread of this program has yet
        // to reap. The wait for the thread's children asks the second of each child of this
        // thread, so a child that the command left behind fails the attempt that left it,
        // whether or not it had come as far as the line that writes `fio.pid`. The look goes
        // on until it holds a descriptor or the command has ended, and behind the command's end
        // it reads `fio.pid` once more where it holds none: it pins the process that holds the
        // id then, and pins nothing where that process has been reaped.
        let pinned = std::sync::OnceLock::new();
        let seen_running = || {
            // A process id that names no process any more is one that ended and was reaped
            // ahead of the look, which pins nothing. Any other failure to open the descriptor
            // fails the case.
            let pin = |id| match crate::process::pidfd(id) {
                Ok(fio) => pinned.set(fio).is_ok(),
                Err(gone) if gone.raw_os_error() == Some(libc::ESRCH) => false,
                Err(unopened) => panic!("the descriptor of fio's process {id}: {unopened}"),
            };
            pinned.get().is_some() || started(&cell).is_some_and(pin)
        };
        let asked = |fio: &std::os::fd::OwnedFd| {
            use std::os::fd::AsRawFd;
            let fio = fio.as_raw_fd();
            // SAFETY: `pidfd_send_signal` takes the descriptor, the signal 0 and the flag word
            // by value and a zero word in the place of its `siginfo_t` pointer, which it reads
            // as absent. The descriptor stays open across the call. The arguments are six long
            // words for musl's `syscall`; the kernel's `pidfd_send_signal` reads the first
            // four.
            let probed = unsafe {
                let (fio, zero) = (libc::c_long::from(fio), libc::c_long::from(0_i32));
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    fio,
                    zero,
                    zero,
                    zero,
                    zero,
                    zero,
                )
            };
            let refused = (probed != 0).then(std::io::Error::last_os_error);
            let refused = refused.and_then(|refused| refused.raw_os_error());
            let unreaped =
                crate::process::answered(libc::P_PIDFD, fio.cast_unsigned(), libc::WNOHANG);
            (refused, unreaped)
        };
        let ((ran, took, childless, fio), running) = seen(seen_running, end, || {
            let ran = cell.run_from(Word::Point, &line, begun);
            let took = begun.elapsed();
            let fio = pinned.get().map(asked);
            (ran, took, crate::chaos_harness::tests::childless(), fio)
        });
        let refusal = ran.expect_err("a run past the limit");
        assert!(childless, "the command reaps each child it started");
        // A fio that the look pinned only behind the command's return is asked now, ahead of
        // any discard.
        let fio = fio.or_else(|| pinned.get().map(asked));
        let gone = Some((Some(libc::ESRCH), crate::process::Held::Gone));
        let stands = fio.map(|(refused, unreaped)| (refused, unreaped.expect("the wait")));
        assert!(
            stands.is_none() || stands == gone,
            "the fio that was seen running has ended and is reaped, by this program or by \
             another parent: {stands:?}"
        );
        if !running {
            // A point whose fio was not seen running ahead of the limit left no rung.
            let record = missed(&cell, limit, took, &refusal);
            assert!(items(of(&record, "rungs")).is_empty());
            return false;
        }
        let within = Duration::from_secs(limit)..Duration::from_secs(limit + 40 - room);
        assert!(within.contains(&took), "{took:?}");
        assert_eq!(
            refusal,
            format!("the command reached its {limit} s and killed fio")
        );
        assert_eq!(*of(&cell.record(), "refusal"), text(&refusal));
        true
    });
}

thread_local! {
    /// The end of the limit of the case on this thread, on the clock that its command counts
    /// from.
    static LIMIT_END: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    /// The instant at which the clock of the case on this thread was last asked for a run of
    /// no seconds, which a pass over the drive is.
    static PASSED: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    /// The instant at which that clock was last asked for a run of seconds.
    static TIMED: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// The clock of `Cell::new`, which also notes the instant at which it is asked: in `PASSED` for
/// a run of no seconds and in `TIMED` for a run of seconds. The command asks the clock behind
/// each run of fio, as soon as it has that run's output, so a noted instant stands behind the
/// run's end and ahead of every check of what the run left.
fn clock_that_notes_each_run(_: Instant, asked: Duration) -> Duration {
    let noted = if asked.is_zero() { &PASSED } else { &TIMED };
    noted.set(Some(Instant::now()));
    asked.max(Duration::from_secs(1))
}

/// The stand-in leaves the mark `late` while the point's fio runs, and the command asks for a
/// drive's number once it has read that fio's end and its counters. The check that finds the
/// mark waits for `LIMIT_END` and takes the mark away, so the command goes on behind its
/// limit's end.
fn number_that_outlasts_the_limit(path: &Path) -> Result<u64, String> {
    let root = fs::canonicalize(path).map_err(|error| error.to_string())?;
    let late = root.parent().expect("the cell").join("late");
    if written(&late).is_some() {
        let end = LIMIT_END.get().expect("the end of the case's limit");
        std::thread::sleep(end.saturating_duration_since(Instant::now()));
        fs::remove_file(&late).expect("the mark goes");
    }
    number(path)
}

#[test]
fn a_point_that_finished_ahead_of_the_limit_stands_in_a_record_that_ends_1() {
    bounded(|bound| {
        // The fixture's clock gives the point's fio 12 s, and each limit stands above them.
        let limit = bound + 5;
        let mut cell = Cell::new("measure-raw-finished");
        cell.write("behavior", "touch \"$dir/late\"\n");
        cell.host.number = number_that_outlasts_the_limit;
        cell.host.clock = clock_that_notes_each_run;
        TIMED.set(None);
        let line = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let begun = Instant::now();
        let end = begun + Duration::from_secs(limit);
        LIMIT_END.set(Some(end));
        let ran = cell.run_from(Word::Point, &line, begun);
        let took = begun.elapsed();
        let refusal = ran.expect_err("the limit passed behind the point");
        // The event is the clock's note for the point's run, ahead of the limit's end: the
        // command had that fio's output by then, so the point finished ahead of the limit,
        // whenever the check of the drive's number ran behind it. An attempt with that note
        // is taken and held to its rung.
        let finished = TIMED.get();
        if !finished.is_some_and(|finished| finished < end) {
            // A discarded attempt is held to its record as well: a point whose fio the command
            // read to its end, behind the limit's end, left its one start and its rung, and a
            // point whose fio it did not read left no rung.
            let record = missed(&cell, limit, took, &refusal);
            let rungs = items(of(&record, "rungs"));
            assert_eq!(rungs.len(), usize::from(finished.is_some()));
            if let [rung] = rungs {
                assert_eq!(cell.starts(), 1);
                assert_eq!(*of(rung, "requests_per_s"), Value::Integer(2_000));
            }
            return false;
        }
        assert_eq!(refusal, format!("the command reached its {limit} s"));
        assert_eq!(cell.starts(), 1);
        let record = cell.record();
        assert_eq!(*of(&record, "exit"), Value::Integer(1));
        assert_eq!(*of(&record, "refusal"), text(&refusal));
        assert_eq!(items(of(&record, "rungs")).len(), 1);
        assert_eq!(
            *of(&record, "rungs.0.requests_per_s"),
            Value::Integer(2_000)
        );
        true
    });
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
    let (drive, span, block) = ("2147483648", "2097152", "131072");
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

fn sized(cell: &Cell, objects: [u64; 4], volume_gib: u64) -> String {
    let kept = fs::read_to_string(workload()).expect("the workload");
    let [first, second, third, last] = objects;
    let large = objects.into_iter().max().unwrap_or(0);
    let edits = [
        (
            "   8192,\n   15743,\n   241011,\n   8076\n",
            format!("   {first},\n   {second},\n   {third},\n   {last}\n"),
        ),
        (
            "\"large_object_bytes\": 241011",
            format!("\"large_object_bytes\": {large}"),
        ),
        (
            "\"volume_gib\": 64",
            format!("\"volume_gib\": {volume_gib}"),
        ),
    ];
    let text = edits.iter().fold(kept, |text, (from, to)| {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text.replace(from, to)
    });
    cell.write("sized.json", &text);
    cell.at("sized.json").display().to_string()
}

/// Rounding each `EVEN` entry up to a 4 KiB boundary gives two 8,192-byte requests and two
/// 16,384-byte requests.
const EVEN: [u64; 4] = [8192, 15_743, 16_000, 8076];

#[test]
fn a_sweep_climbs_every_load_and_size_to_its_plateau_in_the_condition_it_made() {
    let cell = Cell::new("measure-raw-sweep");
    cell.write(
        "behavior",
        "echo \"$2\" >> \"$dir/order\"\necho \"$*\" >> \"$dir/words\"\n",
    );
    let (drive, workload) = (cell.drive(0), workload());
    let line = format!(
        "{drive} --condition fresh --workload {workload} --cpus 0-1 --limit-s {SWEEP_LIMIT_S}"
    );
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
    assert_eq!(*payload(sizes.len() - 1), Value::Integer(32_599_642));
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
    let words = kept(&cell, "words");
    let sized: Vec<String> = words
        .lines()
        .filter(|run| run.contains("--ramp_time="))
        .flat_map(|run| [given(run, "--bs="), given(run, "--bssplit=")].concat())
        .collect();
    let blocks = (12..=20).map(|power| (1 << power).to_string());
    let blocks: Vec<_> = blocks
        .chain(["8192/50:16384/25:241664/25".to_owned()])
        .collect();
    let given = [&blocks[..]; 3].concat();
    let given = given.iter().flat_map(|block| vec![block; walked.len()]);
    assert!(sized.iter().eq(given), "{sized:?}");
    let drawn = words.lines().filter(|run| run.contains("--bssplit="));
    let whole = drawn.filter(|run| run.contains("--bs_unaligned=1"));
    assert_eq!(whole.count(), loads.len() * walked.len());
    assert_eq!(*of(&record, "split.shares.2.0"), Value::Integer(241_664));
    assert_eq!(*of(&record, "split.shares.2.1"), Value::Integer(25));
    let digest = sha256::hex(&fs::read(&workload).expect("the workload"));
    assert_eq!(*of(&record, "split.workload_sha256"), text(&digest));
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
    let served = "[[ \"$*\" == *--numjobs=[48]\\ * ]] && cap=8";
    for map in [[0, 2, 1, 3, 4, 5, 6, 7], [1, 3, 0, 2, 4, 5, 6, 7]] {
        let cell = Cell::new("measure-raw-halves");
        cell.write("proc/self/status", "Cpus_allowed_list:\t0-7\n");
        cell.mapped(map);
        cell.fact(0, "device/sqsize", "3\n");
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
        let counts = [
            ("ceiling.requests_per_s", 8_000),
            ("held_rung", 8),
            ("least_in_flight", 16),
            ("rungs.4.queues", 2),
            ("rungs.4.requests_per_s", 4_000),
            ("rungs.4.device_in_flight", 3 + 3),
            ("rungs.5.queues", 4),
            ("rungs.5.asked_in_flight", 16),
            ("rungs.5.device_in_flight", 4 * 3),
            ("rungs.5.device_commands", 4 * 3),
        ];
        for (member, count) in counts {
            assert_eq!(*of(climb, member), Value::Integer(count), "{member}");
        }
        let drive = of(&record, "drives.0");
        assert_eq!(*of(drive, "queue_entries"), Value::Integer(4));
        assert_eq!(*of(drive, "command_bytes"), Value::Integer(131_072));
        let pair = [1, u64::from(map[1])].map(Value::Integer);
        assert_eq!(items(of(drive, "processor_queues.1")), pair);
    }
}

#[test]
fn an_unsettled_climb_names_what_ran_out_and_the_sweep_goes_on_to_exit_1() {
    let cell = Cell::new("measure-raw-unsettled");
    let line = format!(
        "{} --condition fresh --cpus 0 --limit-s {SWEEP_LIMIT_S}",
        cell.drive(0)
    );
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
fn a_climb_s_ceiling_and_least_in_flight_are_what_the_drive_holds_behind_its_burst() {
    let cases = [
        ("gain=2 cap=8", 7, [8, 4, 4], 10),
        ("cap=8", 8, [9, 5, 4], 11),
    ];
    for (burst, last, [held, best, least], count) in cases {
        let cell = Cell::new("measure-raw-burst");
        cell.write(
            "behavior",
            &format!(
                "[ \"$count\" -le {last} ] && {burst}\n[ \"$count\" -gt {} ] && error=5\n",
                count + 2
            ),
        );
        let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
        cell.run(Word::Sweep, &line)
            .expect_err("the first climb's end");
        let record = cell.record();
        let climb = of(&record, "climbs.0");
        assert_eq!(*of(climb, "bound"), text("drive"), "{burst}");
        assert_eq!(items(of(climb, "rungs")).len(), count, "{burst}");
        let stated = [
            ("ceiling.requests_per_s", 4_000),
            ("held_rung", held),
            ("best_rung", best),
            ("least_in_flight", least),
        ];
        for (member, value) in stated {
            assert_eq!(
                *of(climb, member),
                Value::Integer(value),
                "{burst}: {member}"
            );
        }
        let best = of(climb, &format!("rungs.{best}.requests_per_s"));
        assert_eq!(*best, Value::Integer(8_000), "{burst}");
    }
}

#[test]
fn leaner_rungs_run_again_the_fewest_in_flight_first_until_one_holds() {
    let burst = "gain=8 cap=$((count + 2)); [ \"$count\" -ge 6 ] && gain=1 cap=4";
    let rows: [(u32, &str, u64, &[u64]); 4] = [
        (10, "gain=1", 4, &[1, 2]),
        (10, "gain=2", 2, &[1, 2]),
        (9, "gain=4", 1, &[1]),
        (10, "gain=8 cap=8", 4, &[1, 2]),
    ];
    for (at, read, least, again) in rows {
        let cell = Cell::new("measure-raw-leaner");
        let ends = "[ \"$count\" -gt 11 ] && error=5";
        let behavior = format!("{burst}\n[ \"$count\" = {at} ] && {read}\n{ends}\n");
        cell.write("behavior", &behavior);
        let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
        cell.run(Word::Sweep, &line)
            .expect_err("the first climb's end");
        let record = cell.record();
        let climb = of(&record, "climbs.0");
        assert_eq!(*of(climb, "bound"), text("drive"));
        assert_eq!(*of(climb, "held_rung"), Value::Integer(5));
        assert_eq!(*of(climb, "ceiling.requests_per_s"), Value::Integer(4_000));
        assert_eq!(
            *of(climb, "least_in_flight"),
            Value::Integer(least),
            "{read}"
        );
        let rungs = items(of(climb, "rungs"));
        let depths = rungs[6..].iter().map(|rung| of(rung, "depth").clone());
        let again: Vec<Value> = again.iter().copied().map(Value::Integer).collect();
        assert_eq!(depths.collect::<Vec<_>>(), again, "{read}");
    }
}

fn swept_with_one_rising_climb(label: &str, also: &str) -> (Cell, Result<(), String>) {
    let cell = Cell::new(label);
    let rising = "[[ \"$*\" == *--rw=randread*--bs=4096\\ *numjobs=2\\ * || \"$*\" == *--rw=randread*numjobs=2\\ *--bs=4096\\ * ]] && cap=8\n";
    cell.write("behavior", &format!("{rising}{also}"));
    let line = format!(
        "{} --condition fresh --span 2097152 --cpus 0-2 --limit-s {SWEEP_LIMIT_S}",
        cell.drive(0)
    );
    let ended = cell.run(Word::Sweep, &line);
    (cell, ended)
}

#[test]
fn one_unsettled_climb_leaves_the_others_their_ceilings_and_exits_1() {
    let (cell, ended) = swept_with_one_rising_climb("measure-raw-mixed", "");
    let refusal = ended.expect_err("an open climb");
    assert_eq!(refusal, "1 climbs read unsettled and hold no ceiling");
    let record = cell.record();
    let climbs = items(of(&record, "climbs"));
    assert_eq!(climbs.len(), 27);
    assert_eq!(*of(&climbs[0], "bound"), text("unsettled"));
    assert_eq!(*of(&climbs[0], "ceiling"), Value::Null);
    for climb in &climbs[1..] {
        assert_eq!(*of(climb, "bound"), text("drive"));
        assert_eq!(*of(climb, "ceiling.requests_per_s"), Value::Integer(4_000));
    }
}

#[test]
fn a_climb_at_or_behind_a_change_of_the_queue_map_holds_no_ceiling() {
    let mq = "$dir/sys/dev/block/259:0/mq";
    let moved = format!(
        "[ \"$count\" = 30 ] && mv \"{mq}/0/cpu0\" \"{mq}/1/cpu0\" && echo \"$*\" > \"$dir/moved\"\n"
    );
    let (cell, ended) = swept_with_one_rising_climb("measure-raw-moved", &moved);
    let refusal = ended.expect_err("another map");
    assert!(
        refusal.contains("gave the processors other queues"),
        "{refusal}"
    );
    let size = given(&kept(&cell, "moved"), "--bs=")[0].parse();
    let size = Value::Integer(size.expect("the size of the rung at the change"));
    let record = cell.record();
    let climbs = items(of(&record, "climbs"));
    let at = climbs
        .iter()
        .position(|climb| *of(climb, "load") == text("random-read") && *of(climb, "size") == size);
    let at = at.expect("the climb at the change");
    assert!(at > 1, "a climb ahead of the change holds a ceiling");
    assert_eq!(cell.starts(), 30, "the run at the change is the last");
    assert_eq!(climbs.len(), at + 1, "the climb at the change is the last");
    assert_eq!(*of(&climbs[0], "bound"), text("unsettled"));
    for climb in &climbs[1..at] {
        assert_eq!(*of(climb, "bound"), text("drive"));
        assert_eq!(*of(climb, "ceiling.requests_per_s"), Value::Integer(4_000));
    }
    for climb in &climbs[at..] {
        assert_eq!(*of(climb, "bound"), text("cut"));
        assert_eq!(*of(climb, "ceiling"), Value::Null);
    }
    assert_eq!(*of(&record, "refusal"), text(&refusal));
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
}

#[test]
fn a_drawn_split_takes_regions_whose_ends_force_few_of_its_sizes() {
    let run = |mib: u64, rate: &str| {
        let cell = Cell::new("measure-raw-region");
        let (drive, workload) = (cell.drive(0), self::workload());
        let line = format!(
            "{drive} {COMMON} --workload {workload} --load random-read --depth 1 --queues 2 \
             --span {}{rate}",
            mib << 20
        );
        cell.run(Word::Point, &line)
            .map_err(|refusal| (refusal, cell.starts()))
    };
    run(2 * 669, "").expect("the least span");
    run(2, " --rate 10000").expect("a paced size is a job of its own");
    let cell = Cell::new("measure-raw-region");
    let (drive, workload) = (cell.drive(0), workload());
    let span = (4 * 668) << 19;
    let sweep = format!("{drive} {COMMON} --condition fresh --workload {workload} --span {span}");
    let refusal = cell
        .run(Word::Sweep, &sweep)
        .expect_err("a sweep's shorter span");
    assert!(
        refusal.contains("its requests take 700825600 or more"),
        "{refusal}"
    );
    let (refusal, starts) = run(2 * 668, "").expect_err("a shorter span");
    assert!(
        refusal.contains("its requests take 700825600 or more"),
        "{refusal}"
    );
    assert_eq!(starts, 0);
}

#[test]
fn the_span_divides_over_every_count_of_queues_that_shares_it() {
    let run = |shape: &str| {
        let cell = Cell::new("measure-raw-span");
        let line = format!("{} --cpus 0-3 --limit-s 600 {shape}", cell.drive(0));
        cell.run(Word::Point, &line).map(|()| cell.record())
    };
    let queues =
        |queues: u32| format!("--load random-read --size 4096 --depth 1 --queues {queues}");
    let record = run(&queues(3)).expect("the whole drive but its last 2 MiB");
    assert_eq!(
        *of(&record, "drives.0.span_bytes"),
        Value::Integer(2046 << 20)
    );
    assert_eq!(
        *of(&record, "rungs.0.region_bytes"),
        Value::Integer(682 << 20)
    );
    let span = 7 << 20;
    let refusal = run(&format!("{} --span {span}", queues(4))).expect_err("seven over four");
    assert!(refusal.contains("no multiple of 4194304"), "{refusal}");
    let sustained = format!("{} --condition sustained --span {}", queues(3), 6 << 20);
    let refusal = run(&sustained).expect_err("four queues of overwrites");
    assert!(refusal.contains("no multiple of 12582912"), "{refusal}");
}

#[test]
fn the_whole_drive_rounds_down_to_its_queues_and_gives_each_one_mebibyte_or_more() {
    let run = |bytes: u64| {
        let cell = Cell::new("measure-raw-floor");
        let drive = OpenOptions::new().write(true).open(cell.at("drive0"));
        drive
            .expect("the drive")
            .set_len(bytes)
            .expect("its length");
        let shape = "--load random-read --size 4096 --depth 1 --queues 4";
        let line = format!("{} --cpus 0-3 --limit-s 600 {shape}", cell.drive(0));
        let ended = cell.run(Word::Point, &line);
        (cell, ended)
    };
    let (cell, ended) = run((5 << 20) - 4_096);
    ended.expect("four queues of 1 MiB each");
    let record = cell.record();
    assert_eq!(*of(&record, "drives.0.span_bytes"), Value::Integer(4 << 20));
    assert_eq!(
        *of(&record, "rungs.0.region_bytes"),
        Value::Integer(1 << 20)
    );
    let (cell, ended) = run((4 << 20) - 4_096);
    let refusal = ended.expect_err("a drive of no whole 4 MiB");
    assert!(
        refusal.contains("gives one of 4 queues 0 bytes")
            && refusal.contains("its requests take 1048576 or more"),
        "{refusal}"
    );
    assert!(cell.starts() == 0 && !cell.at("record").exists());
}

#[test]
fn a_drive_whose_blocks_are_the_least_request_is_admitted() {
    let cell = Cell::new("measure-raw-blocks");
    cell.fact(0, "queue/logical_block_size", "4096\n");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    cell.run(Word::Point, &line).expect("blocks of 4,096 bytes");
    assert_eq!(*of(&cell.record(), "exit"), Value::Integer(0));
}

#[test]
fn a_drive_of_no_whole_count_of_mebibytes_is_used_up_to_its_last_whole_one() {
    let cell = Cell::new("measure-raw-odd-length");
    cell.write("behavior", NOTED);
    let drive = OpenOptions::new().write(true).open(cell.at("drive0"));
    let bytes = 2_047 * 1_048_576 + 48_128;
    drive
        .expect("the drive")
        .set_len(bytes)
        .expect("its length");
    let shape = "--load random-read --size 4096 --depth 1 --queues 1 --condition fresh";
    let line = format!("{} {COMMON} {shape}", cell.drive(0));
    cell.run(Word::Point, &line).expect("the point is taken");
    let (drive, whole) = ("2146483200", "2146435072");
    assert_eq!(
        given(&kept(&cell, "words"), "--size="),
        [drive, whole, whole]
    );
    let record = cell.record();
    let whole = Value::Integer(2_146_435_072);
    assert_eq!(
        *of(&record, "drives.0.bytes"),
        Value::Integer(2_146_483_200)
    );
    assert_eq!(*of(&record, "drives.0.span_bytes"), whole);
    assert_eq!(*of(&record, "rungs.0.region_bytes"), whole);
}

#[test]
fn a_workload_that_does_not_read_ends_the_command_at_its_limit_ahead_of_any_write() {
    let mut cell = Cell::new("measure-raw-workload");
    let line = |path: &str, limit: u32| {
        format!(
            "{} --cpus 0-1 --limit-s {limit} --workload {path} --load random-read --depth 1 --queues 1",
            cell.drive(0)
        )
    };
    let (absent, blocked) = (line("absent.json", 600), line("blocked.json", 1));
    let refusal = cell.run(Word::Point, &absent).expect_err("no such file");
    assert!(
        refusal.starts_with("--workload \"absent.json\": "),
        "{refusal}"
    );
    cell.host.read = |_, _| {
        std::thread::sleep(Duration::from_secs(20));
        Err("the read came back".to_owned())
    };
    let refusal = cell.run(Word::Point, &blocked).expect_err("a blocked read");
    assert!(refusal.contains("did not return by the bound"), "{refusal}");
    assert_eq!(cell.starts(), 0);
    assert!(!cell.at("record").exists());
}

#[test]
fn a_preconditioned_sweep_passes_over_the_drive_twice_and_once_alone() {
    let cell = Cell::new("measure-raw-preconditioned");
    cell.write("behavior", "echo \"$2\" >> \"$dir/order\"\n");
    let line = format!(
        "{} --condition preconditioned --cpus 0-1 --limit-s {SWEEP_LIMIT_S}",
        cell.drive(0)
    );
    cell.run(Word::Sweep, &line).expect("the sweep ends");
    let record = cell.record();
    let steps = items(of(&record, "condition.steps")).iter();
    let steps: Vec<_> = steps.map(|step| of(step, "step").clone()).collect();
    assert_eq!(steps, [text("pass"), text("pass")]);
    let order = kept(&cell, "order");
    let passes = order.lines().map(|name| name == "--name=drive-0-pass");
    let places: Vec<usize> = passes
        .enumerate()
        .filter(|pass| pass.1)
        .map(|pass| pass.0)
        .collect();
    assert_eq!(places, [0, 1]);
}

#[test]
fn processors_that_get_other_queues_under_the_command_refuse_it() {
    let cell = Cell::new("measure-raw-remapped");
    let mq = "$dir/sys/dev/block/259:0/mq";
    cell.write("behavior", &format!("mv \"{mq}/0/cpu0\" \"{mq}/1/cpu0\"\n"));
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = cell.run(Word::Point, &line).expect_err("another map");
    assert!(
        refusal.contains("gave the processors other queues"),
        "{refusal}"
    );
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
    assert!(items(of(&record, "rungs")).is_empty());
}

#[test]
fn a_queue_map_that_is_lost_during_the_discard_leaves_no_finished_step() {
    let cell = Cell::new("measure-raw-lost-map");
    let lost = "[ \"$count\" = 1 ] && rm \"$dir/sys/dev/block/259:1/mq/1/cpu1\"\n";
    cell.write("behavior", lost);
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    let line = format!("{drives} --condition fresh {COMMON}");
    let refusal = cell
        .run(Word::Condition, &line)
        .expect_err("the second drive's map");
    assert!(refusal.contains("has no queue for one of [1]"), "{refusal}");
    assert_eq!(cell.starts(), 1);
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
    assert_eq!(*of(&record, "refusal"), text(&refusal));
    assert!(items(of(&record, "condition.steps")).is_empty());
    assert!(items(of(&record, "rungs")).is_empty());
}

#[test]
fn a_request_of_several_commands_counts_as_many_against_a_queue() {
    let cell = Cell::new("measure-raw-commands");
    cell.fact(0, "device/sqsize", "17\n");
    let shape = "--load random-read --size 1048576 --depth 4 --queues 1";
    let line = format!("{} {COMMON} {shape}", cell.drive(0));
    cell.run(Word::Point, &line).expect("the point is taken");
    let record = cell.record();
    assert_eq!(*of(&record, "rungs.0.asked_in_flight"), Value::Integer(4));
    assert_eq!(*of(&record, "rungs.0.device_in_flight"), Value::Integer(2));
    assert_eq!(*of(&record, "rungs.0.device_commands"), Value::Integer(17));
    let made = Cell::new("measure-raw-one-command");
    let line = format!("{} {COMMON} {shape}", made.drive(0));
    made.run(Word::Point, &line).expect("the point is taken");
    let record = made.record();
    assert_eq!(*of(&record, "drives.0.queue_entries"), Value::Integer(2));
    assert_eq!(*of(&record, "rungs.0.device_commands"), Value::Integer(1));
    assert_eq!(*of(&record, "rungs.0.device_in_flight"), Value::Integer(0));
}

#[test]
fn processors_on_one_device_queue_share_its_entries() {
    for (cpus, queues, held) in [("0,2", [0, 0], 3), ("0-1", [0, 1], 6)] {
        let cell = Cell::new("measure-raw-shared-queue");
        cell.fact(0, "device/sqsize", "3\n");
        let shape = "--load random-read --size 4096 --depth 4 --queues 2";
        let line = format!("{} --cpus {cpus} --limit-s 600 {shape}", cell.drive(0));
        cell.run(Word::Point, &line).expect("the point is taken");
        let record = cell.record();
        let map = items(of(&record, "drives.0.processor_queues")).iter();
        let map = map.map(|pair| items(pair)[1].clone());
        assert_eq!(map.collect::<Vec<_>>(), queues.map(Value::Integer));
        assert_eq!(*of(&record, "rungs.0.asked_in_flight"), Value::Integer(8));
        for member in ["device_in_flight", "device_commands"] {
            let counted = of(&record, &format!("rungs.0.{member}"));
            assert_eq!(*counted, Value::Integer(held), "{member} on {cpus}");
        }
    }
}

#[test]
fn a_limit_under_the_least_seconds_of_sustained_s_overwrites_writes_no_drive() {
    let run = |word: Word, runs_least: usize, limit: u64| {
        let mut cell = Cell::new("measure-raw-least");
        cell.host.overwrites.runs_least = runs_least;
        let drive = cell.drive(0);
        let line = format!("{drive} --condition sustained --cpus 0-1 --limit-s {limit}");
        let made = cell.run(word, &line);
        assert_eq!(made.is_err(), cell.starts() == 0, "{made:?}");
        assert_eq!(made.is_err(), !cell.at("asked").exists(), "{made:?}");
        assert_eq!(made.is_err(), !cell.at("record").exists(), "{made:?}");
        made
    };
    run(Word::Condition, 6, 460).expect("six runs of 75 s, and 10 s for the admission");
    assert_eq!(
        run(Word::Condition, 6, 449).expect_err("a second short of six runs"),
        "--limit-s 449 ends the command ahead of the 450 s that the overwrites of sustained run \
         at the least"
    );
    assert_eq!(
        run(Word::Sweep, 24, 2_549).expect_err("a second short of 24 runs and twice five more"),
        "--limit-s 2549 ends the command ahead of the 2550 s that the overwrites of sustained run \
         at the least"
    );
}

#[test]
fn a_sustained_run_is_held_to_the_time_that_is_left_behind_the_drives_locks() {
    let mut cell = Cell::new("measure-raw-left");
    cell.host.overwrites.runs_least = 24;
    let line = format!(
        "{} --condition sustained --cpus 0-1 --limit-s 1820",
        cell.drive(0)
    );
    let gone = Instant::now().checked_sub(Duration::from_secs(45));
    let refusal = cell
        .run_from(
            Word::Condition,
            &line,
            gone.expect("a clock of 45 s or more"),
        )
        .expect_err("1,775 s are left of the 1,800 that the overwrites take");
    let (left, rest) = refusal.split_once(' ').expect("a count of seconds");
    let left: u64 = left.parse().expect("the seconds that are left");
    assert!((1_700..=1_775).contains(&left), "{refusal}");
    assert_eq!(
        rest,
        "s are left of --limit-s 1820 behind the drives' locks, and the overwrites of sustained \
         run 1800 s at the least"
    );
    assert!(cell.starts() == 0 && !cell.at("asked").exists() && !cell.at("record").exists());
}

#[test]
fn a_point_behind_overwrites_that_settled_runs_past_the_end_of_their_time() {
    bounded(|bound| {
        // The overwrites' time stays under the 75 s of one more run on every attempt, so a
        // settled window has to be taken where no further run would fit. The point's fio
        // outlasts that time and ends 11 s ahead of its own bound: a default point of 12 s that
        // sleeps 31 s, or, where the overwrites' time is longer, a point of that many seconds
        // that sleeps 19 s more.
        let most = bound.min(70);
        let (length, sleep) = match most < 31 {
            true => (String::new(), 31),
            false => (format!(" --seconds {most}"), most + 19),
        };
        let mut cell = Cell::new("measure-raw-settled-end");
        cell.host.overwrites = Limits {
            runs_least: 5,
            most: Duration::from_secs(most),
        };
        cell.host.clock = clock_that_notes_each_run;
        PASSED.set(None);
        let outlasts = format!("[ \"$count\" = 8 ] && sleep {sleep}\n");
        cell.write("behavior", &outlasts);
        let line = format!(
            "{} --condition sustained --span 4194304 --cpus 0-1 --limit-s 3600 {POINT}{length}",
            cell.drive(0)
        );
        let ran = cell.run(Word::Point, &line);
        let returned = Instant::now();
        if cell.starts() < 8 {
            // The overwrites begin where the second pass ended, and a refusal of theirs ends
            // the command. The time between the two is therefore the overwrites' own and more:
            // it takes in the checks behind that pass and the writing of the record. So an
            // attempt is run again only where that time reached the overwrites' bound and the
            // record's own step says so as well: the command reads the step's seconds behind
            // the overwrites and ahead of the record's writing, so a cut that came early fails
            // the case however long the record took. The refusal is one of the overwrites'
            // two sentences, whole and with this attempt's bound: the one for a fio that ran
            // past their end, or the one for a window behind it, with the seconds it states.
            let refusal = ran.expect_err("a command whose point started no fio");
            let phase = PASSED.get().map(|passed| returned.duration_since(passed));
            let cut = format!(
                "a drive has not settled in the {most} s that its overwrites may take: fio ran \
                 past them and was killed"
            );
            let tail = format!(" s of the {most} that its overwrites may take");
            let behind = refusal.strip_prefix("a drive has not settled behind ");
            let behind = behind.and_then(|rest| rest.strip_suffix(&*tail)?.parse::<u64>().ok());
            assert!(
                phase.is_some_and(|phase| phase >= Duration::from_secs(most))
                    && (refusal == cut || behind.is_some_and(|seconds| seconds >= most)),
                "{refusal:?} behind {phase:?} of overwrites is no time of {most} s that they ran out of"
            );
            // The record of the discarded attempt is read ahead of the discard. It ends 1 with
            // that refusal and no rung, and its third step is the overwrites, unsettled, over
            // their bound or more. Five runs are a window that was read, and only the sentence
            // for a window comes behind them.
            let record = cell.record();
            assert_eq!(*of(&record, "exit"), Value::Integer(1));
            assert_eq!(*of(&record, "refusal"), text(&refusal));
            assert!(items(of(&record, "rungs")).is_empty());
            let step = of(&record, "condition.steps.2");
            assert_eq!(*of(step, "step"), text("overwrite"));
            assert_eq!(*of(step, "settled"), Value::Bool(false));
            let seconds = match of(step, "seconds") {
                Value::Decimal(seconds) => seconds.parse::<f64>().expect("the step's seconds"),
                other => panic!("{other:?}"),
            };
            assert!(
                seconds >= most as f64,
                "{refusal:?} behind overwrites of {seconds} s is no time of {most} s"
            );
            let five = *of(step, "runs") == Value::Integer(5);
            assert_eq!(behind.is_some(), five, "{refusal:?} behind {step:?}");
            return false;
        }
        ran.expect("the point runs past the time of the overwrites");
        let record = cell.record();
        let step = of(&record, "condition.steps.2");
        assert_eq!(*of(step, "step"), text("overwrite"));
        assert_eq!(*of(step, "settled"), Value::Bool(true));
        assert_eq!(cell.starts(), 8);
        assert_eq!(items(of(&record, "rungs")).len(), 1);
        true
    });
}

#[test]
fn a_sweep_s_deepest_rung_fits_the_memory_that_is_available() {
    let run = |kib: u64| {
        let cell = Cell::new("measure-raw-memory");
        cell.write("proc/meminfo", &format!("MemAvailable: {kib} kB\n"));
        cell.write("behavior", "error=5\n");
        let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
        cell.run(Word::Sweep, &line)
            .expect_err("no sweep ends well")
    };
    let least = 2 * 2 * 256 * 1_024;
    assert!(run(least).contains("ended with error 5"));
    assert!(run(least - 1).contains("fio's buffers take 536870912 bytes at depth 256 on 2 queues"));
}

#[test]
fn each_step_of_a_condition_fits_the_events_that_the_kernel_has_left() {
    let run = |drives: u32, condition: &str, left: u64| {
        let cell = Cell::new("measure-raw-events");
        cell.write("proc/sys/fs/aio-nr", &format!("{}\n", 65_536 - left));
        let drives: Vec<String> = (0..drives).map(|minor| cell.drive(minor)).collect();
        let line = format!(
            "{} --condition {condition} --cpus 0-3 --limit-s 600",
            drives.join(" ")
        );
        let made = cell.run(Word::Condition, &line);
        assert_eq!(made.is_err(), cell.starts() == 0, "{made:?}");
        assert_eq!(made.is_err(), !cell.at("record").exists(), "{made:?}");
        made
    };
    let short = |asked: u64| {
        let left = asked - 1;
        format!("takes {asked} events of the kernel's asynchronous I/O, and {left} are left")
    };
    run(1, "sustained", 128).expect("overwrites on four queues of depth 32");
    let refusal = run(1, "sustained", 127).expect_err("overwrites of 128 events");
    assert!(refusal.contains(&short(128)), "{refusal}");
    run(1, "preconditioned", 32).expect("a pass on one queue of depth 32");
    let refusal = run(1, "preconditioned", 31).expect_err("a pass of depth 32");
    assert!(refusal.contains(&short(32)), "{refusal}");
    run(2, "fresh", 64).expect("a fill of depth 32 on each of two drives");
    let refusal = run(2, "fresh", 63).expect_err("two fills of depth 32");
    assert!(refusal.contains(&short(64)), "{refusal}");
    run(2, "sustained", 128).expect("overwrites on two queues of depth 32 of each drive");
    let refusal = run(2, "sustained", 127).expect_err("overwrites of 128 events");
    assert!(refusal.contains(&short(128)), "{refusal}");
}

#[test]
fn a_point_fits_the_open_files_that_fio_inherits() {
    let run = |limit: u64| {
        let cell = Cell::new("measure-raw-files");
        cell.write("nofile", &format!("{limit}\n"));
        let shape = "--load random-read --size 4096 --depth 1 --queues 2";
        let line = format!("{} {COMMON} {shape}", cell.drive(0));
        let ended = cell.run(Word::Point, &line);
        assert_eq!(ended.is_err(), cell.starts() == 0, "{ended:?}");
        assert_eq!(ended.is_err(), !cell.at("record").exists(), "{ended:?}");
        ended
    };
    run(41).expect("two jobs, the seven that fio inherits and 32 descriptors more");
    let refusal = run(40).expect_err("one descriptor short");
    assert!(
        refusal.contains("each of its 2 jobs and inherits 7 descriptors, and with 32 more")
            && refusal.contains("the limit of 40 open files: a higher `ulimit -n` helps"),
        "{refusal}"
    );
}

#[test]
fn the_descriptors_that_fio_inherits_count_against_the_open_files() {
    let cell = Cell::new("measure-raw-inherited");
    (2..32).for_each(|minor| cell.made(minor));
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-127\n");
    cell.write("sys/devices/system/cpu/online", "0-127\n");
    cell.write("nofile", "160\n");
    let drives: Vec<String> = (0..32).map(|minor| cell.drive(minor)).collect();
    let line = format!(
        "{} --condition preconditioned --cpus 0-127 --limit-s 600 --load random-read \
         --size 4096 --depth 1 --queues 4",
        drives.join(" ")
    );
    let refusal = cell
        .run(Word::Point, &line)
        .expect_err("128 jobs, 100 inherited descriptors and 32 more under a limit of 160");
    assert_eq!(
        refusal,
        "fio opens a drive once for each of its 128 jobs and inherits 100 descriptors, and with \
         32 more for what it opens by itself they pass the limit of 160 open files: a higher \
         `ulimit -n` helps"
    );
    assert!(cell.starts() == 0 && !cell.at("record").exists());
}

#[test]
fn a_point_of_more_jobs_than_fio_holds_is_refused() {
    assert_eq!(runs(4_088), Ok(()));
    let refusal = runs(4_089).expect_err("a job more than 511 segments of 8 hold");
    assert_eq!(
        refusal,
        "the point takes 4089 jobs, and fio runs 4088 at most"
    );
}

#[test]
fn a_paced_point_of_four_sizes_on_two_drives_of_512_queues_is_more_jobs_than_fio_holds() {
    let cell = Cell::new("measure-raw-jobs");
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-1023\n");
    cell.write("sys/devices/system/cpu/online", "0-1023\n");
    let kept = fs::read_to_string(workload()).expect("the workload");
    assert_eq!(kept.matches("   8076\n").count(), 1);
    cell.write("four.json", &kept.replace("   8076\n", "   4000\n"));
    let line = format!(
        "{} {} --cpus 0-1023 --limit-s 600 --workload {} --load random-read --depth 1 \
         --queues 512 --rate 1000000",
        cell.drive(0),
        cell.drive(1),
        cell.at("four.json").display()
    );
    let refusal = cell
        .run(Word::Point, &line)
        .expect_err("four sizes on 512 queues of each of two drives");
    assert_eq!(
        refusal,
        "the point takes 4096 jobs, and fio runs 4088 at most"
    );
    assert!(cell.starts() == 0 && !cell.at("record").exists());
}

#[test]
fn a_further_queue_that_no_doubled_count_reaches_leaves_the_climb_its_end() {
    let cell = Cell::new("measure-raw-five");
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-7\n");
    cell.mapped([0, 0, 0, 0, 2, 2, 2, 2]);
    cell.write("behavior", "[ \"$count\" -gt 9 ] && error=5\n");
    let line = format!(
        "{} --condition fresh --cpus 0-4 --limit-s 600",
        cell.drive(0)
    );
    cell.run(Word::Sweep, &line)
        .expect_err("the first climb's end");
    let record = cell.record();
    let climb = of(&record, "climbs.0");
    assert_eq!(*of(climb, "bound"), text("drive"));
    let rungs = items(of(climb, "rungs")).iter();
    let shapes: Vec<_> = rungs
        .map(|rung| (of(rung, "depth").clone(), of(rung, "queues").clone()))
        .collect();
    let walked = [(1, 1), (2, 1), (4, 1), (8, 1), (4, 2), (4, 4), (4, 1)];
    let walked = walked.map(|(depth, queues)| (Value::Integer(depth), Value::Integer(queues)));
    assert_eq!(shapes, walked);
}

#[test]
fn a_half_that_no_doubled_count_reaches_leaves_the_climb_unsettled() {
    let cell = Cell::new("measure-raw-other-half");
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-7\n");
    cell.mapped([0, 0, 0, 0, 1, 1, 1, 1]);
    cell.write("behavior", "[ \"$count\" -gt 9 ] && error=5\n");
    let line = format!(
        "{} --condition fresh --cpus 0-4 --limit-s 600",
        cell.drive(0)
    );
    cell.run(Word::Sweep, &line)
        .expect_err("the second climb's end");
    let record = cell.record();
    let climb = of(&record, "climbs.0");
    assert_eq!(*of(climb, "bound"), text("unsettled"));
    assert_eq!(*of(climb, "ran_out"), text("processors"));
    assert_eq!(*of(climb, "ceiling"), Value::Null);
    let rungs = items(of(climb, "rungs")).iter();
    let shapes: Vec<_> = rungs
        .map(|rung| (of(rung, "depth").clone(), of(rung, "queues").clone()))
        .collect();
    let walked = [(1, 1), (2, 1), (4, 1), (8, 1), (4, 2), (4, 4)];
    let walked = walked.map(|(depth, queues)| (Value::Integer(depth), Value::Integer(queues)));
    assert_eq!(shapes, walked);
}

#[test]
fn a_climb_that_stands_on_every_device_queue_ends_behind_two_flat_doublings() {
    let cell = Cell::new("measure-raw-every-queue");
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-7\n");
    cell.mapped([0, 1, 0, 1, 0, 1, 0, 1]);
    let served = "[[ \"$*\" == *--numjobs=1\\ * ]] && cap=2";
    let ends = "[ \"$count\" -gt 13 ] && error=5";
    cell.write("behavior", &format!("{served}\n{ends}\n"));
    let line = format!(
        "{} --condition fresh --cpus 0-7 --limit-s 600",
        cell.drive(0)
    );
    cell.run(Word::Sweep, &line)
        .expect_err("the first climb's end");
    let record = cell.record();
    let climb = of(&record, "climbs.0");
    assert_eq!(*of(climb, "bound"), text("drive"));
    let rungs = items(of(climb, "rungs")).iter();
    let shapes: Vec<_> = rungs
        .map(|rung| (of(rung, "depth").clone(), of(rung, "queues").clone()))
        .collect();
    let walked = [
        (1, 1),
        (2, 1),
        (4, 1),
        (2, 2),
        (4, 2),
        (2, 4),
        (2, 8),
        (2, 2),
    ];
    let walked = walked.map(|(depth, queues)| (Value::Integer(depth), Value::Integer(queues)));
    assert_eq!(shapes, walked);
}

#[test]
fn a_doubling_that_adds_no_device_queue_ends_no_climb() {
    let cell = Cell::new("measure-raw-shared");
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-7\n");
    cell.mapped([0, 1, 0, 1, 2, 3, 2, 3]);
    cell.write(
        "behavior",
        "case \"$*\" in *--numjobs=1\\ *) cap=2 ;; *--numjobs=8\\ *) cap=8 ;; esac\n",
    );
    let line = format!(
        "{} --condition fresh --cpus 0-7 --limit-s {SWEEP_LIMIT_S}",
        cell.drive(0)
    );
    let refusal = cell
        .run(Word::Sweep, &line)
        .expect_err("too few processors");
    assert_eq!(refusal, "27 climbs read unsettled and hold no ceiling");
    let climb = of(&cell.record(), "climbs.0").clone();
    assert_eq!(*of(&climb, "ran_out"), text("processors"));
    assert_eq!(*of(&climb, "rungs.6.queues"), Value::Integer(8));
    assert_eq!(*of(&climb, "rungs.6.requests_per_s"), Value::Integer(8_000));
}

#[test]
fn a_sustained_sweep_overwrites_ahead_of_each_load_until_the_drive_settles() {
    let mut cell = Cell::new("measure-raw-sustained");
    cell.write("behavior", "echo \"$*\" >> \"$dir/words\"\n");
    let line = format!(
        "{} --condition sustained --span 4194304 --cpus 0-1 --limit-s 3600",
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
    assert_eq!([runs(2), runs(3), runs(4)], [6, 5, 5]);
    assert_eq!(over.len(), runs(2) + runs(3) + runs(4));
    let places = words.lines().enumerate();
    let places = places.filter(|(_, line)| line.contains("--rw=randwrite"));
    let load = 9 * 6;
    let first = [2, 8 + load, 8 + load + 5 + load];
    let made = first
        .iter()
        .zip([6, 5, 5])
        .flat_map(|(at, runs)| *at..at + runs);
    assert!(places.map(|(at, _)| at).eq(made));
    assert_eq!(*of(&steps[3], "settled"), Value::Bool(true));
    assert_eq!(*of(&steps[2], "queues"), Value::Integer(2));
    assert_eq!(*of(&steps[2], "depth"), Value::Integer(32));
    assert_eq!(items(of(&steps[2], "bytes_per_s.0")).len(), 6);
    assert!(matches!(of(&steps[2], "window_s"), Value::Decimal(_)));
    assert_eq!(
        *of(&steps[3], "bytes_per_s.0.4"),
        Value::Integer(4_000 * 4096)
    );

    fs::remove_file(cell.at("record")).expect("the record goes");
    cell.write("behavior", "cap=$((count % 2 * 2 + 2))\n");
    cell.host.overwrites = Limits {
        runs_least: 5,
        most: Duration::from_secs(60),
    };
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

    fs::remove_file(cell.at("record")).expect("the record goes");
    fs::remove_file(cell.at("starts")).expect("the count goes");
    let stalls = "[ \"$count\" = 3 ] && sleep 6\n[ \"$count\" = 4 ] && exec sleep 60\n";
    cell.write("behavior", stalls);
    cell.host.overwrites.most = Duration::from_secs(20);
    let refusal = cell
        .run(Word::Sweep, &line)
        .expect_err("a run past the phase");
    assert_eq!(
        refusal,
        "a drive has not settled in the 20 s that its overwrites may take: fio ran past them and \
         was killed"
    );
    let record = cell.record();
    assert_eq!(*of(&record, "condition.steps.2.runs"), Value::Integer(1));
    let took = match of(&record, "condition.steps.2.seconds") {
        Value::Decimal(seconds) => seconds.parse::<f64>().expect("seconds"),
        other => panic!("{other:?}"),
    };
    assert!(
        (20.0..26.0).contains(&took),
        "the 20 s end 20 s behind the first run's start, not behind the second's: {took}"
    );
    fs::remove_file(cell.at("record")).expect("the record goes");
    fs::remove_file(cell.at("starts")).expect("the count goes");
    cell.host.overwrites.most = Duration::from_secs(60);
    cell.write("behavior", "cap=$count\n[ \"$count\" = 5 ] && error=5\n");
    let refusal = cell.run(Word::Sweep, &line).expect_err("a failed run");
    assert!(refusal.contains("ended with error 5"), "{refusal}");
    let record = cell.record();
    let step = of(&record, "condition.steps.2");
    assert_eq!(*of(step, "runs"), Value::Integer(2));
    assert_eq!(*of(step, "settled"), Value::Bool(false));
    assert_eq!(*of(step, "window_s"), Value::Null);
    let rates = [3_000, 4_000].map(|each| Value::Integer(each * 4096));
    assert_eq!(items(of(step, "bytes_per_s.0")), rates);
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
fn a_workload_of_one_size_ends_its_last_request_inside_each_queue_s_part() {
    let cell = Cell::new("measure-raw-one-size");
    cell.write("behavior", NOTED);
    let line = format!(
        "{} {COMMON} --workload {} --load sequential-write --depth 1 --queues 2 --span 2097152",
        cell.drive(0),
        sized(&cell, [241_009, 241_010, 241_011, 241_012], 59)
    );
    cell.run(Word::Point, &line).expect("the point is taken");
    let words = self::kept(&cell, "words");
    assert_eq!(given(&words, "--bs="), ["241664"]);
    assert_eq!(given(&words, "--size="), ["966656"]);
    assert_eq!(given(&words, "--offset_increment="), ["1048576"]);
    assert_eq!(*of(&cell.record(), "rungs.0.size"), text("workload"));
}

#[test]
fn a_paced_split_runs_one_job_a_size_and_holds_each_size_s_p99() {
    let cell = Cell::new("measure-raw-paced");
    cell.write("behavior", "echo \"$*\" > \"$dir/words\"\n");
    let (drive, workload) = (cell.drive(0), workload());
    let shape = "--load mixed-95-5 --depth 2 --queues 2";
    cell.fact(0, "device/sqsize", "5\n");
    let point = |rate: u64| format!("{drive} {COMMON} --workload {workload} {shape} --rate {rate}");
    cell.run(Word::Point, &point(20_010))
        .expect("the point is taken");
    let words = fs::read_to_string(cell.at("words")).expect("the stand-in's words");
    let rates = words
        .split_whitespace()
        .filter_map(|word| word.strip_prefix("--rate_iops="));
    assert_eq!(
        rates.collect::<Vec<_>>(),
        ["4752,250", "2376,125", "2376,125"]
    );
    let part = 1_u64 << 30;
    let sizes = [part, part, 4_443 * 241_664].map(|size| size.to_string());
    assert_eq!(given(&words, "--size="), sizes);
    assert_eq!(
        given(&words, "--offset_increment="),
        vec![part.to_string(); 3]
    );
    let record = cell.record();
    let rung = of(&record, "rungs.0");
    assert_eq!(*of(rung, "asked_in_flight"), Value::Integer(12));
    assert_eq!(*of(rung, "device_in_flight"), Value::Integer(2 * 5));
    let payload = 4_000 * (8_134 + 15_743 + 241_011);
    assert_eq!(*of(rung, "payload_bytes_per_s"), Value::Integer(payload));
    assert_eq!(*of(rung, "pacing.form"), text("linear"));
    assert_eq!(*of(rung, "pacing.asked_per_s"), Value::Integer(20_010));
    assert_eq!(
        *of(rung, "processor_percent"),
        Value::Decimal("10.50".to_owned())
    );
    let offered = 2 * (4_752 + 250 + 2_376 + 125 + 2_376 + 125);
    assert_eq!(*of(rung, "pacing.offered_per_s"), Value::Integer(offered));
    let parts = items(of(rung, "parts"));
    assert_eq!(parts.len(), 3);
    for (part, (size, ahead)) in parts.iter().zip([(8192, 0), (16_384, 100), (241_664, 200)]) {
        assert_eq!(*of(part, "size"), Value::Integer(size));
        assert_eq!(*of(part, "read.requests_per_s"), Value::Integer(3_800));
        assert_eq!(*of(part, "read.p99_ns"), Value::Integer(size + ahead + 24));
        assert_eq!(*of(part, "write.p99_ns"), Value::Integer(size + ahead + 25));
    }
    assert_eq!(*of(rung, "read.p50_ns"), Value::Integer(16_384 + 104));
    assert_eq!(*of(rung, "read.p99_ns"), Value::Integer(241_664 + 224));
    fs::remove_file(cell.at("record")).expect("the record goes");
    let refusal = cell
        .run(Word::Point, &point(100))
        .expect_err("a queue under one a second");
    assert!(refusal.contains("under one request a second"), "{refusal}");
    assert_eq!(cell.starts(), 1);
    let late = Cell::new("measure-raw-paced-late");
    late.write("behavior", "late=([1]=2000)\n");
    let line = format!(
        "{} {COMMON} --workload {workload} {shape} --rate 20010",
        late.drive(0)
    );
    late.run(Word::Point, &line)
        .expect("a size whose queues ran 12 s");
    let record = late.record();
    let rung = of(&record, "rungs.0");
    assert_eq!(
        *of(rung, "bytes_per_s"),
        Value::Integer(887_466_666),
        "40,000 requests of each of 8,192, 16,384 and 241,664 bytes in the 12 s of the second size"
    );
    assert_eq!(*of(rung, "requests_per_s"), Value::Integer(10_000));
    assert_eq!(
        *of(rung, "payload_bytes_per_s"),
        Value::Integer(882_959_998),
        "27,306,666 x 8,134 / 8,192 + 54,613,333 x 15,743 / 16,384 + 805,546,666 x 241,011 / 241,664"
    );
}

thread_local! {
    /// The microseconds that the clock of a case reads. Only that case's pause moves them.
    static NOW_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[test]
fn a_raw_side_waits_for_its_instant_and_counts_its_seconds_behind_the_burst() {
    let mut cell = Cell::new("measure-raw-side");
    cell.host.now_us = || Ok(NOW_US.get());
    cell.host.pause = |length| NOW_US.set(NOW_US.get() + length.as_micros() as u64);
    cell.write("behavior", "echo \"$*\" > \"$dir/words\"\n");
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    // The instant lies 325 ms ahead: six of the command's looks of 50 ms and half a look more,
    // so a wait that is rounded up to whole looks or to whole seconds ends past it.
    let at = NOW_US.get() + 325_000;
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
    // The clock stands still but for the command's own pauses, so the wait shows exactly: the
    // pauses moved the clock to the instant and no further, and fio's start was read there. A
    // wait that is rounded up moves the clock past the instant, and a start that is written
    // down with no wait leaves the clock short of it.
    assert_eq!(NOW_US.get(), at, "the wait ends at the instant");
    assert_eq!(*of(&record, "fio_start_us"), Value::Integer(at));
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
    // The two points that follow find their instant a second in the past.
    NOW_US.set(at + 1_000_000);
    let edge = line.replace("--burst-s 20", "--burst-s 25");
    cell.run(Word::Point, &edge).expect("five seconds of count");
    let record = cell.record();
    assert_eq!(*of(&record, "settled.burst_s"), Value::Integer(25));
    assert_eq!(
        NOW_US.get(),
        at + 1_000_000,
        "an instant in the past is not waited for"
    );
    assert_eq!(
        *of(&record, "fio_start_us"),
        Value::Integer(at + 1_000_000),
        "a late point states the clock at its start and not the instant it was asked for"
    );
    fs::remove_file(cell.at("record")).expect("the record goes");
    let starts = cell.starts();
    let short = line.replace("--burst-s 20", "--burst-s 26");
    let short = format!("{short} --condition preconditioned");
    let refusal = cell
        .run(Word::Point, &short)
        .expect_err("four seconds of count");
    let reason = "--seconds 30 less --burst-s 26 leaves 4 s of count, under the 5";
    assert!(refusal.contains(reason), "{refusal}");
    assert_eq!(cell.starts(), starts, "the refused point reaches no drive");
    assert!(!cell.at("record").exists());
}

/// The command hands the fixture's clock the instant at which a run of fio began. Four clocks
/// of the kernel road's fixture are asked here with an instant that lies 120 s back: the
/// cell's own, the one that notes each run, the fixed 20 s and a timed cell's. Each gives the
/// seconds it states: none of them counts the time since that instant.
#[test]
fn the_fixture_s_clocks_give_their_stated_seconds_and_none_of_the_time_since_a_run_began() {
    let begun = Instant::now().checked_sub(Duration::from_secs(120));
    let begun = begun.expect("a clock of 120 s or more");
    let seconds = Duration::from_secs;
    let given = |clock: fn(Instant, Duration) -> Duration| {
        [Duration::ZERO, seconds(12)].map(|asked| clock(begun, asked))
    };
    let mut cell = Cell::new("measure-raw-clocks");
    assert_eq!(
        given(cell.host.clock),
        [seconds(1), seconds(12)],
        "the seconds asked of fio, and one at the least"
    );
    assert_eq!(given(clock_that_notes_each_run), [seconds(1), seconds(12)]);
    assert_eq!(given(twenty_seconds), [seconds(20), seconds(20)]);
    cell.timed(now_us, std::thread::sleep);
    assert_eq!(
        given(cell.host.clock),
        [seconds(60), seconds(12)],
        "60 s for a run of no seconds, and the seconds asked otherwise"
    );
}

#[test]
fn a_side_of_bytes_writes_the_burst_ahead_and_counts_the_rest_from_where_it_ended() {
    let mut cell = Cell::new("measure-raw-bytes");
    cell.host.clock = twenty_seconds;
    cell.write("behavior", "pass_s=7\necho \"$*\" > \"$dir/words\"\n");
    let shape =
        "--load sequential-write --depth 2 --queues 2 --bytes 400000000 --burst-bytes 100000000";
    let line = format!(
        "{} {COMMON} --workload {} {shape}",
        cell.drive(0),
        sized(&cell, EVEN, 64)
    );
    cell.run(Word::Point, &line).expect("the side runs");
    assert_eq!(cell.starts(), 1);
    let words = fs::read_to_string(cell.at("words")).expect("the stand-in's words");
    let given = |key: &str| {
        let given = words.split_whitespace();
        let given = given.filter_map(|word| word.strip_prefix(key)?.parse::<u64>().ok());
        given.collect::<Vec<_>>()
    };
    // 1,200,275 payload bytes of `EVEN` move 1,228,800, so 400,000,000 move 409,506,155 and the
    // burst's 100,000,000 move 102,376,539: 195.3 and 48.8 MiB on each of two queues.
    let (ahead, whole) = (49 << 20, 196 << 20);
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
    assert_eq!(
        *of(&rungs[0], "region_bytes"),
        Value::Integer(whole - ahead)
    );
    fs::remove_file(cell.at("record")).expect("the record goes");
    let whole = line.replace("--queues 2", "--queues 1");
    for (from, to, reason) in [
        ("400000000", "2200000000", "in a span of 2147483648"),
        (
            "400000000",
            "18446744073709551615",
            "in a span of 2147483648",
        ),
        ("100000000", "16490000", "differ by over 1 percent"),
    ] {
        let line = format!("{whole} --condition preconditioned").replace(from, to);
        let refusal = cell.run(Word::Point, &line).expect_err(to);
        assert!(refusal.contains(reason), "{to}: {refusal}");
    }
    assert_eq!(cell.starts(), 1, "no refused length reaches a drive");
    assert!(!cell.at("record").exists());
}

#[test]
fn a_burst_or_a_count_under_its_requests_or_off_its_length_reaches_no_drive() {
    const MIB: u64 = 1 << 20;
    let one = |size: u64| Some([size; 4]);
    let cases = [
        (
            one(4 * MIB),
            (1, 64 * MIB, 2 * MIB),
            "a queue 2097152 bytes of the burst, and its requests take 4194304 or more",
        ),
        (
            one(4 * MIB),
            (1, 10 * MIB, 8 * MIB),
            "a queue 2097152 bytes of the count, and its requests take 4194304 or more",
        ),
        (
            None,
            (2, 400_000_000, 100_000_000),
            "a queue 50331648 bytes of the burst, and its requests take 700825600 or more",
        ),
        (
            one(4 * MIB),
            (1, 16 * MIB, 7 * MIB),
            "a drive 4194304 bytes of the burst in whole requests on its queues, where 7340032 \
             are asked",
        ),
        (
            one(4 * MIB),
            (1, 17 * MIB, 8 * MIB),
            "a drive 8388608 bytes of the count in whole requests on its queues, where 9437184 \
             are asked",
        ),
        (
            one(4096),
            (1, 100 * MIB + 4096, 100 * MIB),
            "a drive 1048576 bytes of the count in whole requests on its queues, where 4096 are \
             asked",
        ),
    ];
    let mut reached = Vec::new();
    for (objects, (queues, bytes, burst), reason) in cases {
        let cell = Cell::new("measure-raw-bytes-short");
        let workload = objects.map_or_else(workload, |objects| sized(&cell, objects, 64));
        let line = format!(
            "{} {COMMON} --condition preconditioned --workload {workload} --load \
             sequential-write --depth 2 --queues {queues} --bytes {bytes} --burst-bytes {burst}",
            cell.drive(0)
        );
        let ran = cell.run(Word::Point, &line);
        let refused = matches!(&ran, Err(refusal) if refusal.contains(reason));
        if !refused || cell.starts() > 0 || cell.at("record").exists() {
            reached.push(format!("{reason}: {ran:?} behind {} starts", cell.starts()));
        }
    }
    assert!(reached.is_empty(), "{reached:#?}");
}

#[test]
fn two_drives_that_write_a_burst_ahead_are_each_held_to_their_own_two_jobs() {
    let mut cell = Cell::new("measure-raw-bytes-two");
    cell.host.clock = twenty_seconds;
    cell.write("behavior", "pass_s=7\n");
    let shape =
        "--load sequential-write --depth 2 --queues 2 --bytes 400000000 --burst-bytes 200000000";
    let line = format!(
        "{} {} --cpus 0-3 --limit-s 600 --workload {} {shape}",
        cell.drive(0),
        cell.drive(1),
        sized(&cell, EVEN, 64)
    );
    cell.run(Word::Point, &line).expect("the side runs");
    let record = cell.record();
    let rates = [0, 1].map(|at| of(&record, &format!("rungs.{at}.bytes_per_s")).clone());
    let counted = 2 * ((196 << 20) - (49 << 20)) / 7;
    assert_eq!(rates, [Value::Integer(counted), Value::Integer(counted)]);
    let settled = of(&record, "settled.bytes_per_s");
    assert_eq!(*settled, Value::Integer(2 * counted));
    let starts = cell.starts();
    let one = line.replace("--burst-bytes 200000000", "--burst-bytes 1");
    fs::remove_file(cell.at("record")).expect("the record goes");
    let refusal = cell.run(Word::Point, &one).expect_err("one byte of burst");
    let reason = "a queue 1048576 bytes of the burst, and its requests take 16777216 or more";
    assert!(refusal.contains(reason), "{refusal}");
    assert_eq!(cell.starts(), starts);
    let paced = "runs=0\npaced() { runs=$((runs + 1)); \
                 case $runs in 1) echo 5;; 2) echo 6;; 3) echo 10;; *) echo 9;; esac; }\n";
    cell.write("behavior", paced);
    cell.run(Word::Point, &line).expect("the side runs");
    let record = cell.record();
    let rates = [0, 1].map(|at| of(&record, &format!("rungs.{at}.bytes_per_s")).clone());
    let counted = [10, 9].map(|seconds| 2 * ((196 << 20) - (49 << 20)) / seconds);
    assert_eq!(rates, counted.map(Value::Integer));
    let settled = of(&record, "settled.bytes_per_s");
    assert_eq!(*settled, Value::Integer(counted[0] + counted[1]));
    fs::remove_file(cell.at("record")).expect("the record goes");
    let moved = "pass_s=7\neval \"plain_$(declare -f foreign)\"\n\
                 foreign() { local sectors=$3; if [ \"$2\" = 6 ]; then \
                 [ \"$1\" = 0 ] && sectors=$((sectors + 8)) || sectors=$((sectors - 8)); fi; \
                 plain_foreign \"$1\" \"$2\" \"$sectors\"; }\n";
    cell.write("behavior", moved);
    let refusal = cell
        .run(Word::Point, &line)
        .expect_err("a drive short of its own sectors");
    assert!(refusal.contains("sectors written on"), "{refusal}");
    assert!(refusal.contains("drive1"), "{refusal}");
}

#[test]
fn a_side_counts_five_seconds_of_a_drive_and_not_of_its_queues_together() {
    let shape = "--load sequential-write --depth 2 --queues 2 --bytes 400000000";
    for (seconds, counted) in [(4, false), (5, true)] {
        let mut cell = Cell::new("measure-raw-short");
        cell.host.clock = twenty_seconds;
        cell.write("behavior", &format!("pass_s={seconds}\n"));
        let (drive, workload) = (cell.drive(0), sized(&cell, EVEN, 64));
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
        let mut cell = Cell::new("measure-raw-apart");
        cell.host.clock = twenty_seconds;
        let behavior = format!(
            "runs=0\npaced() {{ runs=$((runs + 1)); [ $runs = 1 ] && echo {slow} || echo 10; }}\n"
        );
        cell.write("behavior", &behavior);
        let drives = format!("{} {}", cell.drive(0), cell.drive(1));
        let workload = sized(&cell, EVEN, 64);
        let line = format!("{drives} {COMMON} --workload {workload} {shape}");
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
    let line = format!(
        "{} {COMMON} --size 8192 --load random-read --depth 2 --queues 1",
        cell.drive(0)
    );
    let mut slow = Cell::new("measure-raw-start-slow");
    slow.write("behavior", "sleep 0.6\n");
    slow.host.moved = |root| {
        std::thread::sleep(Duration::from_millis(400));
        moved(root)
    };
    let at = now_us().expect("the clock") + 100_000;
    let waits = line.replace(&cell.drive(0), &slow.drive(0));
    slow.run(Word::Point, &format!("{waits} --start-at-us {at}"))
        .expect("the point runs");
    let ended = now_us().expect("the clock");
    let started = of(&slow.record(), "fio_start_us").clone();
    let behind = matches!(started, Value::Integer(started) if started >= at + 400_000);
    assert!(
        behind,
        "the work ahead of the spawn counts: {started:?} for {at}"
    );
    // The 600 ms sleep distinguishes a fio_start_us timestamp at spawn from one at exit.
    let ahead = matches!(started, Value::Integer(started) if started + 600_000 <= ended);
    assert!(ahead, "fio's exit stands behind: {started:?} for {ended}");
    assert_eq!(*of(&slow.record(), "conditioned_us"), Value::Null);
    let late = now_us().expect("the clock") + 601_000_000;
    let late = format!("{line} --condition preconditioned --start-at-us {late}");
    let refusal = cell.run(Word::Point, &late).expect_err("past the limit");
    assert!(refusal.contains("behind the end of --limit-s"), "{refusal}");
    assert_eq!(cell.starts(), 0);
    let short = line.replace("--limit-s 600", "--limit-s 20");
    let soon = now_us().expect("the clock") + 1_000_000;
    for start in [format!(" --start-at-us {soon}"), String::new()] {
        let long = format!("{short} --condition preconditioned --seconds 30{start}");
        let refusal = cell
            .run(Word::Point, &long)
            .expect_err("30 s of a limit of 20");
        let reason = "--seconds 30 cannot end inside --limit-s";
        assert!(refusal.contains(reason), "{start}: {refusal}");
        assert_eq!(cell.starts(), 0, "{start}");
    }
}

#[test]
fn a_point_whose_fio_does_not_start_states_no_start_of_it() {
    let cell = Cell::new("measure-raw-unstarted");
    cell.write("behavior", "[ \"$count\" = 2 ] && chmod a-x \"$dir/fio\"\n");
    let line = format!(
        "{} {COMMON} --condition preconditioned {POINT}",
        cell.drive(0)
    );
    let refusal = cell
        .run(Word::Point, &line)
        .expect_err("no fio for the point");
    assert!(
        refusal.contains("fio ended with exit status: 126"),
        "{refusal}"
    );
    assert_eq!(cell.starts(), 2);
    let record = cell.record();
    assert_eq!(*of(&record, "fio_start_us"), Value::Null);
    assert_eq!(*of(&record, "refusal"), text(&refusal));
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
        assert_eq!(*of(&record, "condition.name"), text(condition));
        let steps = items(of(&record, "condition.steps")).iter();
        let steps: Vec<_> = steps.map(|step| of(step, "step").clone()).collect();
        let least = before + 200_000 * steps.len() as u64;
        assert!(
            matches!(end, Value::Integer(end) if end >= least),
            "{end:?} behind {} steps from {before}",
            steps.len()
        );
        steps
    };
    assert_eq!(steps("fresh"), ["discard", "fill"].map(text));
    assert_eq!(steps("preconditioned"), [text("fill")]);
}

#[test]
fn sizes_of_one_drive_whose_bytes_pass_64_bits_together_are_refused_in_the_record() {
    let mut cell = Cell::new("measure-raw-wide-bytes");
    cell.host.clock = |_, _| Duration::from_millis(1 << 40);
    let wide = "cap=$((1 << 62))\n\
                gain='0 + (span = 1 << 40) * 0 + ((1 << 62) / unit + 1) * held[numjobs] / span + 1'\n";
    cell.write("behavior", wide);
    let (drive, workload) = (cell.drive(0), workload());
    let shape = "--load random-read --depth 1 --queues 2 --rate 1000000000";
    let line = format!("{drive} {COMMON} --workload {workload} {shape}");
    let refusal = cell.run(Word::Point, &line).expect_err("bytes of no drive");
    assert!(refusal.contains("whose sum passes 64 bits"), "{refusal}");
    let record = cell.record();
    assert_eq!(*of(&record, "refusal"), text(&refusal));
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
}

#[path = "command_spdk_tests.rs"]
mod spdk;
