use std::os::unix::process::CommandExt;
use std::process::ExitStatus;
use std::time::Duration;

use super::super::super::boot_mark::MARK;
use super::super::super::drive::Drive;
use super::super::super::spdk::{
    EBS_MODEL, IN_USE, MAPPINGS, NOTICES, REFUSALS, Started, UNSTOPPED,
};
use super::*;
use crate::process::Interrupt;
use crate::restart::{Start, case_id, started_again};

const BINDER: &str = r##"#!/bin/bash
dir=${0%/*}
echo "$*" >> "$dir/binds"
echo "bind ${1#--}" >> "$dir/order"
[ -n "$LD_PRELOAD" ] && echo "$LD_PRELOAD" >> "$dir/leaked"
for held in /proc/$$/fd/*; do
  for drive in "$dir"/drive[0-9]*; do
    [ "$held" -ef "$drive" ] && echo "${1#--} ${drive##*/}" >> "$dir/inherited"
  done
done
read -r _ _ _ _ _ session _ < /proc/$$/stat
[ "$session" = $$ ] || exit 8
[ -f "$dir/binder-behavior" ] && . "$dir/binder-behavior"
while [ $# -gt 0 ]; do
  case $1 in
    --release) release=1 ;;
    --state-dir) state=$2 ;;
    --serial) serial=$2 ;;
    --kind) kind=$2 ;;
    --volume) volume=$2 ;;
  esac
  shift
done
serial=${serial:-${volume/vol-/vol}}
[ "$(stat -c %a "$state")" = 700 ] || exit 9
restore() {
  eval "$returning"
  mv "$dir/bound$minor" "$dir/sys/dev/block/259:$minor"
  mv "$dir/controller$minor" "$dir/sys/class/nvme/nvme$minor"
  ln "$dir/drive$minor" "$dir/dev/${back:-drive}$minor"
  ln -s "../dev/block/259:$minor" "$dir/sys/block/${back:-drive}$minor"
}
if [ -n "$release" ]; then
  [ -f "$state/mappings" ] || { echo "kestrike-bind: Mappings(Io(NotFound))" >&2; exit 1; }
  if [ "$lost" = refused ] || kill -0 "$(cat "$dir/fio.pid" 2> /dev/null)" 2> /dev/null; then
    echo "kestrike-bind: VfioInUse" >&2
    exit 1
  fi
  grep -qx "nvme.volume=$volume" "$state/mappings" || { echo "kestrike-bind: Volume" >&2; exit 1; }
  minor=$(cat "$state/minor")
  rm "$state/mappings"
  case $lost in
    gone) ;;
    late) (sleep 0.3; restore) > /dev/null 2>&1 & ;;
    unsynced)
      restore
      echo "kestrike-bind: Mappings(Io(Sync))" >&2
      exit 1 ;;
    *) restore ;;
  esac
  exit 0
fi
[ -e "$state/mappings" ] && { echo "kestrike-bind: AlreadyBound" >&2; exit 1; }
for block in "$dir"/sys/block/*; do
  read -r own < "$block/device/serial"
  [ "$own" = "$serial" ] || continue
  minor=${block: -1}
  flock -x -w 0.5 "$dir/drive$minor" true || { echo "kestrike-bind: identity: in-use device=drive$minor" >&2; exit 1; }
  echo "$minor" > "$state/minor"
  {
    echo "format=5"
    echo "nvme.volume=$volume"
    echo "nvme.bdf=$(cat "$block/device/address")"
    echo "nvme.nsid=$(cat "$block/nsid")"
    echo "nvme.sector_size=512"
    echo "nvme.capacity=$(stat -c %s "$dir/drive$minor")"
    echo "nvme.original_driver=nvme"
    echo "nvme.original_override="
    echo "nvme.kind=$kind"
    echo "nvme.serial=$serial"
    echo "nvme.pci=1d0f:8061"
    echo "nvme.mark=7"
  } > "$state/mappings"
  rm "$block" "$dir/dev/${block##*/}"
  mv "$dir/sys/dev/block/259:$minor" "$dir/bound$minor"
  mv "$dir/sys/class/nvme/nvme$minor" "$dir/controller$minor"
  exit 0
done
echo "kestrike-bind: identity: not-found" >&2
exit 1
"##;

const ENGINE: &str = r##"
if [[ "$*" == *--ioengine=spdk* ]]; then
  read -r _ _ _ _ _ session _ < /proc/$$/stat
  [ "$session" = $$ ] || exit 8
  echo "fio spdk" >> "$dir/order"
  echo "$(cat "$LD_PRELOAD")" >> "$dir/preload"
  printf '%s\n' "$@" > "$dir/words"
  ids=(1 2 3 4 5 6 7 8)
  [ -f "$dir/queue-ids" ] && read -ra ids < "$dir/queue-ids"
  declare -A given
  for word in "$@"; do
    case $word in
      --name=*) name=${word#*=} ;;
      --filename=*) file=${word#*=} ;;
      --numjobs=*)
        for ((each = 0; each < ${word#*=}; each++)); do
          echo "job $name: $file qid ${ids[given[$file]]}"
          given[$file]=$((given[$file] + 1))
        done ;;
    esac
  done
  cap=8
  [ -f "$dir/spdk-behavior" ] && . "$dir/spdk-behavior"
else
  name=${2#*=}
  echo "fio ${name#drive-0-}" >> "$dir/order"
fi
"##;

const REBOOT_ASKED: &str =
    "reboot the host ahead of the next bind, by a platform reset and no kexec";

const PLUGIN: &str = "an engine of SPDK v25.05.1 git sha1 44b23be: [%s, %u] kept: CC.EN or CSTS.RDY \
                      reads set behind a failed initialization";

fn seated(label: &str) -> Cell {
    let cell = Cell::new(label);
    crate::stand_in::executable(&cell.at("binder"), BINDER);
    cell.write("behavior", ENGINE);
    for (name, text) in [("plugin.so", PLUGIN), ("manifest", "kernel=made\n")] {
        cell.write(name, text);
    }
    for directory in ["run", "dev", "sys/block"] {
        fs::create_dir_all(cell.at(directory)).expect("the directory");
    }
    pages(&cell, 100_000);
    for minor in 0..2 {
        cell.fact(minor, "device/model", "Amazon EC2 NVMe Instance Storage\n");
        cell.fact(minor, "device/address", &format!("0000:31:00.{minor}\n"));
        cell.fact(minor, "device/queue_count", "9\n");
        cell.fact(minor, "device/sqsize", "127\n");
        let block = cell.at(&format!("sys/block/drive{minor}"));
        std::os::unix::fs::symlink(format!("../dev/block/259:{minor}"), block).expect("the link");
        let (drive, node) = (format!("drive{minor}"), format!("dev/drive{minor}"));
        fs::hard_link(cell.at(&drive), cell.at(&node)).expect("the node");
    }
    cell
}

fn pages(cell: &Cell, free: u64) {
    let pages = "sys/kernel/mm/hugepages/hugepages-2048kB";
    cell.write(
        &format!("{pages}/free_hugepages"),
        &format!("{}\n", free + 7),
    );
    cell.write(&format!("{pages}/resv_hugepages"), "7\n");
    for count in OUTSIDE_POOLS {
        cell.write(count, "0\n");
    }
}

const OUTSIDE_POOLS: [&str; 5] = [
    "proc/sys/vm/nr_overcommit_hugepages",
    "sys/kernel/mm/hugepages/hugepages-2048kB/nr_overcommit_hugepages",
    "sys/kernel/mm/hugepages/hugepages-2048kB/surplus_hugepages",
    "sys/kernel/mm/hugepages/hugepages-1048576kB/nr_overcommit_hugepages",
    "sys/kernel/mm/hugepages/hugepages-1048576kB/surplus_hugepages",
];

fn asked(cell: &Cell, word: Word, road: &str, line: &str) -> Asked {
    let at = |name: &str| cell.at(name).display().to_string();
    let kind = match line.contains("--kind ") {
        true => "",
        false => " --kind nvme --allow-no-iommu",
    };
    let line = format!(
        "{line} --road {road}{kind} --plugin {} --bind {} --wc-manifest {} --fio {} --record {}",
        at("plugin.so"),
        at("binder"),
        at("manifest"),
        at("fio"),
        at("record")
    );
    let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
    let mut asked = asked::read(word, &args).expect("the line reads");
    let spdk = asked.spdk.as_mut().expect("the road through SPDK");
    spdk.grace = Duration::from_millis(500);
    spdk.settle = Duration::from_secs(1);
    asked
}

fn ran(cell: &Cell, word: Word, road: &str, line: &str) -> Result<(), String> {
    done(
        &cell.host,
        word,
        &asked(cell, word, road, line),
        Instant::now(),
    )
}

fn patient(cell: &Cell, word: Word, road: &str, line: &str) -> Result<(), String> {
    let mut asked = asked(cell, word, road, line);
    asked.spdk.as_mut().expect("the road through SPDK").grace = Duration::from_secs(60);
    done(&cell.host, word, &asked, Instant::now())
}

const ALONE: &str = "KESTRIKE_TEST_MEASURE_RAW_ALONE";

fn alone(name: &str) -> bool {
    if started_again(ALONE).is_some() {
        return true;
    }
    let program = std::process::Command::new(std::env::current_exe().expect("this program"));
    crate::restart::rerun(program, module_path!(), name, ALONE);
    false
}

fn ended_within(begun: Instant, least_s: u64, most_s: u64) {
    let took = begun.elapsed();
    let (least, most) = (Duration::from_secs(least_s), Duration::from_secs(most_s));
    assert!(took >= least && took < most, "{took:?}");
}

fn lines(cell: &Cell, name: &str) -> Vec<String> {
    let text = match fs::read_to_string(cell.at(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        read => read.unwrap_or_else(|error| panic!("{name}: {error}")),
    };
    text.lines().map(str::to_owned).collect()
}

fn state_dirs(cell: &Cell) -> usize {
    fs::read_dir(cell.at("run")).expect("the directory").count()
}

fn volume(serial: &str) -> String {
    format!("vol-{}", &sha256::hex(serial.as_bytes())[..14])
}

#[test]
fn a_drive_is_named_as_no_range_of_a_split_drive_whatever_its_serial_s_digest() {
    let identity = source("kestrike/src/failover/identity.rs");
    let shape = source("kestrike/src/storage/device/shape.rs");
    for line in [
        "pub const MOST: u8 = AttachShape::NVME_OWNERS;",
        "((2..=Self::MOST).contains(&count) && index < count).then_some(Self { count, index })",
        "if name.len() != 4 + DRIVE_DIGITS + 2 || !is_volume(name) {",
        "let split = Self::new(count.wrapping_sub(b'0'), index.wrapping_sub(b'0'))?;",
    ] {
        assert!(identity.contains(line), "{line}");
    }
    let stated = |text: &str, opens: &str| {
        let behind = text.split_once(opens).expect(opens).1;
        let number = behind.split_once(';').expect(opens).0;
        number.parse::<usize>().expect(opens)
    };
    let digits = stated(&identity, "pub const DRIVE_DIGITS: usize = ");
    let most = stated(&shape, "pub(crate) const NVME_OWNERS: u8 = ");
    let ranged = |name: &str| match name.as_bytes() {
        [.., count, index] if name.len() == 4 + digits + 2 => {
            let (count, index) = (count.wrapping_sub(b'0'), index.wrapping_sub(b'0'));
            (2..=most).contains(&usize::from(count)) && index < count
        }
        _ => false,
    };
    let mut ranges = 0;
    for (serial, digest) in [
        ("SERIAL2", "6f251da0476a8e642"),
        ("SERIAL23", "8717f4c9b17736131"),
    ] {
        let whole = format!("vol-{digest}");
        ranges += usize::from(ranged(&whole[..4 + digits + 2]));
        let cell = seated("measure-raw-named");
        cell.fact(0, "device/serial", &format!("{serial}\n"));
        cell.write("sys/class/nvme/nvme0/serial", &format!("{serial}\n"));
        let drive = cell.drive(0).replace("SERIAL0", serial);
        let line = format!("{drive} {COMMON} {POINT}");
        ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
        let binds = lines(&cell, "binds");
        let mut named = binds[0].split(' ').skip_while(|word| *word != "--volume");
        let named = named.nth(1).expect("a volume");
        assert!(!ranged(named), "{named}");
        assert_eq!(named, &whole[..4 + 14], "{serial}");
    }
    assert!(
        ranges > 0,
        "no serial gives a range at {} digits",
        digits + 2
    );
}

#[test]
fn a_point_on_two_drives_binds_each_in_a_directory_and_under_a_name_of_its_own() {
    let cell = seated("measure-raw-two");
    cell.fact(1, "nsid", "7\n");
    cell.write("binder-behavior", "back=disk\n");
    let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let expected = ["bind wc-manifest"; 2].into_iter().chain(["fio spdk"]);
    let expected: Vec<&str> = expected.chain(["bind release"; 2]).collect();
    assert_eq!(lines(&cell, "order"), expected);
    let binds = lines(&cell, "binds");
    let state = |line: &str| {
        line.rsplit_once("--state-dir ")
            .map(|(_, path)| path.to_owned())
    };
    assert_ne!(state(&binds[0]), state(&binds[1]));
    let words = lines(&cell, "words");
    let given = |key: &str| -> Vec<&str> {
        let words = words.iter().filter_map(|word| word.strip_prefix(key));
        words.collect()
    };
    let drives = [
        "trtype=PCIe traddr=0000.31.00.0 ns=1",
        "trtype=PCIe traddr=0000.31.00.1 ns=7",
    ];
    assert_eq!(given("--filename="), drives);
    assert_eq!(given("--mem_size_mb="), ["513"; 2]);
    let manifest = cell.at("manifest").display().to_string();
    for (at, serial) in ["SERIAL0", "SERIAL1"].into_iter().enumerate() {
        let (volume, state) = (volume(serial), state(&binds[at]).expect("a directory"));
        let bind = format!(
            "--wc-manifest {manifest} --volume {volume} --kind nvme --serial {serial} \
             --allow-no-iommu --state-dir {state}"
        );
        assert_eq!(binds[at], bind);
        let release = format!("--release --volume {volume} --state-dir {state}");
        assert_eq!(binds[2 + at], release);
    }
    let record = cell.record();
    for (at, serial) in ["SERIAL0", "SERIAL1"].into_iter().enumerate() {
        let of = |path: &str| of(&record, &path.replace('#', &at.to_string())).clone();
        assert_eq!(of("rungs.#.serial"), text(serial));
        assert_eq!(of("rungs.#.road"), text("spdk"));
        assert_eq!(of("drives.#.spdk.volume"), text(&volume(serial)));
        let state = state(&binds[at]).expect("a directory");
        assert_eq!(of("drives.#.spdk.state_dir"), text(&state));
        assert_eq!(of("rungs.#.requests_per_s"), Value::Integer(2_000));
    }
    let plugin = sha256::hex(PLUGIN.as_bytes());
    assert_eq!(*of(&record, "spdk.plugin_sha256"), text(&plugin));
    let returned = cell.at("dev/disk0").display().to_string();
    assert_eq!(*of(&record, "drives.0.path"), text(&returned));
    assert_eq!(lines(&cell, "preload"), [PLUGIN]);
    assert!(!cell.at("leaked").exists(), "the binder saw the plugin");
    let inherited = cell.at("inherited");
    assert!(!inherited.exists(), "a bind or a release inherited a drive");
    assert_eq!(state_dirs(&cell), 0);
}

#[test]
fn drives_through_spdk_that_counted_for_unlike_times_give_no_joint_rate() {
    for (late, joint) in [(1_000, true), (2_000, false)] {
        let cell = seated("measure-raw-apart-spdk");
        cell.write("spdk-behavior", &format!("late=([1]={late})\n"));
        let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
        let ran = ran(&cell, Word::Point, "spdk", &line);
        assert_eq!(ran.is_ok(), joint, "{late}: {ran:?}");
        if let Err(why) = ran {
            let cause =
                "one drive counted 10000 ms and another 12000, so no rate is of them together";
            assert!(why.contains(cause), "{why}");
        }
        let last = lines(&cell, "order").pop();
        assert_eq!(last.as_deref(), Some("bind release"), "{late}");
    }
}

#[test]
fn an_ebs_volume_is_bound_by_its_id_and_no_serial() {
    let cell = seated("measure-raw-ebs");
    cell.fact(
        0,
        "device/model",
        "Amazon Elastic Block Store              \n",
    );
    cell.fact(0, "device/serial", "vol0123456789abcdef0\n");
    cell.write("sys/class/nvme/nvme0/serial", "vol0123456789abcdef0\n");
    let drive = cell.drive(0).replace("SERIAL0", "vol0123456789abcdef0");
    let line = format!("{drive} {COMMON} {POINT} --kind ebs");
    cell.write(OUTSIDE_POOLS[0], "1\n");
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let Value::Text(state) = of(&cell.record(), "drives.0.spdk.state_dir").clone() else {
        panic!("no directory");
    };
    let manifest = cell.at("manifest").display().to_string();
    let bind = format!(
        "--wc-manifest {manifest} --volume vol-0123456789abcdef0 --kind ebs --state-dir {state}"
    );
    assert_eq!(lines(&cell, "binds")[0], bind);
}

#[test]
fn a_model_that_ends_in_a_tab_is_another_model_than_the_ebs_volume_s() {
    let cell = seated("measure-raw-tab-model");
    cell.fact(0, "device/model", "Amazon Elastic Block Store\t   \n");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let record = cell.record();
    let model = text("Amazon Elastic Block Store\t");
    assert_eq!(*of(&record, "drives.0.spdk.model"), model);
    let own = text(&volume("SERIAL0"));
    assert_eq!(*of(&record, "drives.0.spdk.volume"), own);
}

#[test]
fn a_rung_through_spdk_names_its_queues_and_the_record_states_what_each_drive_gives() {
    let cell = seated("measure-raw-stated");
    cell.fact(1, "device/sqsize", "1023\n");
    cell.fact(1, "device/queue_count", "3\n");
    cell.write("queue-ids", "5 6\n");
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    let line = format!("{drives} --cpus 0-3 --limit-s 600 {POINT}");
    let line = line.replace("--queues 1", "--queues 2");
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let record = cell.record();
    let ids = Value::Array([5, 6].map(Value::Integer).to_vec());
    for (at, (kernel, engine, queues)) in [(128, 128, 8), (1_024, 256, 2)].into_iter().enumerate() {
        let of = |path: &str| of(&record, &path.replace('#', &at.to_string())).clone();
        assert_eq!(of("rungs.#.queue_ids"), ids);
        assert_eq!(of("rungs.#.device_in_flight"), Value::Null);
        assert_eq!(of("rungs.#.load_ahead_s"), Value::Integer(2));
        assert_eq!(of("drives.#.queue_entries"), Value::Integer(kernel));
        assert_eq!(of("drives.#.spdk.queue_entries"), Value::Integer(engine));
        assert_eq!(of("drives.#.spdk.io_queues"), Value::Integer(queues));
    }
}

#[test]
fn a_binder_s_refusal_is_told_from_a_binder_that_gives_no_answer() {
    for (said, status, refuses) in [
        (
            "identity: kind-model kind=nvme model=\"Another model\"",
            1,
            true,
        ),
        ("identity: kind-pci kind=ebs pci=1d0f:0065", 1, true),
        ("identity: namespaces count=2", 1, true),
        ("identity: namespaces count=0", 1, false),
        ("identity: kind-model kind=nvme model=unreadable", 1, false),
        ("identity: kind-pci kind=nvme pci=unreadable", 1, false),
        ("Group", 1, false),
        ("Posture", 1, false),
        ("identity: unverifiable what=rings-moving", 1, false),
        ("Wc(Kernel)", 1, false),
        ("Lock(Kind(WouldBlock))", 75, false),
        ("identity: in-use device=drive0", 1, false),
        ("identity: namespaces count=2", 75, false),
        (
            "wc manifest /kestrike-bind: identity: namespaces count=2: cut",
            1,
            false,
        ),
        (
            "wc manifest /kestrike-bind: identity: in-use device=x: cut",
            1,
            false,
        ),
        (
            "wc manifest /a\nkestrike-bind: identity: namespaces count=2",
            1,
            false,
        ),
        (
            "identity: asked again what=loops count=2\nkestrike-bind: identity: namespaces count=2",
            1,
            true,
        ),
        (
            "owner lock: an entry\nkestrike-bind: identity: in-use device=drive0",
            1,
            false,
        ),
        (
            "owner lock: an entry\nld.so: kestrike-bind: identity: namespaces count=2",
            1,
            false,
        ),
        (
            "owner lock: kept the staging entry \"mappings.tmp\" in /run/state: bytes its record's \
             proof refuses; see RB-bind-volume step 3\nkestrike-bind: identity: in-use device=drive0",
            1,
            false,
        ),
        (
            "owner lock: kept the staging entry \"mappings.tmp\" in /run/state: bytes its record's \
             proof refuses; see RB-bind-volume step 3\nkestrike-bind: identity: namespaces count=2",
            1,
            true,
        ),
        (
            "identity: kind-model kind=nvme model=\"unreadable; x\"",
            1,
            true,
        ),
    ] {
        let cell = seated("measure-raw-refuses");
        let quoted = said.replace('\'', "'\\''");
        let behavior = format!("echo 'kestrike-bind: {quoted}' >&2; exit {status}\n");
        cell.write("binder-behavior", &behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        asked.spdk.as_mut().expect("the road through SPDK").settle = Duration::from_secs(11);
        let begun = Instant::now();
        let refusal = done(&cell.host, Word::Point, &asked, begun).expect_err(said);
        let took = begun.elapsed();
        let told = said.replace('\n', "; ");
        let reason = format!("exit status: {status}: kestrike-bind: {told}");
        let (told, refused) = match refuses {
            true => ("refuses the drive", text(&reason)),
            false => ("gives no answer on the drive", Value::Null),
        };
        assert_eq!(refusal, format!("kestrike-bind {told}: {reason}"));
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.refused"), refused);
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
        let asks = lines(&cell, "binds").len();
        let in_use = said.ends_with("identity: in-use device=drive0");
        assert_eq!(asks > 1, in_use, "{said}: {asks} asks");
        assert!(asks <= 56, "{asks} asks in 11 s");
        assert!(!in_use || took >= Duration::from_secs(11), "{took:?}");
        assert_eq!(state_dirs(&cell), 0);
    }
}

#[test]
fn a_binder_s_line_that_was_cut_is_no_answer_on_the_drive() {
    let cell = seated("measure-raw-cut-answer");
    let cut = "kestrike-bind: identity: namespaces count=";
    cell.write("binder-behavior", &format!("printf '{cut}' >&2; exit 1\n"));
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a cut line");
    let expected = format!(
        "kestrike-bind gives no answer on the drive: exit status: 1: the last write is cut: {cut}"
    );
    assert_eq!(refusal, expected);
    let record = cell.record();
    assert_eq!(*of(&record, "drives.0.spdk.refused"), Value::Null);
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
}

#[test]
fn a_point_of_more_queues_than_the_drive_grants_is_refused_ahead_of_any_act() {
    for (drives, short) in [(1, 0), (2, 0), (2, 1)] {
        let cell = seated("measure-raw-queues");
        cell.fact(short, "device/queue_count", "2\n");
        let named: Vec<String> = (0..drives).map(|minor| cell.drive(minor)).collect();
        let line = format!("{} --cpus 0-3 --limit-s 600 {POINT}", named.join(" "));
        let line = line.replace("--queues 1", "--queues 2");
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a queue too many");
        let cause = "takes 2 I/O queues of a drive, and one grants 1";
        assert!(refusal.contains(cause), "{drives} drives: {refusal}");
        assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
    }
}

#[test]
fn queues_of_two_entries_serve_a_point_and_refuse_a_sweep_ahead_of_any_act() {
    let cell = seated("measure-raw-entries");
    cell.fact(0, "device/sqsize", "1\n");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let order = ["bind wc-manifest", "fio spdk", "bind release"];
    assert_eq!(lines(&cell, "order"), order);
    let entries = of(&cell.record(), "drives.0.queue_entries").clone();
    assert_eq!(entries, Value::Integer(2));
    for road in ["spdk", "both"] {
        let cell = seated("measure-raw-entries-sweep");
        cell.fact(0, "device/sqsize", "1\n");
        let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
        let refusal = ran(&cell, Word::Sweep, road, &line).expect_err("a depth limit of 1");
        let cause = "has queues of 2 entries, and a climb through SPDK takes a depth of 2 or more \
                     within three quarters of them";
        assert!(refusal.contains(cause), "{road}: {refusal}");
        assert!(
            lines(&cell, "order").is_empty() && state_dirs(&cell) == 0,
            "{road}"
        );
        assert!(!cell.at("record").exists(), "{road}");
    }
}

#[test]
fn short_memory_refuses_a_point_ahead_of_its_bind() {
    let cell = seated("measure-raw-point-memory");
    pages(&cell, 257);
    let shape = "--load random-read --size 393216 --depth 2 --queues 2 --condition fresh";
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    let line = format!("{drives} --cpus 0-3 --limit-s 600 {shape}");
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a page too few");
    let expected = "the run needs 258 free pages of 2 MiB, and the host has 257";
    assert_eq!(refusal, expected);
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
    assert!(!cell.at("record").exists());
    pages(&cell, 258);
    ran(&cell, Word::Point, "spdk", &line).expect("the pages hold the run");
    let words = lines(&cell, "words");
    let given = words
        .iter()
        .filter(|word| word.starts_with("--mem_size_mb="));
    assert_eq!(given.collect::<Vec<_>>(), ["--mem_size_mb=515"; 2]);
}

#[test]
fn pages_that_go_while_the_condition_is_made_refuse_the_point_ahead_of_its_bind() {
    let cell = seated("measure-raw-pages-go");
    let free = "sys/kernel/mm/hugepages/hugepages-2048kB/free_hugepages";
    let taken = format!("{ENGINE}[[ \"$*\" == *--ioengine=spdk* ]] || echo 7 > \"$dir/{free}\"\n");
    cell.write("behavior", &taken);
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("no page is left");
    let expected = "the run needs 257 free pages of 2 MiB, and the host has 0";
    assert_eq!(refusal, expected);
    let order = lines(&cell, "order");
    let conditioned = order.iter().all(|step| step.starts_with("fio "));
    assert!(conditioned && !order.is_empty(), "{order:?}");
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
    assert_eq!(state_dirs(&cell), 0);
}

#[test]
fn a_road_whose_manifest_or_controller_does_not_read_as_asked_is_refused_ahead_of_any_act() {
    type Edit = fn(&Cell);
    let cases: [(Edit, &str); 2] = [
        (
            |cell| fs::remove_file(cell.at("manifest")).expect("the manifest goes"),
            "--wc-manifest ",
        ),
        (
            |cell| cell.fact(0, "device/address", "traddr=10.0.0.9,trsvcid=4420\n"),
            "is at \"traddr=10.0.0.9,trsvcid=4420\", no PCI address",
        ),
    ];
    for (edit, cause) in cases {
        let cell = seated("measure-raw-inputs");
        edit(&cell);
        let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err(cause);
        assert!(refusal.contains(cause), "{refusal}");
        assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
        assert!(!cell.at("record").exists());
    }
}

#[test]
fn a_manifest_that_the_binder_refuses_by_its_owner_mode_or_place_is_refused_ahead_of_any_act() {
    use std::os::unix::fs::PermissionsExt;
    type Edit = fn(&mut Cell, &mut std::path::PathBuf);
    let cases: [(Edit, &str); 5] = [
        (
            |_, manifest| {
                let shared = fs::Permissions::from_mode(0o664);
                fs::set_permissions(manifest, shared).expect("the mode");
            },
            "can be written by its group or by others",
        ),
        (
            |_, manifest| {
                let shared = fs::Permissions::from_mode(0o646);
                fs::set_permissions(manifest, shared).expect("the mode");
            },
            "can be written by its group or by others",
        ),
        (|cell, _| cell.host.manifest_owner += 1, "is not root's own"),
        (
            |_, manifest| *manifest = "/proc/self/status".into(),
            "is on a file system of another kind than kestrike-bind reads a manifest from",
        ),
        (
            |cell, manifest| {
                let link = cell.at("link");
                std::os::unix::fs::symlink(&*manifest, &link).expect("the link");
                *manifest = link;
            },
            "is no regular file",
        ),
    ];
    for (edit, cause) in cases {
        let mut cell = seated("measure-raw-manifest");
        let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        let manifest = &mut asked.spdk.as_mut().expect("the road").manifest;
        edit(&mut cell, manifest);
        let expected = format!("--wc-manifest {manifest:?} {cause}");
        let refusal = done(&cell.host, Word::Point, &asked, Instant::now()).expect_err(cause);
        assert_eq!(refusal, expected);
        assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
        assert!(!cell.at("record").exists());
    }
}

#[test]
fn the_buffers_of_a_drawn_workload_are_sized_by_its_largest_request() {
    let cell = seated("measure-raw-drawn-memory");
    let shape = "--load random-read --depth 64 --queues 2";
    let (drive, workload) = (cell.drive(0), workload());
    let line = format!("{drive} {COMMON} --workload {workload} {shape}");
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let words = lines(&cell, "words");
    let given = words
        .iter()
        .filter(|word| word.starts_with("--mem_size_mb="));
    assert_eq!(given.collect::<Vec<_>>(), ["--mem_size_mb=542"]);
}

#[test]
fn the_kernel_s_events_bound_the_condition_and_not_the_point_through_spdk() {
    let run = |left: u64, condition: &str| {
        let cell = seated("measure-raw-spdk-events");
        cell.write("proc/sys/fs/aio-nr", &format!("{}\n", 65_536 - left));
        let line = format!("{}{condition} {COMMON} {POINT}", cell.drive(0));
        let made = ran(&cell, Word::Point, "spdk", &line);
        (made, lines(&cell, "order").is_empty())
    };
    assert_eq!(run(0, ""), (Ok(()), false));
    assert_eq!(run(32, " --condition fresh"), (Ok(()), false));
    let short = "fio takes 32 events of the kernel's asynchronous I/O, and 31 are left";
    let refused = (Err(short.to_owned()), true);
    assert_eq!(run(31, " --condition fresh"), refused);
}

#[test]
fn the_available_memory_bounds_the_condition_and_not_the_point_through_spdk() {
    let run = |condition: &str| {
        let cell = seated("measure-raw-spdk-memory");
        cell.write("proc/meminfo", "MemAvailable: 31 kB\n");
        let point = POINT.replace("--depth 2", "--depth 4");
        let line = format!("{}{condition} {COMMON} {point}", cell.drive(0));
        let made = ran(&cell, Word::Point, "spdk", &line);
        let kernel = cell.run(Word::Point, &line).err();
        (made, lines(&cell, "order").is_empty(), kernel)
    };
    let above = "fio's buffers take 16384 bytes at depth 4 on 1 queues of each drive, above 15872, \
                 half of the memory that is available";
    assert_eq!(run(""), (Ok(()), false, Some(above.to_owned())));
    let short = "fio's buffers take 4194304 bytes at depth 32 on 1 queues of each drive, above 15872, \
                 half of the memory that is available";
    let refused = (Err(short.to_owned()), true, Some(above.to_owned()));
    assert_eq!(run(" --condition fresh"), refused);
}

#[test]
fn a_command_that_may_not_run_on_processor_0_is_refused_ahead_of_any_act_through_spdk() {
    let cell = seated("measure-raw-first-processor");
    cell.write("proc/self/status", "Cpus_allowed_list:\t1-3\n");
    let shape = format!("--condition fresh --cpus 1 --limit-s 600 {POINT}");
    let line = format!("{} {shape}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("no processor 0");
    let expected = "SPDK's engine starts on processor 0, on which the command may not run";
    assert_eq!(refusal, expected);
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
    assert!(!cell.at("record").exists());
    cell.run(Word::Point, &line)
        .expect("the kernel's road takes the point");
}

#[test]
fn a_drive_that_another_program_opens_for_a_moment_is_bound_behind_it() {
    for said in [
        "identity: in-use device=drive0",
        "Identity(OpenFile(\"drive0\"))",
    ] {
        let cell = seated("measure-raw-moment");
        let moment = format!(
            "[ $(wc -l < \"$dir/binds\") -lt 3 ] && {{ echo 'kestrike-bind: {said}' >&2; exit 1; }}\n"
        );
        cell.write("binder-behavior", &moment);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        let spdk = asked.spdk.as_mut().expect("the road through SPDK");
        spdk.settle = Duration::from_secs(180);
        done(&cell.host, Word::Point, &asked, Instant::now()).expect(said);
        let order = lines(&cell, "order");
        let bind = "bind wc-manifest";
        assert_eq!(
            order,
            [bind, bind, bind, "fio spdk", "bind release"],
            "{said}"
        );
        let record = cell.record();
        assert_eq!(*of(&record, "exit"), Value::Integer(0));
        assert_eq!(*of(&record, "drives.0.spdk.bind_asks"), Value::Integer(3));
    }
}

#[test]
fn a_drive_that_stays_in_use_is_asked_for_no_longer_than_the_command_s_limit() {
    if !alone("a_drive_that_stays_in_use_is_asked_for_no_longer_than_the_command_s_limit") {
        return;
    }
    let cell = seated("measure-raw-asks");
    let busy = "echo 'kestrike-bind: identity: in-use device=drive0' >&2; exit 1\n";
    cell.write("binder-behavior", busy);
    let line = format!("{} --cpus 0 --limit-s 24 {POINT}", cell.drive(0));
    let mut asked = asked(&cell, Word::Point, "spdk", &line);
    let spdk = asked.spdk.as_mut().expect("the road through SPDK");
    spdk.settle = Duration::from_secs(60);
    let begun = Instant::now();
    let refusal = done(&cell.host, Word::Point, &asked, begun).expect_err("a drive in use");
    let expected = "kestrike-bind gives no answer on the drive: the command's 24 s leave no run of fio \
                    its 12 s behind exit status: 1: kestrike-bind: identity: in-use device=drive0";
    assert_eq!(refusal, expected);
    ended_within(begun, 12, 30);
    let asks = lines(&cell, "binds").len();
    assert!(asks <= 61, "{asks} asks in 12 s");
}

#[test]
fn a_drive_that_does_not_come_back_is_recorded_with_its_rung_and_by_what_its_bind_left() {
    for (lost, stands, directories) in [
        ("refused", "bound", 1),
        ("gone", "unheld", 0),
        ("unsynced", "kernel", 0),
    ] {
        let cell = seated("measure-raw-lost");
        cell.write("binder-behavior", &format!("lost={lost}\n"));
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a lost drive");
        let order = ["bind wc-manifest", "fio spdk", "bind release"];
        assert_eq!(lines(&cell, "order"), order, "{refusal}");
        let bound = refusal.contains("may hold a bind of the drive of serial \"SERIAL0\"");
        assert_eq!(bound, lost == "refused", "{refusal}");
        let failed = refusal.contains("failed: exit status: 1: kestrike-bind: ");
        assert_eq!(failed, lost != "gone", "{refusal}");
        let record = cell.record();
        assert_eq!(*of(&record, "exit"), Value::Integer(1));
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text(stands));
        assert_eq!(
            *of(&record, "rungs.0.requests_per_s"),
            Value::Integer(2_000)
        );
        assert_eq!(state_dirs(&cell), directories, "{lost}");
    }
}

#[test]
fn a_drive_that_comes_back_late_is_waited_for() {
    let cell = seated("measure-raw-late");
    cell.write("binder-behavior", "lost=late\n");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let mut asked = asked(&cell, Word::Point, "spdk", &line);
    asked.spdk.as_mut().expect("the road through SPDK").grace = Duration::from_secs(20);
    done(&cell.host, Word::Point, &asked, Instant::now()).expect("the drive comes back");
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
}

#[test]
fn the_queue_map_of_the_record_is_the_one_that_the_returned_drive_has() {
    let cell = seated("measure-raw-remapped");
    let swapped = "returning='map=$dir/bound$minor/mq; mv \"$map/0/cpu0\" \"$map/1/\"; \
                   mv \"$map/1/cpu1\" \"$map/0/\"'\n";
    cell.write("binder-behavior", swapped);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let pairs = [[0, 1], [1, 0]].map(|pair| Value::Array(pair.map(Value::Integer).to_vec()));
    let map = Value::Array(pairs.to_vec());
    assert_eq!(*of(&cell.record(), "drives.0.processor_queues"), map);
}

#[test]
fn each_drive_that_came_back_has_its_new_queue_map_and_each_other_has_none() {
    let swapped = "returning='map=$dir/bound$minor/mq; mv \"$map/0/cpu0\" \"$map/1/\"; \
                   mv \"$map/1/cpu1\" \"$map/0/\"'\n";
    let unlisted = "returning='[ $minor = 0 ] || rm -r \"$dir/bound$minor/mq\"'\n";
    let kept = format!(
        "{swapped}[[ \"$*\" != *{}* ]] || lost=refused\n",
        volume("SERIAL1")
    );
    let first = |pairs: [[u64; 2]; 1]| {
        let pairs = pairs.map(|pair| Value::Array(pair.map(Value::Integer).to_vec()));
        Value::Array(pairs.to_vec())
    };
    for (behavior, map, stands, cause) in [
        (kept.as_str(), first([[0, 1]]), "bound", "VfioInUse"),
        (
            unlisted,
            first([[0, 0]]),
            "kernel",
            "its queues do not read",
        ),
    ] {
        let cell = seated("measure-raw-each-map");
        cell.write("binder-behavior", behavior);
        let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err(cause);
        assert!(refusal.contains(cause), "{refusal}");
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
        assert_eq!(*of(&record, "drives.1.spdk.stands"), text(stands));
        assert_eq!(*of(&record, "drives.0.processor_queues"), map, "{cause}");
        assert_eq!(
            *of(&record, "drives.1.processor_queues"),
            Value::Null,
            "{cause}"
        );
    }
}

#[test]
fn a_drive_that_comes_back_with_another_count_of_queues_is_refused_as_changed() {
    let cell = seated("measure-raw-requeued");
    let fewer = "returning='echo 5 > \"$dir/bound$minor/device/queue_count\"'\n";
    cell.write("binder-behavior", fewer);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let begun = Instant::now();
    let refusal = patient(&cell, Word::Point, "spdk", &line);
    ended_within(begun, 0, 30);
    let refusal = refusal.expect_err("four I/O queues for eight");
    let cause = "came back changed: 8 I/O queues then, 4 now";
    assert!(refusal.contains(cause), "{refusal}");
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("unheld"));
}

#[test]
fn a_returned_drive_that_does_not_read_or_stays_locked_is_refused_by_that_cause() {
    let silent = "returning='echo > \"$dir/bound$minor/device/serial\"'\n";
    let locked = "returning='touch \"$dir/held\"\n\
                  flock -x \"$dir/drive$minor\" sh -c \"while [ -e \\\"\\$0/held\\\" ]; do sleep 0.05; done\" \
                  \"$dir\" > /dev/null 2>&1 &\n\
                  while flock -xn \"$dir/drive$minor\" true; do sleep 0.01; done'\n";
    for (behavior, cause) in [
        (silent, "device/serial\" states nothing"),
        (
            locked,
            "stays locked by another program: the wait for its return is over",
        ),
    ] {
        let cell = seated("measure-raw-unread");
        cell.write("binder-behavior", behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        asked.spdk.as_mut().expect("the road through SPDK").grace = Duration::from_secs(11);
        let begun = Instant::now();
        let refusal = done(&cell.host, Word::Point, &asked, begun).expect_err(cause);
        let took = begun.elapsed();
        assert!(took >= Duration::from_secs(11), "{took:?}");
        assert!(refusal.contains(cause), "{refusal}");
        assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("unheld"));
    }
}

#[test]
fn a_drive_that_was_let_go_gives_no_name_until_it_is_held_again() {
    let cell = seated("measure-raw-let-go");
    let link = cell.at("sys/block/drive0");
    let foreign = |from: u32| {
        for minor in from..from + 8 {
            let device = cell.at(&format!("sys/block/loop{minor}/device"));
            fs::create_dir_all(device).expect("a device of another kind");
        }
    };
    fs::remove_file(&link).expect("the link goes");
    foreign(0);
    std::os::unix::fs::symlink("../dev/block/259:0", &link).expect("the link");
    foreign(8);
    let (path, end) = (cell.at("drive0"), Instant::now() + Duration::from_secs(60));
    let path = path.display().to_string();
    let end = (end, "the limit");
    let mut drive = Drive::marked(&cell.host, &path, "SERIAL0", end).expect("the drive");
    let names = |drive: &Drive| fs::canonicalize(drive.word()?).map_err(|error| error.to_string());
    assert_eq!(names(&drive), Ok(cell.at("drive0")));
    let first = drive.controller().expect("the controller");
    drive.let_go();
    let let_go = format!("the command let go of {path:?}");
    assert_eq!(drive.word(), Err(let_go));
    let back = drive.retake(&cell.host, &first, end.0);
    back.expect("the drive stands among devices with no address");
    assert_eq!(names(&drive), Ok(cell.at("dev/drive0")));
}

#[test]
fn a_returned_drive_of_another_size_or_write_cache_is_not_held_again() {
    if !alone("a_returned_drive_of_another_size_or_write_cache_is_not_held_again") {
        return;
    }
    let cached = "returning='echo \"write back\" > \"$dir/bound$minor/queue/write_cache\"'\n";
    let halved = "returning='truncate -s 1073741824 \"$dir/drive$minor\"'\n";
    for (behavior, now) in [
        (cached, "write_cache: \"write back\""),
        (halved, "of 1073741824 now"),
    ] {
        let cell = seated("measure-raw-changed");
        cell.write("binder-behavior", behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let begun = Instant::now();
        let refusal = patient(&cell, Word::Point, "spdk", &line).expect_err(now);
        ended_within(begun, 0, 30);
        let record = cell.record();
        assert_eq!(*of(&record, "exit"), Value::Integer(1));
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("unheld"));
        let named = refusal.contains("came back changed") && refusal.contains(now);
        assert!(named, "{refusal}");
    }
}

#[test]
fn a_limit_that_passes_in_the_last_release_fails_the_command_and_keeps_its_rung() {
    if !alone("a_limit_that_passes_in_the_last_release_fails_the_command_and_keeps_its_rung") {
        return;
    }
    let cell = seated("measure-raw-release-limit");
    cell.write("binder-behavior", "[ \"$1\" = --release ] && sleep 24.5\n");
    let line = format!("{} --cpus 0 --limit-s 24 {POINT}", cell.drive(0));
    let begun = Instant::now();
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("the limit");
    assert_eq!(refusal, "the command reached its 24 s");
    ended_within(begun, 24, 60);
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
    assert_eq!(items(of(&record, "rungs")).len(), 1);
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
    let last = lines(&cell, "order").pop();
    assert_eq!(last.as_deref(), Some("bind release"));
}

#[test]
fn a_drive_with_no_block_device_is_refused_as_absent_ahead_of_any_act() {
    let cell = seated("measure-raw-absent");
    fs::remove_file(cell.at("drive0")).expect("the node goes");
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("an absent drive");
    let absent = format!("{:?} does not open: No such file", cell.at("drive0"));
    assert!(refusal.starts_with(&absent), "{refusal}");
    assert!(lines(&cell, "order").is_empty() && !cell.at("record").exists());
}

#[test]
fn a_drive_whose_serial_opens_with_a_space_is_refused_under_a_mark_without_it() {
    let cell = seated("measure-raw-led-serial");
    cell.fact(0, "device/serial", " SERIAL0\n");
    cell.write("sys/class/nvme/nvme0/serial", " SERIAL0\n");
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("another serial");
    let named = "is the drive of serial \" SERIAL0\", and --drive names \"SERIAL0\"";
    assert!(refusal.ends_with(named), "{refusal}");
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
    assert!(!cell.at("record").exists());
}

#[test]
fn a_serial_that_the_binder_s_grammar_refuses_is_refused_ahead_of_any_act() {
    for serial in [
        "SER IAL0",
        " SERIAL0",
        "SER\tIAL0",
        "SERIAL=0",
        "SERIAL0123456789ABCDE",
    ] {
        let cell = seated("measure-raw-serial-grammar");
        cell.fact(0, "device/serial", &format!("{serial}\n"));
        cell.write("sys/class/nvme/nvme0/serial", &format!("{serial}\n"));
        let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        asked.drives[0].1 = serial.to_owned();
        let refusal = done(&cell.host, Word::Point, &asked, Instant::now()).expect_err(serial);
        let expected = format!(
            "kestrike-bind takes no serial {serial:?}: a serial has 1 to 20 characters from ! to ~ \
             and no ="
        );
        assert_eq!(refusal, expected);
        assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
        assert!(!cell.at("record").exists());
    }
}

const LIMITED: &str = "KESTRIKE_TEST_MEASURE_RAW_LIMITED";

#[test]
fn the_host_s_limits_on_a_file_s_size_and_on_open_files_are_the_soft_ones() {
    let name = "the_host_s_limits_on_a_file_s_size_and_on_open_files_are_the_soft_ones";
    if started_again(LIMITED).is_some() {
        let host = Host::own();
        let limit = (host.file_size)().expect("the limit reads");
        assert_eq!(limit, 1 << 30);
        let files = (host.files)(&host.root).expect("the limit reads");
        assert_eq!(files, 77);
        return;
    }
    let lowered = "set +o posix; ulimit -S -f 1048576 && ulimit -S -n 77 && exec \"$0\" \"$@\"";
    let mut role = std::process::Command::new("/bin/bash");
    role.args(["-c", lowered]);
    role.arg(std::env::current_exe().expect("this program"));
    role.args([&case_id(module_path!(), name), "--exact", "--nocapture"]);
    let start = Start::of(&mut role, LIMITED);
    let output = role.output().expect("the role runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{:?}: {said}", output.status);
    start.expect_taken();
}

const DEAF: &str = "trap 'echo INT >> \"$dir/signals\"' INT\n\
                    trap 'echo other >> \"$dir/signals\"' TERM HUP QUIT\n\
                    ( trap 'echo group >> \"$dir/signals\"' INT; sleep 60 & wait ) > /dev/null 2>&1 &\n\
                    sleep 60 2> /dev/null & for turn in 1 2 3; do wait; done\n";
const OBEYING: &str = "trap 'echo INT >> \"$dir/signals\"; exit 128' INT\n\
                       trap 'echo other >> \"$dir/signals\"' TERM HUP QUIT\n\
                       ( trap 'echo group >> \"$dir/signals\"' INT; sleep 60 & wait ) > /dev/null 2>&1 &\n\
                       echo > \"$dir/ready\"\n[ ! -f \"$dir/stop\" ] || kill -TERM $PPID\n\
                       sleep 60 2> /dev/null & for turn in 1 2 3; do wait; done\n";

struct Deaf(i32);

impl Drop for Deaf {
    fn drop(&mut self) {
        let mut status = 0;
        // SAFETY: `status` is writable storage for the `c_int` that `waitpid` writes. An answer of 0
        // shows that `self.0` is an unreaped child, so `-self.0` names that stand-in's own group.
        unsafe {
            if libc::waitpid(self.0, &mut status, libc::WNOHANG) == 0 {
                libc::kill(-self.0, libc::SIGKILL);
                libc::waitpid(self.0, &mut status, 0);
            }
        }
    }
}

#[test]
fn the_limit_ends_fio_by_one_sigint_and_the_drive_goes_back() {
    if !alone("the_limit_ends_fio_by_one_sigint_and_the_drive_goes_back") {
        return;
    }
    let cell = seated("measure-raw-obeys");
    cell.write("spdk-behavior", OBEYING);
    let line = format!("{} --cpus 0 --limit-s 24 {POINT}", cell.drive(0));
    let begun = Instant::now();
    let refusal = patient(&cell, Word::Point, "spdk", &line).expect_err("a run past the limit");
    assert_eq!(
        refusal,
        "the command reached its 24 s, and SIGINT ended fio"
    );
    ended_within(begun, 24, 40);
    assert_eq!(lines(&cell, "signals"), ["INT"]);
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
    assert_eq!(*of(&cell.record(), "spdk.overstayed_fio"), Value::Null);
    assert_eq!(*of(&cell.record(), "spdk.fio_unstopped"), Value::Null);
    assert_eq!(state_dirs(&cell), 0);
}

#[test]
fn an_fio_that_overstays_is_left_running_on_its_bound_drive() {
    if !alone("an_fio_that_overstays_is_left_running_on_its_bound_drive") {
        return;
    }
    let cell = seated("measure-raw-overstays");
    cell.write("spdk-behavior", DEAF);
    let line = format!("{} --cpus 0 --limit-s 24 {POINT}", cell.drive(0));
    let begun = Instant::now();
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a run past the limit");
    let id = lines(&cell, "fio.pid")[0].parse::<i32>().expect("an id");
    let _deaf = Deaf(id);
    let state = crate::process::leader_left_within(
        id.cast_unsigned(),
        Duration::from_millis(200),
        crate::process::POLL,
        &|| false,
    );
    assert_eq!(state.expect("fio's state"), crate::process::Leader::Running);
    assert_eq!(lines(&cell, "signals"), ["INT"]);
    let expected = format!(
        "the command reached its 24 s, and SIGINT did not end fio in 500ms; fio may run as process \
         {id} on its bound drives: {REBOOT_ASKED}"
    );
    assert_eq!(refusal, expected);
    ended_within(begun, 24, 40);
    assert_eq!(lines(&cell, "binds").len(), 1, "no release");
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
    assert_eq!(
        *of(&record, "spdk.overstayed_fio"),
        Value::Integer(id as u64)
    );
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
    assert_eq!(state_dirs(&cell), 1);
}

const NEXT_BOOT: &str = "9f8e7d6c-5b4a-4392-8170-6f5e4d3c2b1a\n";

#[test]
fn an_fio_with_no_seen_stop_keeps_later_commands_off_the_host_until_its_next_boot() {
    if !alone("an_fio_with_no_seen_stop_keeps_later_commands_off_the_host_until_its_next_boot") {
        return;
    }
    for (behavior, limit) in [
        (DEAF, 24),
        ("kill -KILL $$\n", 600),
        ("echo 'failed to start' >&2\n", 600),
    ] {
        let cell = seated("measure-raw-marked");
        cell.write("spdk-behavior", behavior);
        let named = |minor| {
            let drive = cell.at(&format!("dev/drive{minor}"));
            format!("--drive {}=SERIAL{minor} --cpus 0", drive.display())
        };
        let line = |minor, limit| format!("{} --limit-s {limit} {POINT}", named(minor));
        let begun = Instant::now();
        ran(&cell, Word::Point, "spdk", &line(0, limit)).expect_err("no stop is seen");
        let _deaf = (behavior == DEAF)
            .then(|| Deaf(lines(&cell, "fio.pid")[0].parse().expect("fio's process")));
        if behavior == DEAF {
            ended_within(begun, 24, 40);
        }
        let record = cell.record();
        assert_eq!(*of(&record, "spdk.mark_unwritten"), Value::Null);
        let Value::Text(state) = of(&record, "drives.0.spdk.state_dir") else {
            panic!("no directory: {record:?}");
        };
        let mark = Path::new(state).join(MARK);
        let marked = fs::read_to_string(&mark).expect("the mark");
        assert_eq!(marked, BOOT.trim_end());
        fs::remove_file(cell.at("record")).expect("the record goes");
        cell.write("spdk-behavior", "");
        let order = lines(&cell, "order");
        let expected = format!(
            "{mark:?} holds this boot's ID: fio of an earlier run was not seen to stop, so a drive \
             can still write to this host's memory: {REBOOT_ASKED}"
        );
        assert!(!cell.at("dev/drive0").exists(), "the bound drive");
        let sweep = format!("{} --limit-s 600 --condition fresh", named(0));
        for (word, road, line) in [
            (Word::Point, "spdk", line(1, 600)),
            (Word::Point, "spdk", line(0, 600)),
            (Word::Sweep, "both", sweep),
        ] {
            let refusal = ran(&cell, word, road, &line).expect_err("the same boot");
            assert_eq!(refusal, expected, "{road}: {line}");
            assert_eq!(lines(&cell, "order"), order);
            assert!(!cell.at("record").exists() && state_dirs(&cell) == 1);
        }
        cell.write("proc/sys/kernel/random/boot_id", NEXT_BOOT);
        ran(&cell, Word::Point, "spdk", &line(1, 600)).expect("another boot");
    }
}

#[test]
fn a_mark_that_is_not_written_is_said_in_the_record_and_in_the_exit_s_text() {
    let cell = seated("measure-raw-unwritten");
    let taken = format!(
        "for each in \"$dir\"/run/*; do mkdir \"$each/{MARK}\"; done\necho 'failed to start' >&2\n"
    );
    cell.write("spdk-behavior", &taken);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("no stop is seen");
    let record = cell.record();
    let Value::Text(state) = of(&record, "drives.0.spdk.state_dir") else {
        panic!("no directory: {record:?}");
    };
    let unwritten = format!(
        "{:?}, by which a later command refuses this host, is not written: File exists (os error 17)",
        Path::new(state).join(MARK)
    );
    assert_eq!(*of(&record, "spdk.mark_unwritten"), text(&unwritten));
    let told = format!("{REBOOT_ASKED}; {unwritten}");
    assert!(refusal.ends_with(&told), "{refusal}");
}

#[test]
fn a_mark_that_does_not_read_refuses_the_command_and_an_entry_that_holds_none_does_not() {
    type Edit = fn(&Cell);
    let other = "run/kestrike-measure-raw-7-vol-0";
    let cases: [(Edit, Option<&str>); 6] = [
        (
            |cell| cell.write(&format!("run/kestrike-measure-raw-7-vol-0/{MARK}"), ""),
            Some("cell-unstopped\" holds no boot's ID: "),
        ),
        (
            |cell| {
                let mark = cell.at(&format!("run/kestrike-measure-raw-7-vol-0/{MARK}"));
                fs::create_dir_all(mark).expect("a directory");
            },
            Some("cell-unstopped\" holds no boot's ID: "),
        ),
        (
            |cell| fs::remove_dir(cell.at("run")).expect("the directory goes"),
            Some("run\" does not read: No such file or directory"),
        ),
        (
            |cell| {
                let mark = format!("run/kestrike-measure-raw-7-vol-0/{MARK}");
                cell.write(&mark, NEXT_BOOT.trim_end());
            },
            None,
        ),
        (
            |cell| cell.write("run/kestrike-measure-raw-7.json", "{}"),
            None,
        ),
        (
            |cell| cell.write(&format!("run/another-program/{MARK}"), BOOT.trim_end()),
            None,
        ),
    ];
    for (edit, refused) in cases {
        let cell = seated("measure-raw-mark-read");
        edit(&cell);
        let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
        let made = ran(&cell, Word::Point, "spdk", &line);
        let Some(cause) = refused else {
            made.expect("no mark of this boot");
            continue;
        };
        let refusal = made.expect_err(cause);
        assert!(refusal.contains(cause), "{refusal}");
        assert!(lines(&cell, "order").is_empty() && !cell.at("record").exists());
        let left = cell.at("run").exists().then(|| state_dirs(&cell));
        assert_eq!(left, cell.at(other).exists().then_some(1));
    }
}

#[test]
fn a_mark_that_another_command_leaves_during_the_condition_keeps_the_drive_from_its_bind() {
    let cell = seated("measure-raw-mark-later");
    let other = "$dir/run/kestrike-measure-raw-7-vol-0";
    let marked = format!(
        "{ENGINE}mkdir -p \"{other}\"; printf %s {} > \"{other}/{MARK}\"\n",
        BOOT.trim_end()
    );
    cell.write("behavior", &marked);
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("another command's mark");
    assert!(
        refusal.contains("cell-unstopped\" holds this boot's ID"),
        "{refusal}"
    );
    let order = lines(&cell, "order");
    assert_eq!(order, ["fio discard", "fio fill"]);
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
}

#[test]
fn a_run_s_own_bound_and_a_signal_to_the_command_each_send_one_sigint() {
    let line = |cell: &Cell| format!("{} --cpus 0 --limit-s 600 {POINT}", cell.drive(0));
    let cell = seated("measure-raw-own-bound");
    let mut asked = asked(&cell, Word::Point, "spdk", &line(&cell));
    asked.spdk.as_mut().expect("the road through SPDK").grace = Duration::from_secs(60);
    let end = Instant::now() + Duration::from_secs(600);
    let command = admitted(&cell.host, Word::Point, &asked, end).expect("the command is admitted");
    let point = asked.point.expect("a point");
    let jobs = command.jobs(Road::Spdk, point, RUNG_S).expect("the jobs");
    let own = (
        Duration::from_secs(42),
        "a run of fio reached its 42 s".to_owned(),
    );
    assert_eq!(allowed(&asked, end, &jobs), Ok(own));
    drop(command);
    cell.write("spdk-behavior", OBEYING);
    for (signal, limit, cause) in [
        (None, Duration::from_secs(10), "the bound"),
        (Some(15), Duration::from_secs(600), "signal 15 arrived"),
    ] {
        for left in ["signals", "ready"] {
            let _ = fs::remove_file(cell.at(left));
        }
        let interrupt = Interrupt::new();
        let drive = cell.at("drive0").display().to_string();
        let mut drives = [
            Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive"),
        ];
        let spdk = asked.spdk.as_ref().expect("the road through SPDK");
        let mut seats =
            Seats::admitted(&cell.host, spdk, &drives, end, &interrupt).expect("the seat");
        let stop = std::thread::scope(|scope| {
            scope.spawn(|| {
                let Some(signal) = signal else { return };
                let cutoff = Instant::now() + Duration::from_secs(20);
                while !cell.at("ready").exists() && Instant::now() < cutoff {
                    std::thread::sleep(Duration::from_millis(5));
                }
                interrupt.record(signal);
            });
            let bound = || Ok((limit, "the bound".to_owned()));
            seats.run(&mut drives, &asked.fio, &jobs, 8192, bound)
        });
        let expected = format!("{cause}, and SIGINT ended fio");
        assert_eq!(stop.map(drop), Err(Stop::Failed(expected)));
        assert_eq!(lines(&cell, "signals"), ["INT"], "{cause}");
        seats.release(&mut drives).expect("the drive goes back");
    }
}

const SIGNALED: &str = "KESTRIKE_TEST_MEASURE_RAW_SIGNALED";

#[test]
fn a_sigterm_of_the_command_sends_fio_one_sigint_through_the_command_s_own_handlers() {
    let name = "a_sigterm_of_the_command_sends_fio_one_sigint_through_the_command_s_own_handlers";
    if started_again(SIGNALED).is_some() {
        process::install_handlers().expect("the handlers stand");
        let cell = seated("measure-raw-signaled");
        cell.write("spdk-behavior", OBEYING);
        cell.write("stop", "");
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = patient(&cell, Word::Point, "spdk", &line).expect_err("a signal");
        assert_eq!(refusal, "signal 15 arrived, and SIGINT ended fio");
        assert_eq!(lines(&cell, "signals"), ["INT"]);
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
        assert!(items(of(&record, "rungs")).is_empty());
        return;
    }
    let mut role = std::process::Command::new(std::env::current_exe().expect("this program"));
    role.args([&case_id(module_path!(), name), "--exact", "--nocapture"]);
    let start = Start::of(&mut role, SIGNALED);
    let output = role.output().expect("the role runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{:?}: {said}", output.status);
    start.expect_taken();
}

#[test]
fn the_case_of_the_limit_s_one_sigint_passes_where_the_command_s_caller_ignores_sigint() {
    let name = "the_limit_ends_fio_by_one_sigint_and_the_drive_goes_back";
    crate::restart::passes_under(module_path!(), name, &["--ignore-signal=INT"]);
}

#[test]
fn pages_that_go_during_the_bind_keep_fio_from_the_drive_and_the_drive_goes_back() {
    let cell = seated("measure-raw-pages-bind");
    let free = "sys/kernel/mm/hugepages/hugepages-2048kB/free_hugepages";
    let taken = format!("[ \"$1\" = --release ] || echo 263 > \"$dir/{free}\"\n");
    cell.write("binder-behavior", &taken);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a page short");
    let expected = "the run needs 257 free pages of 2 MiB, and the host has 256";
    assert_eq!(refusal, expected);
    assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "bind release"]);
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
    assert_eq!(state_dirs(&cell), 0);
}

#[test]
fn a_host_with_hugepages_outside_its_pools_is_refused_ahead_of_any_act() {
    for (count, held) in OUTSIDE_POOLS
        .iter()
        .flat_map(|count| [(count, "1\n"), (count, "")])
    {
        let cell = seated("measure-raw-pools");
        cell.write(count, held);
        let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err(count);
        assert!(refusal.contains(count), "{count}: {refusal}");
        assert!(lines(&cell, "order").is_empty(), "{count}");
        assert_eq!(state_dirs(&cell), 0, "{count}");
    }
    let cell = seated("measure-raw-no-pools");
    let sizes = cell.at("sys/kernel/mm/hugepages");
    fs::remove_dir_all(&sizes).expect("the sizes go");
    fs::create_dir(&sizes).expect("an empty listing");
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("no size is listed");
    assert!(
        refusal.contains("hugepages-2048kB/nr_overcommit_hugepages"),
        "{refusal}"
    );
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
}

#[test]
fn a_pool_that_opens_while_the_binder_runs_keeps_fio_from_the_drive() {
    let cell = seated("measure-raw-pool-opens");
    let opens = format!(
        "[ $1 = --release ] || echo 1 > \"$dir/{}\"\n",
        OUTSIDE_POOLS[0]
    );
    cell.write("binder-behavior", &opens);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a pool that can grow");
    let expected = format!("--allow-no-iommu: {} reads 1 and not 0", OUTSIDE_POOLS[0]);
    assert_eq!(refusal, expected);
    assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "bind release"]);
    assert_eq!(state_dirs(&cell), 0);
}

#[test]
fn no_bind_is_asked_again_once_the_command_has_to_end() {
    let cell = seated("measure-raw-asks-end");
    let in_use = "echo 'kestrike-bind: identity: in-use device=drive0' >&2; exit 1\n";
    cell.write("binder-behavior", in_use);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let asked = asked(&cell, Word::Point, "spdk", &line);
    let end = Instant::now() + Duration::from_secs(60);
    let drive = cell.at("drive0").display().to_string();
    let mut drives =
        [Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive")];
    let interrupt = Interrupt::new();
    let spdk = asked.spdk.as_ref().expect("the road through SPDK");
    let mut seats = Seats::admitted(&cell.host, spdk, &drives, end, &interrupt).expect("the seat");
    let half_a_pause = Duration::from_millis(100);
    let allowed = || {
        let first = fs::metadata(cell.at("binds")).and_then(|asks| asks.modified());
        match first.map(|first| first.elapsed().unwrap_or_default() >= half_a_pause) {
            Ok(true) => Err("the end".to_owned()),
            _ => Ok((Duration::from_secs(60), "the bound".to_owned())),
        }
    };
    let ended = seats.run(&mut drives, "fio", &[], 0, allowed);
    let ended = String::from(ended.expect_err("a drive in use"));
    assert!(
        ended.contains("the end behind exit status: 1: kestrike-bind: identity: in-use"),
        "{ended}"
    );
    assert_eq!(lines(&cell, "binds").len(), 1);
}

#[test]
fn a_file_size_limit_under_the_room_of_a_standard_error_is_refused_ahead_of_any_act() {
    let mut cell = seated("measure-raw-file-limit");
    cell.host.file_size = || Ok(1_048_576);
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a low limit");
    let expected = "the soft limit on a file's size is 1048576 bytes, under the 1048577 that the \
                    standard error of fio or of kestrike-bind may take";
    assert_eq!(refusal, expected);
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
    assert!(!cell.at("record").exists());
    cell.host.file_size = || Ok(1_048_577);
    ran(&cell, Word::Point, "spdk", &line).expect("the limit holds the room");
}

#[test]
fn the_standard_error_of_kestrike_bind_and_of_fio_has_its_room_ahead_of_their_start() {
    let cell = seated("measure-raw-room");
    let noted = "stat -L -c '%b %B' /dev/stderr >> \"$dir/rooms\"\n";
    cell.write("binder-behavior", noted);
    cell.write("spdk-behavior", noted);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let rooms = lines(&cell, "rooms");
    assert_eq!(rooms.len(), 3, "a bind, fio and a release: {rooms:?}");
    for room in rooms {
        let figures = room.split(' ').map(|figure| figure.parse::<u64>());
        let figures: Vec<u64> = figures.collect::<Result<_, _>>().expect("two counts");
        let [blocks, unit] = figures[..] else {
            panic!("two counts: {room}");
        };
        assert!(blocks * unit >= 1_048_577, "{room}");
    }
}

#[test]
fn a_start_whose_standard_error_gets_no_room_is_refused() {
    let cell = seated("measure-raw-no-room");
    let mark = cell.at("started");
    let mut program = std::process::Command::new("/bin/sh");
    program.args(["-c", ": > \"$0\""]).arg(&mark);
    let refused = Started::new(program, &cell.at("run"), "fio", 0).err();
    let refusal = refused.expect("no room of no bytes");
    let cause = "fio does not start: its standard error has no room of 0 bytes: ";
    assert!(refusal.starts_with(cause), "{refusal}");
    let cutoff = Instant::now() + Duration::from_secs(1);
    while Instant::now() < cutoff && !mark.exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!mark.exists(), "the program started");
}

#[test]
fn an_fio_whose_exit_does_not_show_the_drive_stopped_leaves_it_bound() {
    if !alone("an_fio_whose_exit_does_not_show_the_drive_stopped_leaves_it_bound") {
        return;
    }
    let ended = |status: u8| format!("fio ended with exit status: {status}");
    let says = |line: &str, status| {
        (
            format!("echo 'x: {line} y' >&2; exit {status}\n"),
            ended(status),
        )
    };
    let row = |line: &str, status| {
        let (behavior, cause) = says(line, status);
        (behavior, cause, format!("x: {line} y"))
    };
    let stopped = "trap 'echo \"did not shutdown within 10000 milliseconds\" >&2; exit 128' INT\n\
                   sleep 60 & wait; wait\n";
    let filled = "head -c 1048577 /dev/zero >&2\n";
    let cut = "set +o posix\nulimit -S -f 2\nprintf '%03000d\\n' 0 >&2\n\
               echo 'did not shutdown within 10 milliseconds' >&2; exit 1\n";
    let second = "nvme_ctrlr.c:1281:nvme_ctrlr_shutdown_poll_async: *ERROR*: [0000:31:00.1, 0] did not \
                  shutdown within 10000 milliseconds";
    let long = format!("failed to start{}", "y".repeat(600));
    for (behavior, cause, line) in [
        row("failed to start", 128),
        row("did not shutdown within", 1),
        row("Failed to write CC.SHN", 0),
        row("Failed to read the CC register", 0),
        row("Failed to read the CSTS register", 0),
        row("is still attached at shutdown", 1),
        row("kept: CC.EN or CSTS.RDY reads set", 0),
        (
            filled.to_owned(),
            ended(0),
            "the file is longer than 1048576 bytes".to_owned(),
        ),
        (
            cut.to_owned(),
            ended(1),
            format!("the last write is cut: {}", "0".repeat(512)),
        ),
        (
            format!("echo 'a notice' >&2; echo '{second}' >&2; echo 'x failed to start' >&2\n"),
            ended(0),
            second.to_owned(),
        ),
        (
            format!("echo '{long}' >&2\n"),
            ended(0),
            long[..512].to_owned(),
        ),
        (
            stopped.to_owned(),
            "the command reached its 24 s, and SIGINT ended fio".to_owned(),
            "did not shutdown within 10000 milliseconds".to_owned(),
        ),
    ] {
        let cell = seated("measure-raw-unstopped");
        cell.write("spdk-behavior", &behavior);
        let cut = behavior == stopped;
        let limit = if cut { 24 } else { 600 };
        let asked = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let begun = Instant::now();
        let refusal = patient(&cell, Word::Point, "spdk", &asked).expect_err(&line);
        let expected = format!(
            "{cause}; its standard error reads {line:?}, so its drives stay bound: {REBOOT_ASKED}"
        );
        assert_eq!(refusal, expected);
        if cut {
            ended_within(begun, 24, 40);
        }
        assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "fio spdk"]);
        let record = cell.record();
        assert!(items(of(&record, "rungs")).is_empty());
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
        assert_eq!(*of(&record, "spdk.fio_unstopped"), text(&line));
        assert_eq!(state_dirs(&cell), 1);
    }
}

#[test]
fn a_drive_in_use_behind_the_binder_s_notice_of_a_kept_staging_entry_is_asked_for_again() {
    let cell = seated("measure-raw-kept-notice");
    let said = "kestrike-bind: owner lock: kept the staging entry \"mappings.tmp\" in /run/kb: bytes \
                its record's proof refuses; see RB-bind-volume step 3\n\
                kestrike-bind: identity: in-use device=drive0\n";
    cell.write("said", said);
    let moment = "[ $(wc -l < \"$dir/binds\") -lt 3 ] && { cat \"$dir/said\" >&2; exit 1; }\n";
    cell.write("binder-behavior", moment);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let mut asked = asked(&cell, Word::Point, "spdk", &line);
    asked.spdk.as_mut().expect("the road through SPDK").settle = Duration::from_secs(180);
    let made = done(&cell.host, Word::Point, &asked, Instant::now());
    made.expect("the drive is bound behind the notice");
    let bind = "bind wc-manifest";
    let order = [bind, bind, bind, "fio spdk", "bind release"];
    assert_eq!(lines(&cell, "order"), order);
    let asks = of(&cell.record(), "drives.0.spdk.bind_asks").clone();
    assert_eq!(asks, Value::Integer(3));
}

#[test]
fn a_run_behind_a_release_that_failed_starts_no_bind_and_no_fio() {
    refused_behind("lost=refused\n", "VfioInUse", "bound");
}

#[test]
fn a_run_behind_a_drive_that_did_not_come_back_starts_no_bind_and_no_fio() {
    refused_behind("lost=gone\n", "cannot hold it again", "unheld");
}

fn refused_behind(behavior: &str, cause: &str, stands: &str) {
    let cell = seated("measure-raw-unreleased");
    cell.write("binder-behavior", behavior);
    let line = format!("{} --cpus 0 --limit-s 600 {POINT}", cell.drive(0));
    let asked = asked(&cell, Word::Point, "spdk", &line);
    let end = Instant::now() + Duration::from_secs(600);
    let command = admitted(&cell.host, Word::Point, &asked, end).expect("admission");
    let point = asked.point.expect("a point");
    let jobs = command.jobs(Road::Spdk, point, RUNG_S).expect("the jobs");
    drop(command);
    let drive = cell.at("drive0").display().to_string();
    let mut drives =
        [Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive")];
    let interrupt = Interrupt::new();
    let spdk = asked.spdk.as_ref().expect("the road through SPDK");
    let mut seats = Seats::admitted(&cell.host, spdk, &drives, end, &interrupt).expect("the seat");
    let bound = || Ok((Duration::from_secs(60), "the bound".to_owned()));
    let first = seats.run(&mut drives, &asked.fio, &jobs, 8192, bound);
    first.expect("the first run");
    let unreleased = seats
        .release(&mut drives)
        .expect_err("a release that fails");
    assert!(unreleased.contains(cause), "{unreleased}");
    let (ran, state) = (lines(&cell, "order"), seats.drive_text(0));
    let stood = format!("\"stands\": \"{stands}\"");
    assert!(state.contains(&stood), "{state}");
    let second = seats.run(&mut drives, &asked.fio, &jobs, 8192, bound);
    let second = String::from(second.expect_err("no further run"));
    assert!(
        second.starts_with("an earlier act left a drive"),
        "{second}"
    );
    assert_eq!(lines(&cell, "order"), ran);
    assert_eq!(seats.drive_text(0), state);
}

#[test]
fn a_plugin_of_another_spdk_than_the_pinned_one_is_refused_ahead_of_any_act() {
    let install = include_str!("../../../../../spdk-sys/native/install.sh");
    let pinned = install
        .lines()
        .find_map(|line| line.strip_prefix("SPDK_COMMIT="));
    let stated = "44b23be";
    assert!(PLUGIN.contains(&format!("git sha1 {stated}:")));
    assert!(pinned.expect("the pin").starts_with(stated));
    let cell = seated("measure-raw-other-plugin");
    cell.write("plugin.so", "an engine of SPDK v25.09 git sha1 0123abc");
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("another SPDK");
    let held = "it holds no text \"SPDK v25.05.1 git sha1 44b23be\"";
    assert!(refusal.ends_with(held), "{refusal}");
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
}

#[test]
fn a_plugin_built_without_the_repository_s_patches_is_refused_ahead_of_any_act() {
    let version = "an engine of SPDK v25.05.1 git sha1 44b23be";
    let line = "[%s, %u] kept: CC.EN or CSTS.RDY reads set behind a failed initialization";
    let cell = seated("measure-raw-unpatched-plugin");
    cell.write("plugin.so", version);
    let point = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &point).expect_err("an unpatched plugin");
    let held = "it holds no text \"kept: CC.EN or CSTS.RDY reads set\", so it was built without \
                the repository's patches of SPDK";
    assert!(refusal.ends_with(held), "{refusal}");
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
    assert!(!cell.at("record").exists());
    cell.write("plugin.so", &format!("{version}\n{line}\n"));
    ran(&cell, Word::Point, "spdk", &point).expect("a plugin with both texts is taken");
    let last = lines(&cell, "order").pop();
    assert_eq!(last.as_deref(), Some("bind release"));
}

#[test]
fn an_fio_that_a_signal_ends_leaves_its_drive_bound() {
    if !alone("an_fio_that_a_signal_ends_leaves_its_drive_bound") {
        return;
    }
    let within = "trap 'kill -KILL $$' INT\nsleep 60 & wait; wait\n";
    for (behavior, cause, limit) in [
        ("kill -KILL $$\n", "fio ended", 600),
        (within, "the command reached its 24 s, and fio ended", 24),
    ] {
        let cell = seated("measure-raw-killed");
        cell.write("spdk-behavior", behavior);
        let line = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let begun = Instant::now();
        let refusal = patient(&cell, Word::Point, "spdk", &line).expect_err("a killed fio");
        let expected =
            format!("{cause} with signal: 9 (SIGKILL), so its drives stay bound: {REBOOT_ASKED}");
        assert!(refusal.starts_with(&expected), "{refusal}");
        if behavior == within {
            ended_within(begun, 24, 40);
        }
        assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "fio spdk"]);
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
        assert_eq!(*of(&record, "spdk.fio_killed_by"), Value::Integer(9));
        assert_eq!(*of(&record, "spdk.overstayed_fio"), Value::Null);
        assert_eq!(state_dirs(&cell), 1);
    }
}

#[test]
fn a_known_line_beside_a_kill_or_an_overstay_leaves_the_drive_bound_under_that_first_cause() {
    if !alone(
        "a_known_line_beside_a_kill_or_an_overstay_leaves_the_drive_bound_under_that_first_cause",
    ) {
        return;
    }
    let line = "echo 'did not shutdown within 10000 milliseconds' >&2\n";
    for (behavior, cause, limit) in [
        ("kill -KILL $$\n", "spdk.fio_killed_by", 600),
        (DEAF, "spdk.overstayed_fio", 24),
    ] {
        let cell = seated("measure-raw-two-causes");
        cell.write("spdk-behavior", &format!("{line}{behavior}"));
        let asked = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let begun = Instant::now();
        ran(&cell, Word::Point, "spdk", &asked).expect_err(cause);
        let _deaf = (behavior == DEAF)
            .then(|| Deaf(lines(&cell, "fio.pid")[0].parse().expect("fio's process")));
        if behavior == DEAF {
            ended_within(begun, 24, 40);
        }
        assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "fio spdk"]);
        let record = cell.record();
        assert_ne!(*of(&record, cause), Value::Null);
        assert_eq!(*of(&record, "spdk.fio_unstopped"), Value::Null);
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
        assert_eq!(state_dirs(&cell), 1);
    }
}

#[test]
fn a_bind_of_another_drive_than_the_marked_one_starts_no_fio() {
    let edits = [
        ("sed -i s/^nvme.bdf=.*/nvme.bdf=0000:99:00.0/", "nvme.bdf="),
        ("sed -i s/^nvme.nsid=.*/nvme.nsid=9/", "nvme.nsid="),
        (
            "sed -i s/^nvme.serial=.*/nvme.serial=SERIAL1/",
            "nvme.serial=",
        ),
        (
            "sed -i s/^nvme.capacity=.*/nvme.capacity=512/",
            "nvme.capacity=",
        ),
        ("sed -i /^nvme.nsid=/d", "nvme.nsid="),
        (
            "tee -a <<< nvme.bdf=0000:99:00.0",
            "nvme.bdf=[\"0000:31:00.0\", \"0000:99:00.0\"]",
        ),
    ];
    let edits = edits.map(|(edit, cause)| {
        let edit = format!("[ \"$1\" = --release ] || trap '{edit} \"$state/mappings\"' EXIT\n");
        (edit, format!("another drive: its record states {cause}"))
    });
    let linked = "[ \"$1\" = --release ] || trap 'mv \"$state/mappings\" \"$dir/copy\"; \
                  ln -s \"$dir/copy\" \"$state/mappings\"' EXIT\n";
    let others = [
        (
            linked,
            "the record of the bind: the file is no regular file",
        ),
        (
            "[ \"$1\" = --release ] || exit 0\n",
            "the record of the bind",
        ),
    ];
    let others = others.map(|(behavior, cause)| (behavior.to_owned(), cause.to_owned()));
    for (behavior, cause) in edits.into_iter().chain(others) {
        let cell = seated("measure-raw-moved");
        cell.write("binder-behavior", &behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err(&cause);
        assert!(refusal.contains(&cause), "{refusal}");
        assert!(!lines(&cell, "order").contains(&"fio spdk".to_owned()));
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.refused"), Value::Null);
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
    }
}

#[test]
fn a_later_run_on_a_bound_drive_compares_the_bind_s_record_again() {
    let cell = seated("measure-raw-read-again");
    let line = format!("{} --cpus 0 --limit-s 600 {POINT}", cell.drive(0));
    let asked = asked(&cell, Word::Point, "spdk", &line);
    let end = Instant::now() + Duration::from_secs(600);
    let command = admitted(&cell.host, Word::Point, &asked, end).expect("admission");
    let point = asked.point.expect("a point");
    let jobs = command.jobs(Road::Spdk, point, RUNG_S).expect("the jobs");
    drop(command);
    let drive = cell.at("drive0").display().to_string();
    let mut drives =
        [Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive")];
    let interrupt = Interrupt::new();
    let spdk = asked.spdk.as_ref().expect("the road through SPDK");
    let mut seats = Seats::admitted(&cell.host, spdk, &drives, end, &interrupt).expect("the seat");
    let bound = || Ok((Duration::from_secs(60), "the bound".to_owned()));
    let first = seats.run(&mut drives, &asked.fio, &jobs, 8192, bound);
    first.expect("the first run");
    let states = fs::read_dir(cell.at("run")).expect("the directory");
    let states: Vec<_> = states
        .map(|state| state.expect("an entry").path())
        .collect();
    let [state] = states.as_slice() else {
        panic!("one state directory: {states:?}");
    };
    let record = state.join(MAPPINGS);
    let stated = fs::read_to_string(&record).expect("the bind's record");
    let other = stated.replace("nvme.serial=SERIAL0\n", "nvme.serial=SERIAL1\n");
    assert_ne!(other, stated);
    fs::write(&record, other).expect("another serial");
    let second = seats.run(&mut drives, &asked.fio, &jobs, 8192, bound);
    let second = String::from(second.expect_err("another drive"));
    let cause = "another drive: its record states nvme.serial=[\"SERIAL1\"]";
    assert!(second.contains(cause), "{second}");
    assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "fio spdk"]);
    fs::write(&record, stated).expect("the bind's own record");
    seats.release(&mut drives).expect("the drive goes back");
}

#[test]
fn a_bind_or_a_release_whose_end_is_not_seen_is_followed_by_no_other() {
    let point = ["bind wc-manifest", "fio spdk", "bind release"];
    for (behavior, order) in [
        ("[ \"$1\" = --release ] || exec sleep 14\n", &point[..1]),
        ("[ \"$1\" = --release ] && exec sleep 14\n", &point[..]),
    ] {
        let cell = seated("measure-raw-unseen");
        cell.write("binder-behavior", behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        asked.spdk.as_mut().expect("the road through SPDK").answer = Duration::from_secs(11);
        let begun = Instant::now();
        let refusal = done(&cell.host, Word::Point, &asked, begun).expect_err("no end");
        let took = begun.elapsed();
        assert!(took >= Duration::from_secs(11), "{took:?}");
        assert_eq!(lines(&cell, "order"), order);
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("unknown"));
        let Value::Integer(id) = of(&record, "drives.0.spdk.running_bind") else {
            panic!("no process: {record:?}");
        };
        let named = format!("may still move the drive as process {id}");
        assert!(refusal.contains(&named), "{refusal}");
        let id = u32::try_from(*id).expect("a process's id");
        let (brief, poll) = (Duration::from_millis(200), crate::process::POLL);
        let state = crate::process::leader_left_within(id, brief, poll, &|| false);
        assert_eq!(
            state.expect("the binder's state"),
            crate::process::Leader::Running
        );
        assert_eq!(state_dirs(&cell), 1);
    }
}

#[test]
fn a_binder_that_does_not_start_is_no_refusal_of_the_drive() {
    use std::os::unix::fs::PermissionsExt;
    let cell = seated("measure-raw-unstarted");
    let plain = fs::Permissions::from_mode(0o600);
    fs::set_permissions(cell.at("binder"), plain).expect("the mode");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("no program");
    assert!(
        refusal.contains("kestrike-bind does not start"),
        "{refusal}"
    );
    let record = cell.record();
    assert_eq!(*of(&record, "drives.0.spdk.refused"), Value::Null);
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
}

#[test]
fn a_limit_that_leaves_a_run_of_fio_less_than_its_seconds_starts_none() {
    if !alone("a_limit_that_leaves_a_run_of_fio_less_than_its_seconds_starts_none") {
        return;
    }
    let cell = seated("measure-raw-short-limit");
    let line = |limit: u32| format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line(12)).expect_err("under 12 s are left");
    assert_eq!(refusal, "the command's 12 s leave no run of fio its 12 s");
    assert!(lines(&cell, "order").is_empty());
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
    fs::remove_file(cell.at("record")).expect("the record goes");
    ran(&cell, Word::Point, "spdk", &line(24)).expect("12 s and more are left");
}

#[test]
fn a_point_that_reaches_its_limit_in_a_bind_starts_no_further_bind() {
    if !alone("a_point_that_reaches_its_limit_in_a_bind_starts_no_further_bind") {
        return;
    }
    let cell = seated("measure-raw-bind-limit");
    cell.write("binder-behavior", "[ \"$1\" = --release ] || sleep 12.5\n");
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    let line = format!("{drives} --cpus 0-1 --limit-s 24 {POINT}");
    let begun = Instant::now();
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("the limit");
    assert_eq!(refusal, "the command's 24 s leave no run of fio its 12 s");
    ended_within(begun, 12, 40);
    assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "bind release"]);
}

#[test]
fn a_failed_release_behind_a_bind_with_no_answer_is_made_once() {
    let cell = seated("measure-raw-once");
    let failing = "lost=refused\n[[ \"$*\" == *SERIAL1* ]] && \
                   { echo 'kestrike-bind: Posture' >&2; exit 1; }\n";
    cell.write("binder-behavior", failing);
    let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("no answer");
    assert!(
        refusal.contains("Posture") && refusal.contains("VfioInUse"),
        "{refusal}"
    );
    let order = ["bind wc-manifest", "bind wc-manifest", "bind release"];
    assert_eq!(lines(&cell, "order"), order);
    let record = cell.record();
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
    assert_eq!(*of(&record, "drives.1.spdk.stands"), text("kernel"));
}

#[test]
fn a_bind_that_fails_behind_its_driver_writes_is_released_and_no_further_drive_is_bound() {
    let cell = seated("measure-raw-bound-late");
    let late = "[[ \"$*\" == *SERIAL0* ]] && \
                trap 'echo \"kestrike-bind: Mappings(Io(Sync))\" >&2; exit 1' EXIT\n";
    cell.write("binder-behavior", late);
    let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a bind that failed");
    let expected = "kestrike-bind gives no answer on the drive: exit status: 1: kestrike-bind: \
                    Mappings(Io(Sync))";
    assert_eq!(refusal, expected);
    assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "bind release"]);
    let record = cell.record();
    for drive in ["drives.0.spdk.stands", "drives.1.spdk.stands"] {
        assert_eq!(*of(&record, drive), text("kernel"));
    }
    assert_eq!(state_dirs(&cell), 0);
}

#[test]
fn a_dangling_record_of_a_bind_keeps_its_directory() {
    let cell = seated("measure-raw-dangling");
    let dangling = "for each in \"$dir\"/run/*; do ln -sfn nowhere \"$each/mappings\"; done\n";
    cell.write("spdk-behavior", dangling);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    ran(&cell, Word::Point, "spdk", &line).expect_err("no release");
    let last = lines(&cell, "order").pop();
    assert_eq!(last.as_deref(), Some("bind release"));
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("bound"));
    assert_eq!(state_dirs(&cell), 1);
}

fn swapped_under_the_hold(path: &Path) -> Result<(DeviceHold, u64), String> {
    let drive = fs::canonicalize(path).expect("the drive");
    let mut above = drive.ancestors();
    if let Some(root) = above.find(|root| root.join("binds").exists()) {
        let address = root.join("sys/dev/block/259:0/device/address");
        fs::write(address, "0000:99:00.0\n").expect("the address");
    }
    measure_judge::admitted(path)
}

#[test]
fn a_drive_held_at_another_address_is_not_the_one_that_was_bound() {
    let mut cell = seated("measure-raw-address");
    cell.host.hold = swapped_under_the_hold;
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    ran(&cell, Word::Point, "spdk", &line).expect_err("another drive");
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("unheld"));
}

#[test]
fn a_plugin_that_changes_under_a_run_gives_no_rung() {
    let replaced = "echo rebuilt > \"$dir/next\"; mv \"$dir/next\" \"$dir/plugin.so\"\n";
    for rebuilt in [replaced, "echo rebuilt > \"$dir/plugin.so\"\n"] {
        let cell = seated("measure-raw-rebuilt");
        cell.write("spdk-behavior", rebuilt);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("another plugin");
        assert!(refusal.contains("changed behind its digest"), "{refusal}");
        let record = cell.record();
        assert!(items(of(&record, "rungs")).is_empty());
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
    }
}

#[test]
fn fio_loads_the_plugin_that_was_digested_wherever_its_path_leads_meanwhile() {
    let cell = seated("measure-raw-retargeted");
    cell.write("other.so", "another engine");
    let link = cell.at("link.so");
    std::os::unix::fs::symlink(cell.at("plugin.so"), &link).expect("the link");
    let leads = |to: &str| format!("ln -sfn \"$dir/{to}\" \"$dir/link.so\"\n");
    cell.write("binder-behavior", &leads("other.so"));
    cell.write("spdk-behavior", &leads("plugin.so"));
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let mut asked = asked(&cell, Word::Point, "spdk", &line);
    let spdk = asked.spdk.as_mut().expect("the road through SPDK");
    spdk.plugin = link.display().to_string();
    done(&cell.host, Word::Point, &asked, Instant::now()).expect("the point is taken");
    assert_eq!(lines(&cell, "preload"), [PLUGIN]);
    let digest = sha256::hex(PLUGIN.as_bytes());
    assert_eq!(*of(&cell.record(), "spdk.plugin_sha256"), text(&digest));
}

#[test]
fn the_fio_that_was_checked_runs_through_spdk_wherever_its_path_leads_meanwhile() {
    let cell = seated("measure-raw-spdk-replaced");
    let swap = "mv \"$dir/fio\" \"$dir/checked\"\n\
                printf '#!/bin/sh\\ntouch %s/other\\n' \"$dir\" > \"$dir/fio\"\n\
                chmod 755 \"$dir/fio\"\n";
    let once = format!("[ \"$1\" = --release ] || {{\n{swap}}}\n");
    cell.write("binder-behavior", &once);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    ran(&cell, Word::Point, "spdk", &line).expect("the checked fio runs");
    assert!(cell.at("checked").exists() && !cell.at("other").exists());
}

#[test]
fn an_output_above_its_bound_is_refused_and_the_drive_goes_back() {
    let cell = seated("measure-raw-long-output");
    let long = "truncate -s 67108865 /proc/self/fd/1; exit 0\n";
    cell.write("spdk-behavior", long);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a long output");
    let expected = "fio's output is not read: the file is longer than 67108864 bytes";
    assert_eq!(refusal, expected);
    let record = cell.record();
    assert!(items(of(&record, "rungs")).is_empty());
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
}

const HALF_OF_64_BITS: &str = r##"trap 'half=9223372036854775808
stated=$(sed -E "s/\"read\": \{\"total_ios\": [0-9]+, \"io_bytes\": [0-9]+,/\"read\": {\"total_ios\": $half, \"io_bytes\": 18446744073709551615,/g
s/\"lat_ns\": \{\"N\": [1-9][0-9]*, \"max\": ([0-9]+), \"bins\": \{[^}]*\}/\"lat_ns\": {\"N\": $half, \"max\": \1, \"bins\": {\"4096\": $half}/g" /proc/$$/fd/1)
printf "%s\n" "$stated" > /proc/$$/fd/1' EXIT
"##;

#[test]
fn threads_that_state_more_requests_than_64_bits_hold_are_refused_and_the_drive_goes_back() {
    let cell = seated("measure-raw-wide-counts");
    cell.write("spdk-behavior", HALF_OF_64_BITS);
    let shape = "--load random-read --depth 1 --queues 2";
    let (drive, workload) = (cell.drive(0), workload());
    let line = format!("{drive} {COMMON} --workload {workload} {shape}");
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("counts of no drive");
    let stated = "moved 18446744073709551615 bytes in 9223372036854775808 requests of ";
    assert!(refusal.contains(stated), "{refusal}");
    let last = lines(&cell, "order").pop();
    assert_eq!(last.as_deref(), Some("bind release"));
    let record = cell.record();
    assert!(items(of(&record, "rungs")).is_empty());
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
}

fn elf_binder(program: &Path) -> Result<(), String> {
    match program.ends_with("binder") {
        true => elf(program),
        false => measure_judge::kernel_form(program),
    }
}

#[test]
fn a_script_in_the_binder_s_place_is_refused_ahead_of_any_act() {
    let mut cell = seated("measure-raw-script");
    cell.host.program = elf_binder;
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a script");
    let binder = cell.at("binder");
    let expected = format!("--bind {binder:?} is no program of its own but a script");
    assert_eq!(refusal, expected);
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
}

#[test]
fn a_run_behind_an_unsafe_end_starts_no_bind_and_no_fio() {
    let unseen = "[ \"$1\" = --release ] || exec sleep 20\n";
    for (file, behavior) in [
        ("spdk-behavior", DEAF),
        ("spdk-behavior", "kill -KILL $$\n"),
        ("spdk-behavior", "echo 'failed to start' >&2\n"),
        ("binder-behavior", unseen),
    ] {
        let cell = seated("measure-raw-again");
        cell.write(file, behavior);
        let line = format!("{} --cpus 0 --limit-s 600 {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        asked.spdk.as_mut().expect("the road through SPDK").answer = Duration::from_secs(10);
        let end = Instant::now() + Duration::from_secs(600);
        let command = admitted(&cell.host, Word::Point, &asked, end).expect("admission");
        let point = asked.point.expect("a point");
        let jobs = command.jobs(Road::Spdk, point, RUNG_S).expect("the jobs");
        drop(command);
        let drive = cell.at("drive0").display().to_string();
        let mut drives = [
            Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive"),
        ];
        let interrupt = Interrupt::new();
        let spdk = asked.spdk.as_ref().expect("the road through SPDK");
        let mut seats =
            Seats::admitted(&cell.host, spdk, &drives, end, &interrupt).expect("the seat");
        let bound = || Ok((Duration::from_secs(10), "the bound".to_owned()));
        let first = seats.run(&mut drives, &asked.fio, &jobs, 8192, bound);
        let _deaf = (behavior == DEAF)
            .then(|| Deaf(lines(&cell, "fio.pid")[0].parse().expect("fio's process")));
        first.expect_err("an unsafe end");
        let (ran, state) = (lines(&cell, "order"), seats.text() + &seats.drive_text(0));
        let second = seats.run(&mut drives, &asked.fio, &jobs, 8192, bound);
        let second = String::from(second.expect_err("no further run"));
        assert!(
            second.starts_with("an earlier act left a drive"),
            "{second}"
        );
        assert_eq!(lines(&cell, "order"), ran);
        assert_eq!(seats.text() + &seats.drive_text(0), state);
    }
}

#[test]
fn a_drive_whose_binder_may_still_run_gets_no_read_of_its_queues() {
    let cell = seated("measure-raw-two-unseen");
    let unseen = "[[ \"$*\" == *SERIAL1* ]] && \
                  { rm -r \"$dir/sys/dev/block/259:1/mq\"; exec sleep 20; }\n";
    cell.write("binder-behavior", unseen);
    let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
    let mut asked = asked(&cell, Word::Point, "spdk", &line);
    asked.spdk.as_mut().expect("the road through SPDK").answer = Duration::from_secs(10);
    let refusal = done(&cell.host, Word::Point, &asked, Instant::now()).expect_err("no end");
    assert!(refusal.contains("may still move the drive"), "{refusal}");
    assert!(!refusal.contains("queues do not read"), "{refusal}");
    let record = cell.record();
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
    assert_eq!(*of(&record, "drives.1.spdk.stands"), text("unknown"));
}

#[test]
fn an_output_past_the_file_size_limit_is_refused_and_does_not_kill_fio() {
    let cell = seated("measure-raw-file-size");
    cell.write("spdk-behavior", "ulimit -S -f 1\n");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a cut output");
    assert!(
        refusal.starts_with("fio ended with exit status: 1"),
        "{refusal}"
    );
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
}

#[test]
fn a_signal_or_a_bound_that_came_ahead_of_fio_s_end_refuses_the_run() {
    let cell = seated("measure-raw-ready");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let asked = asked(&cell, Word::Point, "spdk", &line);
    let end = Instant::now() + Duration::from_secs(600);
    let drive = cell.at("drive0").display().to_string();
    let (minute, poll) = (Duration::from_secs(60), crate::process::POLL);
    let ahead = |cause: &str| Err(format!("{cause} by the time that fio's end was read"));
    let killed =
        format!("fio ended with signal: 9 (SIGKILL), so its drives stay bound: {REBOOT_ASKED}");
    for (script, signal, left, expected) in [
        ("exit 0", Some(15), minute, ahead("signal 15 arrived")),
        ("exit 0", None, Duration::ZERO, ahead("the bound")),
        ("exit 0", None, minute, Ok(ExitStatus::default())),
        ("kill -KILL $$", Some(15), Duration::ZERO, Err(killed)),
    ] {
        let drives = [
            Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive"),
        ];
        let interrupt = Interrupt::new();
        let spdk = asked.spdk.as_ref().expect("the road through SPDK");
        let mut seats =
            Seats::admitted(&cell.host, spdk, &drives, end, &interrupt).expect("the seat");
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .process_group(0)
            .spawn()
            .expect("a child");
        let state = crate::process::leader_left_within(child.id(), minute, poll, &|| false);
        assert_eq!(state.expect("its state"), crate::process::Leader::Exited);
        signal
            .into_iter()
            .for_each(|signal| interrupt.record(signal));
        let watched = seats.watched(&mut child, Instant::now() + left, "the bound".to_owned());
        assert_eq!(watched, expected);
        assert!(seats.text().contains("\"overstayed_fio\": null"));
    }
}

#[test]
fn a_recorded_kill_outlasts_a_later_exit_by_a_code() {
    let cell = seated("measure-raw-kill-kept");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let asked = asked(&cell, Word::Point, "spdk", &line);
    let end = Instant::now() + Duration::from_secs(600);
    let drive = cell.at("drive0").display().to_string();
    let drives =
        [Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive")];
    let interrupt = Interrupt::new();
    let spdk = asked.spdk.as_ref().expect("the road through SPDK");
    let seats = Seats::admitted(&cell.host, spdk, &drives, end, &interrupt);
    let mut seats = seats.expect("the seat");
    for (script, taken) in [("kill -KILL $$", false), ("exit 0", true)] {
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .spawn()
            .expect("a child");
        let watched = seats.watched(&mut child, end, "the bound".to_owned());
        assert_eq!(watched.is_ok(), taken, "{script}: {watched:?}");
        let text = seats.text();
        assert!(text.contains("\"fio_killed_by\": 9"), "{script}: {text}");
    }
}

#[test]
fn a_plugin_that_does_not_read_ends_at_the_command_s_limit_and_at_a_signal() {
    let mut cell = seated("measure-raw-plugin-read");
    cell.host.read = |_, _| {
        std::thread::sleep(Duration::from_secs(20));
        Err("the read came back".to_owned())
    };
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let asked = asked(&cell, Word::Point, "spdk", &line);
    let (begun, late) = (Instant::now(), Duration::from_secs(600));
    let drive = cell.at("drive0").display().to_string();
    let end = (begun + late, "the limit");
    let drives = [Drive::marked(&cell.host, &drive, "SERIAL0", end).expect("the drive")];
    let spdk = asked.spdk.as_ref().expect("the road through SPDK");
    for (signal, left, cause) in [
        (None, Duration::from_secs(1), "did not return by the bound"),
        (Some(15), late, "did not return ahead of a recorded signal"),
    ] {
        let interrupt = Interrupt::new();
        signal
            .into_iter()
            .for_each(|signal| interrupt.record(signal));
        let end = Instant::now() + left;
        let refused = Seats::admitted(&cell.host, spdk, &drives, end, &interrupt).err();
        let refusal = refused.expect(cause);
        let named = format!("--plugin {:?}: its read {cause}", spdk.plugin);
        assert!(refusal.starts_with(&named), "{refusal}");
        assert_eq!(state_dirs(&cell), 0);
    }
    let took = begun.elapsed();
    assert!(took < Duration::from_secs(15), "{took:?}");
}

#[test]
fn an_fio_that_ignores_sigint_is_waited_for_as_long_as_the_wait_behind_it_and_no_longer() {
    let cell = seated("measure-raw-waited");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let asked = asked(&cell, Word::Point, "spdk", &line);
    let end = Instant::now() + Duration::from_secs(600);
    let drive = cell.at("drive0").display().to_string();
    let drives =
        [Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive")];
    let interrupt = Interrupt::new();
    let spdk = asked.spdk.as_ref().expect("the road through SPDK");
    let mut seats = Seats::admitted(&cell.host, spdk, &drives, end, &interrupt).expect("the seat");
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "trap '' INT; sleep 60"])
        .process_group(0)
        .spawn()
        .expect("a child");
    let id = child.id();
    let _deaf = Deaf(id.cast_signed());
    let (bound, begun) = (Duration::from_secs(10), Instant::now());
    let watched = seats.watched(&mut child, begun + bound, "the bound".to_owned());
    let took = begun.elapsed();
    let expected = format!(
        "the bound, and SIGINT did not end fio in 500ms; fio may run as process {id} on its bound \
         drives: {REBOOT_ASKED}"
    );
    assert_eq!(watched, Err(expected));
    let waits = bound + spdk.grace;
    assert!(
        took >= waits && took < waits + Duration::from_secs(10),
        "{took:?}"
    );
}

const UNLIKE_SHARES: &str = r##"trap 'stated=$(sed -E "0,/\"usr_cpu\": 1.5/s//\"usr_cpu\": 9.5/
0,/\"usr_cpu\": 1.5/s//\"usr_cpu\": 9.5/" /proc/$$/fd/1)
printf "%s\n" "$stated" > /proc/$$/fd/1' EXIT
"##;

#[test]
fn each_size_of_a_paced_point_polls_on_processors_of_its_own() {
    let cell = seated("measure-raw-apart");
    cell.write("spdk-behavior", UNLIKE_SHARES);
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-5\n");
    cell.write("sys/devices/system/cpu/online", "0-5\n");
    for cpu in 2..6 {
        cell.fact(0, &format!("mq/{}/cpu{cpu}", cpu % 2), "");
    }
    let (drive, workload) = (cell.drive(0), workload());
    let shape = "--load random-read --depth 2 --queues 2 --rate 20010 --limit-s 600";
    let line = |cpus: &str| format!("{drive} --cpus {cpus} --workload {workload} {shape}");
    let refusal = ran(&cell, Word::Point, "spdk", &line("0-4")).expect_err("a processor short");
    assert_eq!(
        refusal,
        "--cpus gives a drive 5 processors for its 6 queues"
    );
    assert!(lines(&cell, "order").is_empty());
    ran(&cell, Word::Point, "spdk", &line("0-5")).expect("the point is taken");
    let words = lines(&cell, "words");
    let cpus = words
        .iter()
        .filter_map(|word| word.strip_prefix("--cpus_allowed="));
    assert_eq!(cpus.collect::<Vec<_>>(), ["0,1", "2,3", "4,5"]);
    assert_eq!(
        *of(&cell.record(), "rungs.0.processor_percent"),
        Value::Decimal("6.17".to_owned())
    );
    fs::remove_file(cell.at("record")).expect("the record goes");
    let ran_before = lines(&cell, "order");
    cell.fact(0, "device/queue_count", "6\n");
    let refusal = ran(&cell, Word::Point, "spdk", &line("0-5")).expect_err("a queue short");
    assert_eq!(
        refusal,
        "the point takes 6 I/O queues of a drive, and one grants 5"
    );
    cell.fact(0, "device/queue_count", "7\n");
    pages(&cell, 272);
    let deep = line("0-5").replace("--depth 2", "--depth 64");
    let refusal = ran(&cell, Word::Point, "spdk", &deep).expect_err("a page short");
    let expected = "the run needs 273 free pages of 2 MiB, and the host has 272";
    assert_eq!(refusal, expected);
    assert_eq!(lines(&cell, "order"), ran_before);
    let shared = seated("measure-raw-shared-queue");
    shared.write("queue-ids", "1 2 1 4 5 6\n");
    shared.write("proc/self/status", "Cpus_allowed_list:\t0-5\n");
    shared.write("sys/devices/system/cpu/online", "0-5\n");
    for cpu in 2..6 {
        shared.fact(0, &format!("mq/{}/cpu{cpu}", cpu % 2), "");
    }
    let line = line("0-5").replace(&drive, &shared.drive(0));
    let refusal = ran(&shared, Word::Point, "spdk", &line).expect_err("a queue of two jobs");
    assert!(
        refusal.contains("names the queues [1, 4] for its 2"),
        "{refusal}"
    );
}

#[test]
fn a_sweep_on_both_roads_binds_once_a_load_and_names_the_better_road() {
    let cell = seated("measure-raw-both");
    let fresh = "back=disk\nreturning='map=$dir/bound$minor/mq; echo \"0 0 0 0 0 0 0 0 0 0 0 0 0 \
                 0 0 0 0\" > \"$dir/bound$minor/stat\"; [ ! -f \"$map/0/cpu0\" ] || \
                 { mv \"$map/0/cpu0\" \"$map/1/\"; mv \"$map/1/cpu1\" \"$map/0/\"; }'\n";
    cell.write("binder-behavior", fresh);
    let slow = STAND_IN.replace("side write $writes 1", "side write $writes 100");
    crate::stand_in::executable(&cell.at("fio"), &slow);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the sweep ends");
    let order = lines(&cell, "order");
    let mut folded: Vec<&str> = order.iter().map(String::as_str).collect();
    let made = ["fio discard", "fio fill"];
    let rung = |line: &str| line.starts_with("fio ") && !made.contains(&line);
    folded.dedup_by(|next, prior| next == prior && rung(next));
    let spdk = ["bind wc-manifest", "fio spdk", "bind release"];
    let kernel: Vec<String> = (12..=20)
        .map(|power| format!("fio {}", 1_u64 << power))
        .collect();
    let kernel: Vec<&str> = kernel.iter().map(String::as_str).collect();
    let reads = [&made[..], &kernel, &spdk].concat();
    let writes = [&made[..], &kernel, &made, &spdk].concat();
    assert_eq!(folded, [&reads[..], &writes, &writes].concat());
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(0));
    let plugin = sha256::hex(PLUGIN.as_bytes());
    assert_eq!(*of(&record, "spdk.plugin_sha256"), text(&plugin));
    let returned = cell.at("dev/disk0").display().to_string();
    assert_eq!(*of(&record, "drives.0.path"), text(&returned));
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
    assert_eq!(
        *of(&record, "drives.0.spdk.queue_entries"),
        Value::Integer(128)
    );
    assert_eq!(*of(&record, "drives.0.spdk.io_queues"), Value::Integer(8));
    let ceilings = items(of(&record, "ceilings"));
    assert_eq!(ceilings.len(), 27);
    for ceiling in ceilings {
        assert_eq!(*of(ceiling, "road"), text("spdk"));
        assert_eq!(
            *of(ceiling, "ceiling.requests_per_s"),
            Value::Integer(8_000)
        );
        assert_eq!(*of(ceiling, "roads.0.road"), text("kernel"));
        assert_eq!(*of(ceiling, "roads.1.bound"), text("drive"));
    }
    for (at, load, last) in [(9, "sequential-write", 120), (18, "mixed-95-5", 110)] {
        assert_eq!(*of(&ceilings[at], "load"), text(load));
        for (road, held) in [4_u64, 8].into_iter().enumerate() {
            let of = |key: &str| of(&ceilings[at], &format!("roads.{road}.{key}")).clone();
            assert_eq!(of("bytes_per_s"), Value::Integer(held * 1_000 * 4_096));
            assert_eq!(of("p99_ns"), Value::Integer(4_096 + held + last));
        }
    }
    let climbs = items(of(&record, "climbs"));
    let map = |pairs: [[u64; 2]; 2]| {
        Value::Array(
            pairs
                .map(|pair| Value::Array(pair.map(Value::Integer).to_vec()))
                .to_vec(),
        )
    };
    let (first, last) = (map([[0, 0], [1, 1]]), map([[0, 1], [1, 0]]));
    for (at, road, own) in [
        (0, "kernel", first),
        (9, "spdk", Value::Null),
        (18, "kernel", last),
    ] {
        assert_eq!(*of(&climbs[at], "road"), text(road));
        assert_eq!(*of(&climbs[at], "processor_queues"), own);
    }
    let spdk = climbs
        .iter()
        .find(|climb| *of(climb, "road") == text("spdk"));
    let rungs = items(of(spdk.expect("a climb"), "rungs"));
    let [.., wide, held] = rungs else {
        panic!("two rungs: {rungs:?}");
    };
    assert_eq!(
        *of(held, "queue_ids"),
        Value::Array(vec![Value::Integer(1)])
    );
    assert_eq!(*of(held, "device_in_flight"), Value::Null);
    let given = [1, 2].map(Value::Integer).to_vec();
    assert_eq!(*of(wide, "queue_ids"), Value::Array(given));
    assert_eq!(state_dirs(&cell), 0);
    let mut preload = lines(&cell, "preload");
    preload.dedup();
    assert_eq!(preload, [PLUGIN]);
    assert!(!cell.at("leaked").exists(), "the binder saw the plugin");
}

#[test]
fn a_workload_s_climb_through_spdk_states_its_payload_and_load_ahead_as_the_kernel_s_does() {
    let cell = seated("measure-raw-both-words");
    let (drive, workload) = (cell.drive(0), workload());
    let line = format!("{drive} --condition fresh --workload {workload} {COMMON}");
    ran(&cell, Word::Sweep, "both", &line).expect("the sweep ends");
    let record = cell.record();
    let climbs = items(of(&record, "climbs")).iter();
    let own = climbs.filter(|climb| {
        let read = ["load", "size"].map(|member| of(climb, member).clone());
        read == ["random-read", "workload"].map(text)
    });
    let held: Vec<_> = own
        .map(|climb| {
            let Value::Integer(at) = of(climb, "held_rung") else {
                panic!("no held rung: {climb:?}");
            };
            let rung = &items(of(climb, "rungs"))[*at as usize];
            ["road", "payload_bytes_per_s", "load_ahead_s"].map(|member| of(rung, member).clone())
        })
        .collect();
    // The stand-in completes 4,000 requests of 8 KiB a second for the kernel's road and 8,000 for
    // SPDK's. Four equal shares of 8,192, 15,743, 241,011 and 8,076 payload bytes take blocks of
    // 8,192, 16,384, 241,664 and 8,192, so 273,022 of each 274,432 bytes are payload.
    let expected = [("kernel", 32_599_642), ("spdk", 65_199_284)];
    let expected =
        expected.map(|(road, payload)| [text(road), Value::Integer(payload), Value::Integer(38)]);
    assert_eq!(held, expected);
}

#[test]
fn a_point_through_spdk_states_no_start_of_fio_behind_the_condition_that_it_made() {
    let cell = seated("measure-raw-spdk-start");
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let record = cell.record();
    for member in ["fio_start_us", "length", "settled"] {
        assert_eq!(*of(&record, member), Value::Null, "{member}");
    }
    let made = of(&record, "conditioned_us");
    assert!(matches!(made, Value::Integer(_)), "{made:?}");
    assert_eq!(*of(&record, "rungs.0.load_ahead_s"), Value::Integer(2));
}

#[test]
fn roads_that_tie_are_told_apart_by_their_p99() {
    let cell = seated("measure-raw-tie");
    cell.write("spdk-behavior", "cap=4\ngain=2\n");
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the sweep ends");
    let record = cell.record();
    for ceiling in items(of(&record, "ceilings")) {
        let rates = [0, 1].map(|at| of(ceiling, &format!("roads.{at}.bytes_per_s")).clone());
        assert_eq!(rates[0], rates[1]);
        assert_eq!(*of(ceiling, "road"), text("spdk"));
    }
}

#[test]
fn a_p99_in_fio_s_last_bin_reads_null_for_its_road_and_loses_a_tie() {
    let mut cell = seated("measure-raw-last-bin");
    cell.host.clock = |_, asked| asked + Duration::from_secs(5);
    let slow = "latency=$((unit + flight + 100 * number + ${slow:-0}))";
    let stand_in = STAND_IN.replace("latency=$((unit + flight + 100 * number))", slow);
    assert!(stand_in.contains(slow));
    crate::stand_in::executable(&cell.at("fio"), &stand_in);
    cell.write("spdk-behavior", "cap=4\ngain=2\nslow=17112760320\n");
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the sweep ends");
    let record = cell.record();
    let ceilings = items(of(&record, "ceilings"));
    assert_eq!(ceilings.len(), 27);
    for ceiling in ceilings {
        let rates = [0, 1].map(|at| of(ceiling, &format!("roads.{at}.bytes_per_s")).clone());
        assert_eq!(rates[0], rates[1]);
        assert_eq!(*of(ceiling, "roads.1.bound"), text("drive"));
        assert_eq!(*of(ceiling, "roads.1.p99_ns"), Value::Null);
        assert_eq!(*of(ceiling, "road"), text("kernel"));
    }
    let climbs = items(of(&record, "climbs"));
    let spdk = climbs
        .iter()
        .find(|climb| *of(climb, "road") == text("spdk"));
    let rungs = items(of(spdk.expect("a climb"), "rungs"));
    assert_eq!(*of(&rungs[0], "read.p99_ns"), Value::Null);
}

#[test]
fn a_drive_that_the_binder_refuses_reads_none_and_the_kernel_s_plateau_stands() {
    let cell = seated("measure-raw-none");
    let refusing = "[ \"$1\" = --release ] || \
                    { echo 'kestrike-bind: identity: namespaces count=2' >&2; exit 1; }\n";
    cell.write("binder-behavior", refusing);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the kernel's sweep ends");
    assert_eq!(lines(&cell, "binds").len(), 1);
    let record = cell.record();
    let reason = "exit status: 1: kestrike-bind: identity: namespaces count=2";
    assert_eq!(*of(&record, "drives.0.spdk.refused"), text(reason));
    let ceilings = items(of(&record, "ceilings"));
    assert_eq!(ceilings.len(), 27);
    for ceiling in ceilings {
        assert_eq!(*of(ceiling, "road"), text("kernel"));
        assert_eq!(
            *of(ceiling, "ceiling.requests_per_s"),
            Value::Integer(4_000)
        );
        assert_eq!(*of(ceiling, "roads.1.bound"), text("none"));
    }
    fs::remove_file(cell.at("record")).expect("the record goes");
    let refusal = ran(&cell, Word::Sweep, "spdk", &line).expect_err("no other road");
    assert_eq!(
        refusal,
        format!("kestrike-bind refuses the drive: {reason}")
    );
    assert_eq!(state_dirs(&cell), 0);
}

#[test]
fn a_refused_drive_that_the_command_cannot_hold_again_leaves_no_ceiling() {
    let cell = seated("measure-raw-refused-away");
    let refusing = "mv \"$dir/sys/block/drive0\" \"$dir/away\"\n\
                    echo 'kestrike-bind: identity: namespaces count=2' >&2; exit 1\n";
    cell.write("binder-behavior", refusing);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    let refusal = ran(&cell, Word::Sweep, "both", &line).expect_err("a drive that is away");
    assert!(refusal.contains("cannot hold it again"), "{refusal}");
    let record = cell.record();
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("unheld"));
    let ceilings = items(of(&record, "ceilings"));
    assert_eq!(ceilings.len(), 9);
    for ceiling in ceilings {
        assert_eq!(*of(ceiling, "ceiling"), Value::Null);
    }
}

#[test]
fn a_refusal_at_a_later_load_keeps_the_ceilings_that_both_roads_gave() {
    let cell = seated("measure-raw-later");
    let refusing = "[ \"$1\" = --release ] || [ $(grep -c wc-manifest \"$dir/binds\") -lt 2 ] || \
                    { echo 'kestrike-bind: identity: namespaces count=2' >&2; exit 1; }\n";
    cell.write("binder-behavior", refusing);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the sweep ends");
    assert_eq!(lines(&cell, "binds").len(), 3);
    let record = cell.record();
    let ceilings = items(of(&record, "ceilings"));
    assert_eq!(ceilings.len(), 27);
    for (at, ceiling) in ceilings.iter().enumerate() {
        let (road, bound) = if at < 9 {
            ("spdk", "drive")
        } else {
            ("kernel", "none")
        };
        assert_eq!(*of(ceiling, "road"), text(road), "{at}");
        assert_eq!(items(of(ceiling, "roads")).len(), 2, "{at}");
        assert_eq!(*of(ceiling, "roads.1.bound"), text(bound), "{at}");
    }
}

#[test]
fn a_binder_with_no_answer_ends_the_sweep_and_leaves_no_ceiling() {
    let cell = seated("measure-raw-no-answer");
    let busy = "echo 'kestrike-bind: identity: unverifiable what=rings-moving' >&2; exit 1\n";
    cell.write("binder-behavior", busy);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    let refusal = ran(&cell, Word::Sweep, "both", &line).expect_err("a busy host");
    assert!(
        refusal.contains("gives no answer on the drive"),
        "{refusal}"
    );
    let record = cell.record();
    let ceilings = items(of(&record, "ceilings"));
    assert_eq!(ceilings.len(), 9);
    for ceiling in ceilings {
        assert_eq!(*of(ceiling, "roads.0.bound"), text("drive"));
        assert_eq!(*of(ceiling, "road"), Value::Null);
        assert_eq!(*of(ceiling, "ceiling"), Value::Null);
        assert_eq!(items(of(ceiling, "roads")).len(), 2);
        assert_eq!(*of(ceiling, "roads.1.road"), text("spdk"));
        assert_eq!(*of(ceiling, "roads.1.bound"), text("cut"));
        for figure in ["bytes_per_s", "p99_ns"] {
            assert_eq!(*of(ceiling, &format!("roads.1.{figure}")), Value::Null);
        }
    }
}

#[test]
fn a_sweep_whose_first_rung_lacks_pages_is_refused_ahead_of_its_condition() {
    for road in ["spdk", "both"] {
        let cell = seated("measure-raw-sweep-memory");
        pages(&cell, 256);
        let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
        let refusal = ran(&cell, Word::Sweep, road, &line).expect_err("a page too few");
        let expected = "the run needs 257 free pages of 2 MiB, and the host has 256";
        assert_eq!(refusal, expected, "{road}");
        assert!(
            lines(&cell, "order").is_empty() && state_dirs(&cell) == 0,
            "{road}"
        );
        assert!(!cell.at("record").exists(), "{road}");
    }
}

#[test]
fn short_memory_ends_a_climb_as_unsettled_with_both_counts() {
    let cell = seated("measure-raw-memory-later");
    pages(&cell, 257);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    let refusal = ran(&cell, Word::Sweep, "both", &line).expect_err("the pages run short");
    let expected = "9 loads and sizes hold no ceiling on both roads: the run needs 258 free pages of 2 \
                    MiB, and the host has 257";
    assert_eq!(refusal, expected);
    let record = cell.record();
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
    let climbs = items(of(&record, "climbs")).iter();
    let last = climbs.filter(|climb| *of(climb, "size") == Value::Integer(1 << 20));
    let last: Vec<_> = last
        .filter(|climb| *of(climb, "road") == text("spdk"))
        .collect();
    assert_eq!(last.len(), 3);
    assert_eq!(*of(last[0], "bound"), text("unsettled"));
    assert_eq!(*of(last[0], "ran_out"), text("memory"));
    assert_eq!(items(of(last[0], "rungs")).len(), 2);
    assert_eq!(*of(last[0], "pages.needed"), Value::Integer(258));
    assert_eq!(*of(last[0], "pages.free"), Value::Integer(257));
    let ceilings = items(of(&record, "ceilings"));
    for (at, road, rate) in [
        (5, text("spdk"), 8_000),
        (6, Value::Null, 0),
        (7, Value::Null, 0),
        (8, Value::Null, 0),
    ] {
        assert_eq!(*of(&ceilings[at], "roads.0.bound"), text("drive"));
        assert_eq!(*of(&ceilings[at], "size"), Value::Integer(4_096 << at));
        assert_eq!(*of(&ceilings[at], "road"), road);
        match rate {
            0 => assert_eq!(*of(&ceilings[at], "ceiling"), Value::Null),
            _ => {
                let held = of(&ceilings[at], "ceiling.requests_per_s");
                assert_eq!(*held, Value::Integer(rate));
            }
        }
    }
}

/// `preconditioned` takes two passes: at the sweep's start and ahead of the kernel's climbs of each
/// of the two loads that write, six in all.
#[test]
fn a_load_whose_first_rung_lacks_pages_is_not_conditioned_for_its_climbs_through_spdk() {
    let cell = seated("measure-raw-memory-load");
    let short = "echo 100 > \"$dir/sys/kernel/mm/hugepages/hugepages-2048kB/free_hugepages\"\n";
    cell.write("spdk-behavior", short);
    let line = format!("{} --condition preconditioned {COMMON}", cell.drive(0));
    let refusal = ran(&cell, Word::Sweep, "both", &line).expect_err("the pages run short");
    let open = "loads and sizes hold no ceiling on both roads: the run needs 257 free pages of 2 MiB, and \
                the host has 93";
    assert!(refusal.ends_with(open), "{refusal}");
    let order = lines(&cell, "order");
    let count = |act: &str| order.iter().filter(|line| *line == act).count();
    assert_eq!(count("fio pass"), 6, "{order:?}");
    assert_eq!(count("bind wc-manifest"), 1, "{order:?}");
    let record = cell.record();
    let climbs = items(of(&record, "climbs")).iter();
    let writes = climbs.filter(|climb| *of(climb, "load") != text("random-read"));
    let writes: Vec<_> = writes
        .filter(|climb| *of(climb, "road") == text("spdk"))
        .collect();
    assert_eq!(writes.len(), 18);
    for climb in writes {
        assert_eq!(*of(climb, "bound"), text("unsettled"));
        assert_eq!(*of(climb, "ran_out"), text("memory"));
        assert_eq!(*of(climb, "pages.needed"), Value::Integer(257));
        assert_eq!(*of(climb, "pages.free"), Value::Integer(93));
        assert!(items(of(climb, "rungs")).is_empty());
    }
}

#[test]
fn a_queue_s_depth_ends_within_three_quarters_and_the_climb_at_the_drive_s_queues() {
    for (sqsize, count, depth) in [
        ("127", "49", 64),
        ("95", "49", 64),
        ("63", "3", 32),
        ("127", "7", 64),
        ("2", "49", 2),
        ("1023", "49", 128),
    ] {
        let cell = seated("measure-raw-depth");
        cell.fact(0, "device/sqsize", &format!("{sqsize}\n"));
        cell.fact(0, "device/queue_count", &format!("{count}\n"));
        cell.write(
            "spdk-behavior",
            "cap=1000000\n[[ $file$name != *-8192 ]] || { echo \"fio: $name: error 5\" >&2; exit 1; }\n",
        );
        let line = format!(
            "{} --condition fresh --cpus 0-3 --limit-s 600",
            cell.drive(0)
        );
        let refusal = ran(&cell, Word::Sweep, "spdk", &line).expect_err("the second climb's end");
        assert!(
            refusal.starts_with("fio ended with exit status: 1: ")
                && refusal.ends_with("fio: drive-0-8192: error 5"),
            "{refusal}"
        );
        let last = lines(&cell, "order").pop();
        assert_eq!(last.as_deref(), Some("bind release"));
        assert_eq!(state_dirs(&cell), 0);
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
        let climb = of(&record, "climbs.0");
        assert_eq!(*of(climb, "bound"), text("unsettled"));
        assert_eq!(*of(climb, "ceiling"), Value::Null);
        let rungs = items(of(climb, "rungs")).iter();
        let shape = rungs.map(|rung| match (of(rung, "depth"), of(rung, "queues")) {
            (Value::Integer(depth), Value::Integer(queues)) => (*depth, *queues),
            other => panic!("{other:?}"),
        });
        let (most, wide) = shape.fold((0, 0), |(most, wide), (depth, queues)| {
            (most.max(depth), wide.max(queues))
        });
        let (queues, ran_out) = match count {
            "3" => (2, "queues and depth"),
            "7" => (4, "queues and depth"),
            _ => (4, "processors and depth"),
        };
        assert_eq!((most, wide), (depth, queues), "{sqsize}");
        assert_eq!(*of(climb, "ran_out"), text(ran_out));
    }
}

#[test]
fn a_span_is_held_to_the_most_queues_that_the_asked_roads_take() {
    let cell = seated("measure-raw-narrow");
    cell.fact(0, "device/queue_count", "3\n");
    let line = format!(
        "{} --condition fresh --cpus 0-3 --limit-s 600",
        cell.drive(0)
    );
    let line = format!("{line} --span 2097152");
    let refusal = ran(&cell, Word::Sweep, "both", &line).expect_err("four queues of the kernel");
    assert!(
        refusal.contains("--span 2097152 is no multiple of 4194304"),
        "{refusal}"
    );
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
    cell.write("spdk-behavior", "cap=1000000\n");
    let refusal = ran(&cell, Word::Sweep, "spdk", &line).expect_err("rates that still rise");
    assert_eq!(refusal, "27 climbs read unsettled and hold no ceiling");
}

#[test]
fn a_sweep_on_both_roads_makes_preconditioned_ahead_of_each_road_s_writes() {
    let cell = seated("measure-raw-passes");
    let line = format!("{} --condition preconditioned {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the sweep ends");
    let order = lines(&cell, "order");
    let sized = |line: &str| {
        let size = line.strip_prefix("fio ").map(str::parse::<u64>);
        size.is_some_and(|size| size.is_ok())
    };
    let roads = order.iter().map(|line| match sized(line) {
        true => "fio kernel",
        false => line,
    });
    let mut roads: Vec<&str> = roads.collect();
    roads.dedup_by(|next, prior| next == prior && ["fio kernel", "fio spdk"].contains(next));
    let passes = ["fio pass"; 2];
    let spdk = ["bind wc-manifest", "fio spdk", "bind release"];
    let reads = [&passes[..], &["fio kernel"], &spdk].concat();
    let writes = [&passes[..], &["fio kernel"], &passes, &spdk].concat();
    assert_eq!(roads, [&reads[..], &writes, &writes].concat());
}

#[test]
fn a_sustained_sweep_on_both_roads_is_held_to_the_overwrites_ahead_of_each_road_s_writes() {
    let cell = seated("measure-raw-least-both");
    let line = |limit: u64| {
        let drive = cell.drive(0);
        format!("{drive} --condition sustained --span 4194304 --cpus 0-1 --limit-s {limit}")
    };
    let refusal = ran(&cell, Word::Sweep, "both", &line(1_949)).expect_err("a second short");
    assert_eq!(
        refusal,
        "--limit-s 1949 ends the command ahead of the 1950 s that the overwrites of sustained run \
         at the least"
    );
    assert!(cell.starts() == 0 && !cell.at("record").exists());
    ran(&cell, Word::Sweep, "both", &line(3_600)).expect("the sweep ends");
    let record = cell.record();
    let steps = items(of(&record, "condition.steps")).iter();
    let over = steps.filter(|step| *of(step, "step") == text("overwrite"));
    let runs: Vec<Value> = over.map(|step| of(step, "runs").clone()).collect();
    assert_eq!(runs, [6, 5, 5, 5, 5].map(Value::Integer), "1,950 s of 75");
}

#[test]
fn a_drive_that_the_binder_refused_is_passed_over_no_further_time() {
    let cell = seated("measure-raw-passes-refused");
    let refusing = "[ \"$1\" = --release ] || \
                    { echo 'kestrike-bind: identity: namespaces count=2' >&2; exit 1; }\n";
    cell.write("binder-behavior", refusing);
    let line = format!("{} --condition preconditioned {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the kernel's sweep ends");
    let order = lines(&cell, "order");
    let mut acts: Vec<&str> = order
        .iter()
        .map(|line| match line.as_str() {
            "fio pass" | "bind wc-manifest" => line.as_str(),
            _ => "fio kernel",
        })
        .collect();
    acts.dedup_by(|next, prior| next == prior && *next == "fio kernel");
    let expected = [
        "fio pass",
        "fio pass",
        "fio kernel",
        "bind wc-manifest",
        "fio kernel",
    ];
    assert_eq!(acts, expected, "{order:?}");
    assert_eq!(items(of(&cell.record(), "ceilings")).len(), 27);
}

#[test]
fn the_available_memory_bounds_the_condition_and_the_kernel_s_climbs_of_a_sweep_alone() {
    let run = |road: &str, kib: u64| {
        let cell = seated("measure-raw-spdk-buffers");
        cell.write("proc/meminfo", &format!("MemAvailable: {kib} kB\n"));
        cell.write("spdk-behavior", "error=5\n");
        let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
        ran(&cell, Word::Sweep, road, &line).expect_err("no sweep ends well")
    };
    let ended = run("spdk", 8_192);
    assert!(ended.contains("error 5"), "{ended}");
    let short = run("spdk", 8_191);
    let expected = "fio's buffers take 4194304 bytes at depth 32 on 1 queues";
    assert!(short.contains(expected), "{short}");
    let short = run("both", 2 * 2 * 256 * 1_024 - 1);
    let expected = "fio's buffers take 536870912 bytes at depth 256 on 2 queues";
    assert!(short.contains(expected), "{short}");
}

#[test]
fn queues_that_spdk_names_of_one_parity_send_the_climb_to_twice_as_many() {
    for (ids, wide, bound, ceiling) in [
        ("1 3 2 4 5 6 7 8", "[48]", "drive", Value::Integer(16_000)),
        ("1 3 5 7 2 4 6 8", "8", "unsettled", Value::Null),
    ] {
        let cell = seated("measure-raw-parity");
        cell.write("proc/self/status", "Cpus_allowed_list:\t0-7\n");
        cell.write("sys/devices/system/cpu/online", "0-7\n");
        for cpu in 4..8 {
            cell.fact(0, &format!("mq/{}/cpu{cpu}", cpu % 2), "");
        }
        cell.write("queue-ids", &format!("{ids}\n"));
        let halves = format!(
            "[[ \"$*\" == *--numjobs={wide}\\ * ]] && cap=16\n\
             [[ $file$name == *-8192 ]] && error=5\n"
        );
        cell.write("spdk-behavior", &halves);
        let line = format!(
            "{} --condition fresh --cpus 0-7 --limit-s 600",
            cell.drive(0)
        );
        ran(&cell, Word::Sweep, "spdk", &line).expect_err("the second climb's end");
        let record = cell.record();
        let climb = of(&record, "climbs.0");
        assert_eq!(*of(climb, "bound"), text(bound), "{ids}");
        let read = match ceiling {
            Value::Null => of(climb, "ceiling"),
            _ => of(climb, "ceiling.requests_per_s"),
        };
        assert_eq!(*read, ceiling, "{ids}");
    }
}

#[test]
fn a_dip_that_comes_back_at_the_list_s_last_queue_reads_unsettled_on_both_roads() {
    let dip = |cap: u64| {
        format!(
            "[[ \"$*\" == *--numjobs=2\\ * ]] && cap={cap}\n\
             [[ \"$*\" == *--name=drive-0-8192\\ * ]] && error=5\n"
        )
    };
    let line = |cell: &Cell, cpus: &str| {
        let drive = cell.drive(0);
        format!("{drive} --condition fresh --cpus {cpus} --limit-s 600")
    };
    let kernel = Cell::new("measure-raw-dip-kernel");
    kernel.write("proc/self/status", "Cpus_allowed_list:\t0-7\n");
    kernel.mapped([0, 0, 1, 1, 1, 1, 1, 1]);
    kernel.write("behavior", &dip(3));
    let ended = kernel.run(Word::Sweep, &line(&kernel, "0-7"));
    let ended = ended.expect_err("the second climb's end");
    assert!(ended.contains("error 5"), "{ended}");
    let spdk = seated("measure-raw-dip-spdk");
    spdk.write("queue-ids", "1 3 2 4\n");
    spdk.write("spdk-behavior", &dip(6));
    let ended = ran(&spdk, Word::Sweep, "spdk", &line(&spdk, "0-3"));
    let ended = ended.expect_err("the second climb's end");
    assert!(ended.contains("error 5"), "{ended}");
    let rates = |climb: &Value| -> Vec<Value> {
        let rungs = items(of(climb, "rungs")).iter();
        let wide = rungs.filter(|rung| *of(rung, "queues") != Value::Integer(1));
        let read = wide.flat_map(|rung| [of(rung, "queues"), of(rung, "requests_per_s")]);
        read.cloned().collect()
    };
    for (cell, expected) in [
        (kernel, &[2, 3_000, 4, 4_000, 8, 4_000][..]),
        (spdk, &[2, 6_000, 4, 8_000]),
    ] {
        let record = cell.record();
        let climb = of(&record, "climbs.0");
        let expected: Vec<Value> = expected.iter().copied().map(Value::Integer).collect();
        assert_eq!(rates(climb), expected);
        assert_eq!(*of(climb, "bound"), text("unsettled"), "{expected:?}");
        assert_eq!(*of(climb, "ran_out"), text("processors"));
        assert_eq!(*of(climb, "ceiling"), Value::Null);
    }
}

#[test]
fn a_road_is_compared_by_the_rung_that_held_and_not_by_a_burst() {
    let rung = |depth, bytes_per_s, p99_ns| Rung {
        shape: (depth, 1),
        requests_per_s: 0,
        bytes_per_s,
        payload_bytes_per_s: None,
        ran_ms: 10_000,
        rates_over_ms: 10_000,
        p99_ns: Some(p99_ns),
        queue_ids: Vec::new(),
        rates: String::new(),
        text: String::new(),
    };
    let climb = |bound| Climb {
        road: Road::Kernel,
        load: Load::Read,
        size: Some(SIZE_LEAST),
        bound,
        held: (bound == Bound::Drive).then_some(Held {
            ceiling: 2,
            least: 2,
        }),
        pages: None,
        processor_queues: None,
        rungs: vec![rung(1, 120, 9), rung(2, 100, 20), rung(1, 101, 10)],
    };
    let reached = |bound| climb(bound).reached().expect("a rung");
    let read = |reached: Reached| (reached.bytes_per_s, reached.p99_ns);
    assert_eq!(read(reached(Bound::Drive)), (101, Some(10)));
    assert_eq!(read(reached(Bound::Unsettled("queues"))), (120, Some(9)));
}

#[test]
fn a_host_that_lists_no_hugepages_is_refused_ahead_of_a_sweep_s_condition() {
    let cell = seated("measure-raw-no-sizes");
    let sizes = cell.at("sys/kernel/mm/hugepages");
    fs::remove_dir_all(&sizes).expect("the sizes go");
    fs::create_dir(&sizes).expect("an empty listing");
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect_err("no size is listed");
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
}

#[test]
fn a_surplus_page_that_comes_during_a_sweep_starts_no_further_fio() {
    let cell = seated("measure-raw-pools-later");
    let grown = format!("echo 1 > \"$dir/{}\"\n", OUTSIDE_POOLS[2]);
    cell.write("spdk-behavior", &grown);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    let refusal = ran(&cell, Word::Sweep, "spdk", &line).expect_err("a surplus page");
    assert!(refusal.contains(OUTSIDE_POOLS[2]), "{refusal}");
    let ran = lines(&cell, "order");
    let ran = ran.iter().filter(|line| *line == "fio spdk");
    assert_eq!(ran.count(), 1);
}

fn source(name: &str) -> String {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    fs::read_to_string(crates.join(name)).expect(name)
}

#[test]
fn the_guide_s_lines_of_a_named_release_with_no_bind_stand_in_the_binder_s_sources() {
    let binder = source("kestrike/src/bind/binder.rs");
    let program = source("kestrike/src/bin/kestrike-bind.rs");
    let holds = |text: &str, word: &str| assert!(text.contains(word), "{word}");
    holds(&program, "format!(\"kestrike-bind: {error}\\n\")");
    holds(&binder, "write!(f, \"Mappings(Io({error:?})): {error}\")");
    holds(
        &program,
        "format!(\"kestrike-bind: cause: {}\", printable(&self.cause)),",
    );
    holds(
        &program,
        "format!(\"the state directory {dir} holds no record named mappings\"),",
    );
    let guide = source("../docs/agents/tools.md");
    let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
    holds(
        &guide,
        "a line that opens with `kestrike-bind: Mappings(Io(` and names `NotFound`",
    );
    holds(
        &guide,
        "`kestrike-bind: cause: the state directory DIR holds no record named mappings`",
    );
}

#[test]
fn the_words_that_this_road_takes_of_kestrike_bind_stand_in_the_binder_s_sources() {
    let identity = source("kestrike/src/bind/identity.rs");
    let mappings = source("kestrike/src/bind/mappings.rs");
    let (binder, program) = (
        source("kestrike/src/bind/binder.rs"),
        source("kestrike/src/bin/kestrike-bind.rs"),
    );
    let holds = |text: &str, word: &str| assert!(text.contains(word), "{word}");
    holds(
        &identity,
        &format!("const EBS_MODEL: &str = {EBS_MODEL:?};"),
    );
    holds(
        &mappings,
        &format!("const MAPPINGS_NAME: &str = {MAPPINGS:?};"),
    );
    holds(
        &binder,
        "Self::Identity(error) => write!(f, \"identity: {error}\"),",
    );
    holds(&program, "format!(\"kestrike-bind: {error}\\n\")");
    for notice in NOTICES {
        holds(&program, &format!("\"kestrike-bind: {notice}"));
    }
    let manifest = source("kestrike/src/bind/wc.rs");
    holds(&manifest, "HeldDirectory::regular_at(path, false)");
    holds(&manifest, "if !super::local_fs::local(kind) {");
    holds(&manifest, "if meta.mode() & 0o022 != 0 {");
    holds(&manifest, "if meta.uid() != 0 {");
    let mark = source("kestrike/src/bind/boot_mark.rs");
    holds(
        &mark,
        &format!("pub const BOOT_MARK_NAME: &str = {MARK:?};"),
    );
    holds(&mark, "held == boot.as_bytes(),");
    holds(
        &mappings,
        "pub const KEPT_ACT: &str = \"see RB-bind-volume step 3\";",
    );
    holds(
        &mappings,
        "write!(f, \"kept the staging entry {name:?} in {directory}: {cause}\")?;",
    );
    let patch = source("spdk-sys/native/patches/0007-nvme-keep-what-a-controller-holds.patch");
    let kept = UNSTOPPED[6];
    assert_eq!(kept, "kept: CC.EN or CSTS.RDY reads set");
    holds(&patch, &format!("NVME_CTRLR_ERRLOG(ctrlr, \"{kept} "));
    let [in_use, open_file] = IN_USE;
    assert_eq!(open_file, "Identity(OpenFile(");
    holds(
        &binder,
        "Self::Identity(IdentityError::OpenFile(namespace)) => write!(",
    );
    holds(&binder, "\"{self:?}: the kernel counts an open file of");
    for code in REFUSALS.into_iter().chain([in_use]) {
        let code = code.strip_prefix("identity: ").expect("an identity's code");
        holds(&identity, &format!("write!(f, \"{code}"));
    }
    let unread = "None => f.write_str(\"unreadable\"),";
    assert_eq!(identity.matches(unread).count(), 2);
    holds(
        &identity,
        "Self::Namespaces(count) => write!(f, \"namespaces count={count}\"),",
    );
    holds(
        &identity,
        "field.truncate(field.trim_end_matches(' ').len());",
    );
    let keys = |text: &str, ahead: &str| -> Vec<String> {
        let keys = text.split(ahead).skip(1);
        let keys = keys.filter_map(|key| key.split_once(['=', '"']));
        keys.map(|(key, _)| key.to_owned()).collect()
    };
    let declared = mappings.split_once("const NVME: [&str; 11] = [");
    let declared = declared.and_then(|(_, list)| list.split_once("];"));
    holds(&mappings, "const NVME_MARK: &str = \"nvme.mark\";");
    let declared = declared.expect("the binder's keys").0;
    let declared = keys(&declared.replace("NVME_MARK", "\"nvme.mark\""), "\"nvme.");
    assert_eq!(keys(BINDER, "echo \"nvme."), declared);
    holds(&mappings, "const FORMAT: &str = \"5\";");
    holds(BINDER, "echo \"format=5\"");
    let compared = keys(include_str!("spdk.rs"), "(\"nvme.");
    assert_eq!(compared, ["bdf", "nsid", "serial", "capacity"]);
    assert!(compared.iter().all(|key| declared.contains(key)));
}
