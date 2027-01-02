use std::os::unix::process::CommandExt;
use std::process::ExitStatus;
use std::time::Duration;

use super::super::super::drive::Drive;
use super::super::super::spdk::{EBS_MODEL, IN_USE, MAPPINGS, NOTICES, REFUSALS, Started};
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

const PLUGIN: &str = "an engine of SPDK v25.05.1 git sha1 44b23be";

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
    (spdk.grace, spdk.settle) = (PATIENT, PATIENT);
    asked
}

const PATIENT: Duration = Duration::from_secs(300);
const BRIEF: Duration = Duration::from_millis(500);

fn ran(cell: &Cell, word: Word, road: &str, line: &str) -> Result<(), String> {
    ran_within(cell, word, (road, line), PATIENT)
}

fn ran_within(
    cell: &Cell,
    word: Word,
    (road, line): (&str, &str),
    grace: Duration,
) -> Result<(), String> {
    let mut asked = asked(cell, word, road, line);
    asked.spdk.as_mut().expect("the road through SPDK").grace = grace;
    done(&cell.host, word, &asked, Instant::now())
}

thread_local! {
    /// Two instants of the last run of fio on this road that the command of the case on this
    /// thread counted: the instant it counted the run from, and the instant at which it asked
    /// the fixture's clock for the run.
    static GRANTED: std::cell::Cell<Option<(Instant, Instant)>> =
        const { std::cell::Cell::new(None) };
}

/// The clock of `Cell::new`, which also notes in `GRANTED` the instant it is handed and the
/// instant at which it is asked. On this road the command reads the first as it grants fio its
/// time, ahead of fio's start, and asks the clock as it comes back from its wait for fio, cut
/// or not, so the second stands at or behind the end of a bound that passed.
fn clock_that_notes_the_grant(begun: Instant, asked: Duration) -> Duration {
    GRANTED.set(Some((begun, Instant::now())));
    asked.max(Duration::from_secs(1))
}

/// `cut` holds a run that `taken` is about to discard to what its refusal says of fio's end,
/// by what the run left. What fio's stand-in wrote, where the command has no hand, shows how
/// far the stand-in came and not which end it came to. Its line in `order` stands once it has
/// begun its run through SPDK, some lines behind its start, and the first figure of `own` is
/// the sum of the sectors read, which it writes with each group. Without both, the line and a
/// sum above zero, the refusal has to be the one that names fio's end with
/// `signal: 2 (SIGINT)`; with both, each of the three refusals passes. A mark that is missing
/// does not show that the process never started. What else is expected follows the refusal
/// itself. The record ends 1 with the refusal, holds no rung and names no fio that overstayed
/// and none whose stop is not shown. Under the refusal of `signal: 2 (SIGINT)`, each row of the
/// record's drives says `bound` and the record's `spdk.fio_killed_by` is 2, the binder's order
/// holds no release, and as many state directories stand as the record has rows, each with its
/// mappings. Under each of the other two, each row says `kernel` and `spdk.fio_killed_by` is
/// null, the binder's order ends with as many releases as the record has rows, and no state
/// directory stands.
fn cut(cell: &Cell, ends: &[String; 3], refusal: &str, shown: &str) {
    let order = lines(cell, "order");
    let began = order.iter().any(|line| line == "fio spdk");
    let read = lines(cell, "own");
    let read = read
        .first()
        .and_then(|sums| sums.split(' ').next()?.parse::<u64>().ok());
    let finished = began && read.is_some_and(|sectors| sectors > 0);
    let bound = refusal == ends[1];
    assert!(
        finished || bound,
        "fio's stand-in did not come to the end of its run, with {order:?} and {read:?} sectors \
         read, so the signal ended it: {shown}"
    );
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1), "{shown}");
    assert_eq!(*of(&record, "refusal"), text(refusal));
    assert!(items(of(&record, "rungs")).is_empty(), "{shown}");
    assert_eq!(*of(&record, "spdk.overstayed_fio"), Value::Null, "{shown}");
    assert_eq!(*of(&record, "spdk.fio_unstopped"), Value::Null, "{shown}");
    let drives = items(of(&record, "drives")).len();
    let bound = refusal == ends[1];
    let (stands, signal, releases, states) = match bound {
        true => ("bound", Value::Integer(2), 0, drives),
        false => ("kernel", Value::Null, drives, 0),
    };
    for drive in 0..drives {
        let stood = of(&record, &format!("drives.{drive}.spdk.stands"));
        assert_eq!(*stood, text(stands), "drive {drive} behind {shown}");
    }
    assert_eq!(*of(&record, "spdk.fio_killed_by"), signal, "{shown}");
    let released = |line: &&String| *line == "bind release";
    assert_eq!(
        order.iter().filter(released).count(),
        releases,
        "{order:?} behind {shown}"
    );
    assert!(
        order
            .iter()
            .rev()
            .take(releases)
            .all(|line| released(&line)),
        "{order:?} behind {shown}"
    );
    let left = fs::read_dir(cell.at("run")).expect("the directory");
    let left: Vec<_> = left.map(|state| state.expect("an entry").path()).collect();
    assert_eq!(left.len(), states, "{left:?} behind {shown}");
    for state in left {
        assert!(state.join("mappings").is_file(), "{state:?} behind {shown}");
    }
}

/// `taken` runs the point of a cell that `made` hands it with its line, and returns the cell
/// whose point was taken. On this road the command counts fio's own 42 s from ahead of fio's
/// start, so a start that outlasts them cuts a run that no case asked to be cut. `taken` asks
/// `made` for one more cell and runs the point once more, and no more than once, only on
/// evidence that the run was not observed: the refusal is the command's sentence for that
/// bound, whole, with one of its three ends of fio, the command asked the fixture's clock, as
/// it came back from its wait for fio, at or behind the bound's end, and the line that fio's
/// stand-in writes into `order` as it begins its run through SPDK was not seen ahead of that
/// end, both on the clock the command counted the bound from: the look dates its own read of
/// the line and not the line's writing, and the clock's note dates the command's question and
/// not the return of its wait. Only that run writes the line, so a fio that the condition ran
/// ahead of the point does not stand for it. Ahead of the discard `cut` holds the record, the
/// binder's order and the state directories to what the run's refusal says of fio's end. A run
/// whose line the look saw ahead of the bound's end, a run whose command asked the clock ahead
/// of that end, any other refusal, and a second cut fail the case with what each attempt
/// showed.
fn taken(said: &str, made: impl FnMut() -> (Cell, String)) -> Cell {
    taken_without(said, &[], made)
}

/// `taken_without` is `taken` for a case that forbids marks, files of its cell that a wrong
/// tool leaves. It looks for each of `marks` in the cell of a run that it is about to discard
/// as well, so a mark that the first run left fails the case though the second cell is clean.
fn taken_without(said: &str, marks: &[&str], mut made: impl FnMut() -> (Cell, String)) -> Cell {
    let bound = "a run of fio reached its 42 s";
    // A fio that began behind the bound's end is ended by the command's SIGINT, as a process
    // that takes it or as one that it kills, or it has ended by itself ahead of the command's
    // first look at it.
    let ends = [
        format!("{bound}, and SIGINT ended fio"),
        format!(
            "{bound}, and fio ended with signal: 2 (SIGINT), so its drives stay bound: reboot \
             the host ahead of the next bind"
        ),
        format!("{bound} ahead of fio's end"),
    ];
    let mut earlier: Option<String> = None;
    loop {
        let (mut cell, line) = made();
        cell.host.clock = clock_that_notes_the_grant;
        GRANTED.set(None);
        let began = || lines(&cell, "order").iter().any(|line| line == "fio spdk");
        let (ran, began) = found(began, || ran(&cell, Word::Point, "spdk", &line));
        let Err(refusal) = ran else { return cell };
        let noted = GRANTED.get();
        let late = noted.is_some_and(|(granted, waited)| {
            let end = granted + Duration::from_secs(42);
            waited >= end && began.is_none_or(|began| began >= end)
        });
        let shown = format!(
            "{refusal:?}, with fio granted its time and the command back from its wait for fio \
             at {noted:?}, and its line in `order` found at {began:?}"
        );
        assert!(
            ends.contains(&refusal) && late && earlier.is_none(),
            "{said}: {shown}{}",
            earlier.map_or_else(String::new, |first| format!("; and ahead of it {first}"))
        );
        for mark in marks {
            let left = cell.at(mark).exists();
            assert!(!left, "{said}: the run left {mark:?}: {shown}");
        }
        cut(&cell, &ends, &refusal, &shown);
        earlier = Some(shown);
    }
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
    format!("vol-{}", &sha256::hex(serial.as_bytes())[..17])
}

#[test]
fn a_point_on_two_drives_binds_each_in_a_directory_and_under_a_name_of_its_own() {
    let cell = taken_without("the point is taken", &["leaked", "inherited"], || {
        let cell = seated("measure-raw-two");
        cell.fact(1, "nsid", "7\n");
        cell.write("binder-behavior", "back=disk\n");
        let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
        (cell, line)
    });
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
fn an_ebs_volume_is_bound_by_its_id_and_no_serial() {
    let cell = taken("the point is taken", || {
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
        (cell, line)
    });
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
fn a_binder_s_refusal_is_told_from_a_binder_that_gives_no_answer() {
    let told_from_no_answer = |(said, status, refuses): (&str, u8, bool), settle: u64| {
        let cell = seated("measure-raw-refuses");
        let behavior = format!("echo 'kestrike-bind: {said}' >&2; exit {status}\n");
        cell.write("binder-behavior", &behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        let limit = Duration::from_secs(settle);
        asked.spdk.as_mut().expect("the road through SPDK").settle = limit;
        let begun = Instant::now();
        let refusal = done(&cell.host, Word::Point, &asked, begun).expect_err(said);
        let took = begun.elapsed();
        let asks = lines(&cell, "binds").len();
        let in_use = said.ends_with("identity: in-use device=drive0");
        if in_use && asks == 1 && took >= limit {
            return false;
        }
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
        assert_eq!(asks > 1, in_use, "{said}: {asks} asks");
        assert!(asks as u64 <= settle * 5 + 1, "{asks} asks in {settle} s");
        assert!(!in_use || took >= limit, "{took:?}");
        assert_eq!(state_dirs(&cell), 0);
        true
    };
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
    ] {
        bounded(|settle| told_from_no_answer((said, status, refuses), settle));
    }
}

#[test]
fn a_point_of_more_queues_than_the_drive_grants_is_refused_ahead_of_any_act() {
    let cell = seated("measure-raw-queues");
    cell.fact(0, "device/queue_count", "2\n");
    let line = format!("{} --cpus 0-3 --limit-s 600 {POINT}", cell.drive(0));
    let line = line.replace("--queues 1", "--queues 2");
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a queue too many");
    let cause = "takes 2 I/O queues of a drive, and one grants 1";
    assert!(refusal.contains(cause), "{refusal}");
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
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
fn a_drive_that_another_program_opens_for_a_moment_is_bound_behind_it() {
    for said in [
        "identity: in-use device=drive0",
        "Identity(OpenFile(\"drive0\"))",
    ] {
        let cell = taken(said, || {
            let cell = seated("measure-raw-moment");
            let moment = format!(
                "[ $(wc -l < \"$dir/binds\") -lt 3 ] && {{ echo 'kestrike-bind: {said}' >&2; exit 1; }}\n"
            );
            cell.write("binder-behavior", &moment);
            let line = format!("{} {COMMON} {POINT}", cell.drive(0));
            (cell, line)
        });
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
    bounded(|limit| {
        let cell = seated("measure-raw-asks");
        let busy = "echo 'kestrike-bind: identity: in-use device=drive0' >&2; exit 1\n";
        cell.write("binder-behavior", busy);
        let line = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let begun = Instant::now();
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a drive in use");
        let (took, asks) = (begun.elapsed(), lines(&cell, "binds").len());
        if asks == 0 {
            return false;
        }
        let expected = format!(
            "kestrike-bind gives no answer on the drive: the command reached its {limit} s behind \
             exit status: 1: kestrike-bind: identity: in-use device=drive0"
        );
        assert_eq!(refusal, expected);
        assert!(
            (Duration::from_secs(limit)..PATIENT).contains(&took),
            "{took:?}"
        );
        assert!(asks as u64 <= limit * 5 + 1, "{asks} asks in {limit} s");
        true
    });
}

#[test]
fn a_drive_that_does_not_come_back_is_recorded_with_its_rung_and_by_what_its_bind_left() {
    for (lost, stands, directories, grace) in [
        ("refused", "bound", 1, BRIEF),
        ("gone", "unheld", 0, BRIEF),
        ("unsynced", "kernel", 0, PATIENT),
    ] {
        let cell = seated("measure-raw-lost");
        cell.write("binder-behavior", &format!("lost={lost}\n"));
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = ran_within(&cell, Word::Point, ("spdk", &line), grace);
        let refusal = refusal.expect_err("a lost drive");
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
    let cell = taken("the drive comes back", || {
        let cell = seated("measure-raw-late");
        cell.write("binder-behavior", "lost=late\n");
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        (cell, line)
    });
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
}

#[test]
fn the_queue_map_of_the_record_is_the_one_that_the_returned_drive_has() {
    let cell = taken("the point is taken", || {
        let cell = seated("measure-raw-remapped");
        let swapped = "returning='map=$dir/bound$minor/mq; mv \"$map/0/cpu0\" \"$map/1/\"; \
                       mv \"$map/1/cpu1\" \"$map/0/\"'\n";
        cell.write("binder-behavior", swapped);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        (cell, line)
    });
    let pairs = [[0, 1], [1, 0]].map(|pair| Value::Array(pair.map(Value::Integer).to_vec()));
    let map = Value::Array(pairs.to_vec());
    assert_eq!(*of(&cell.record(), "drives.0.processor_queues"), map);
}

#[test]
fn a_returned_drive_that_does_not_read_or_stays_locked_is_refused_by_that_cause() {
    let silent = "returning='echo > \"$dir/bound$minor/device/serial\"'\n";
    let locked = "returning='flock -x \"$dir/drive$minor\" sleep 120 > /dev/null 2>&1 &\n\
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
        let (begun, grace) = (Instant::now(), Duration::from_secs(11));
        let refusal = ran_within(&cell, Word::Point, ("spdk", &line), grace).expect_err(cause);
        let took = begun.elapsed();
        assert!(took >= grace, "{took:?}");
        assert!(refusal.contains(cause), "{refusal}");
        assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("unheld"));
    }
}

#[test]
fn a_limit_that_passes_in_the_last_release_fails_the_command_and_keeps_its_rung() {
    bounded(|limit| {
        let cell = seated("measure-raw-release-limit");
        let slow =
            format!("[ \"$1\" = --release ] && {{ : > \"$dir/releasing\"; sleep {limit}.5; }}\n");
        cell.write("binder-behavior", &slow);
        let line = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let end = std::time::SystemTime::now() + Duration::from_secs(limit);
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("the limit");
        let releasing = fs::metadata(cell.at("releasing")).and_then(|made| made.modified());
        if !releasing.is_ok_and(|releasing| releasing < end) {
            return false;
        }
        assert_eq!(refusal, format!("the command reached its {limit} s"));
        let record = cell.record();
        assert_eq!(*of(&record, "exit"), Value::Integer(1));
        assert_eq!(items(of(&record, "rungs")).len(), 1);
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
        let last = lines(&cell, "order").pop();
        assert_eq!(last.as_deref(), Some("bind release"));
        true
    });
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

/// The traps of a behavior that waits for a signal, and its lines behind them: `waiting` puts
/// the sleeper and the mark `ready` ahead of the traps and the counted signals behind them.
type Waits = (&'static str, &'static str);

const DEAF: Waits = (
    "trap 'echo INT >> \"$dir/signals\"' INT\n\
     trap 'echo other >> \"$dir/signals\"' TERM HUP QUIT\n",
    "for turn in 1 2 3; do wait; done\n",
);
const OBEYING: Waits = (
    "trap 'echo INT >> \"$dir/signals\"; kill $! 2> /dev/null; exit 128' INT\n\
     trap 'echo other >> \"$dir/signals\"' TERM HUP QUIT\n",
    "[ ! -f \"$dir/stop\" ] || kill -TERM $PPID\n\
     for turn in 1 2 3; do wait; done\n",
);

struct Deaf(i32);

impl Deaf {
    fn of(cell: &Cell) -> Option<Deaf> {
        let id = lines(cell, "fio.pid").pop();
        id.map(|id| Deaf(id.parse().expect("fio's process")))
    }
}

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

/// The first two commands of a stand-in that waits for a signal: the count of the signals that
/// came early starts at zero, whatever the environment holds, and SIGINT is trapped to count.
const COUNTING: &str = "early=0\ntrap 'early=$((early + 1))' INT\n";

/// The lines of a behavior that waits for a signal: the sleeper and the mark `ready` under the
/// counting trap, then the behavior's own traps, then each counted SIGINT sent to the stand-in
/// itself, then the behavior's rest.
fn handoff((traps, rest): Waits) -> String {
    format!(
        "sleep 1000 & echo > \"$dir/ready\"\n{traps}\
         while [ \"$early\" -gt 0 ]; do early=$((early - 1)); kill -INT $$; done\n{rest}"
    )
}

/// `waiting` gives the cell a stand-in of fio that waits for a signal, and no other cell: the
/// stand-in of every other case stays as `STAND_IN` has it. bash drops a SIGINT that comes
/// while it waits for a foreground command and no trap stands, so a signal that came ahead of a
/// behavior's own trap would be lost. This stand-in runs `COUNTING` as its first two commands
/// and `handoff` as its behavior. So a SIGINT that comes at any line behind the first two is
/// taken by the behavior's own trap, once, behind the mark.
fn waiting(cell: &Cell, waits: Waits) {
    let head = "#!/bin/bash\n";
    assert!(STAND_IN.starts_with(head));
    let counting = STAND_IN.replacen(head, &format!("{head}{COUNTING}"), 1);
    crate::stand_in::executable(&cell.at("fio"), &counting);
    cell.write("spdk-behavior", &handoff(waits));
}

/// The handoff of a waiting stand-in, run by bash alone: a count that the environment sets is
/// taken for no signal, and a SIGINT that comes ahead of the handoff is taken once, by the
/// behavior's own trap, behind the mark.
#[test]
fn a_waiting_stand_in_takes_an_early_sigint_once_behind_its_mark_and_no_inherited_count() {
    let cell = seated("measure-raw-handoff");
    let logs: Waits = ("trap 'echo INT >> \"$dir/signals\"' INT\n", "kill $!\n");
    let dir = cell.at("ready");
    let dir = dir.parent().expect("the cell").display();
    let script = format!("{COUNTING}dir='{dir}'\nkill -INT $$\n{}", handoff(logs));
    // The test program can run with SIGINT ignored, which no shell traps: `env` sets the signal
    // to its default for bash, as the command does for fio on this road.
    let mut bash = std::process::Command::new("/usr/bin/env");
    let words = [
        "--default-signal=INT",
        "early=5",
        "/bin/bash",
        "-c",
        &script,
    ];
    let ended = bash.args(words).output().expect("bash runs");
    assert!(
        ended.status.success() && ended.stderr.is_empty(),
        "{ended:?}"
    );
    assert_eq!(lines(&cell, "signals"), ["INT"]);
    assert!(written(&cell.at("ready")).is_some());
}

const ALONE: &str = "KESTRIKE_TEST_MEASURE_RAW_ALONE";

/// `alone` gives a case that waits for the command's SIGINT a process of the test program of
/// its own, with SIGINT at its default. The command starts fio through `env`, which sets the
/// signal to its default for fio, and sends fio its SIGINT as soon as a bound has passed. Where
/// the bound passed inside the start, the signal comes ahead of that reset. A test program
/// that runs with SIGINT ignored, as one that a shell started in the background does, hands
/// that on to `env`, and the signal is lost there, ahead of any line of the stand-in. With the
/// default the same signal ends `env`, which the case reads as an attempt that was not
/// observed. In the process that libtest started, `alone` starts the test program again for
/// the case `name` alone, holds that run to success and returns `false`. In that second
/// process it sets SIGINT to its default and returns `true`, and the case goes on.
fn alone(name: &str) -> bool {
    if started_again(ALONE).is_some() {
        // SAFETY: `signal` sets the disposition of SIGINT to the default for this process, which
        // runs this one case and installs no handler of its own for the signal.
        unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
        return true;
    }
    let mut role = std::process::Command::new(std::env::current_exe().expect("this program"));
    role.args([&case_id(module_path!(), name), "--exact", "--nocapture"]);
    let start = Start::of(&mut role, ALONE);
    let output = role.output().expect("the role runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{:?}: {said}", output.status);
    start.expect_taken();
    false
}

/// The behavior of a binder that holds each bind, and no release, until the kernel's uptime is
/// `until`, whenever it was started: it reads the uptime as it enters and sleeps what is left.
fn bind_until(until: Duration) -> String {
    format!(
        "[ \"$1\" = --release ] || {{ read -r up _ < /proc/uptime; \
         left=$(({} - 10#${{up/./}})); [ \"$left\" -le 0 ] || \
         sleep \"$((left / 100)).$(printf %02d $((left % 100)))\"; }}\n",
        until.as_millis() / 10
    )
}

/// The binder's hold for a point whose limit is `limit` s, in seconds from the instant the
/// command counts from: fio's own bound on this road is 42 s from ahead of its start, and the
/// command's limit is the cause of a cut only where less than that is left as fio is granted
/// its time. So above 40 s the binder holds each bind until 40 s are left of the limit.
fn held(limit: u64) -> u64 {
    limit.saturating_sub(40)
}

/// `limited` runs the point of `line` and returns its refusal and the time the command took,
/// read as it returned. Where `hold` is above 0, the binder holds each bind until `hold` s
/// behind the instant the command counts its limit from, and no longer: it waits by the
/// kernel's uptime, which `limited` reads behind that instant, so the hold ends no earlier than
/// its seconds say, and a binder that enters behind its end holds nothing. `limited` reads the
/// attempt's record ahead of any discard: the record ends 1 with the refusal.
fn limited(cell: &Cell, line: &str, grace: Duration, hold: u64) -> (String, Duration) {
    let mut asked = asked(cell, Word::Point, "spdk", line);
    asked.spdk.as_mut().expect("the road through SPDK").grace = grace;
    let begun = Instant::now();
    if hold > 0 {
        // The uptime is read in hundredths of a second, which the hundredth more covers.
        let until = crate::chaos_harness::tests::up() + Duration::from_millis(hold * 1_000 + 10);
        cell.write("binder-behavior", &bind_until(until));
    }
    let ran = done(&cell.host, Word::Point, &asked, begun);
    let took = begun.elapsed();
    let refusal = ran.expect_err("a run past the limit");
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
    assert_eq!(*of(&record, "refusal"), text(&refusal));
    (refusal, took)
}

/// `unobserved` holds an attempt whose stand-in of fio left no mark to what a slow start alone
/// does to it, ahead of its discard. The stand-in wrote neither its start nor `ready`, took no
/// signal and ran no line of its own. The command ran as long as its limit, and its refusal is
/// one of three, whole. The limit's sentence alone, or with the words for a `fio --version`
/// that it killed: the limit passed ahead of fio's start, each bind was released and the drive
/// is the kernel's. Or the limit's sentence with a fio that SIGINT ended: the signal came ahead
/// of the stand-in's first command, and the drive stays bound with no release. Any other cause,
/// a rung or a second signal fails the case.
fn unobserved(cell: &Cell, limit: u64, took: Duration, refusal: &str) {
    let reached = format!("the command reached its {limit} s");
    let ended = format!(
        "{reached}, and fio ended with signal: 2 (SIGINT), so its drives stay bound: reboot the \
         host ahead of the next bind"
    );
    let ahead = refusal == reached || refusal == format!("{reached} and killed fio");
    assert!(
        took >= Duration::from_secs(limit) && (ahead || refusal == ended),
        "{refusal:?} behind {took:?} is no limit of {limit} s that passed ahead of fio's first line"
    );
    let marks = ["starts", "ready", "signals"].map(|mark| lines(cell, mark));
    assert!(
        marks.iter().all(Vec::is_empty),
        "{marks:?} behind {refusal:?}"
    );
    let order = lines(cell, "order");
    let record = cell.record();
    assert!(items(of(&record, "rungs")).is_empty());
    assert_eq!(*of(&record, "spdk.overstayed_fio"), Value::Null);
    assert_eq!(*of(&record, "spdk.fio_unstopped"), Value::Null);
    match ahead {
        true => {
            let released = ["bind wc-manifest", "bind release"];
            assert!(order.is_empty() || order == released, "{order:?}");
            assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
            assert_eq!(state_dirs(cell), 0);
        }
        false => {
            assert_eq!(order, ["bind wc-manifest"]);
            assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
            assert_eq!(*of(&record, "spdk.fio_killed_by"), Value::Integer(2));
            assert_eq!(state_dirs(cell), 1);
        }
    }
}

#[test]
fn the_limit_ends_fio_by_one_sigint_and_the_drive_goes_back() {
    if !alone("the_limit_ends_fio_by_one_sigint_and_the_drive_goes_back") {
        return;
    }
    bounded(|limit| {
        let _reaped = Reaped;
        let cell = seated("measure-raw-obeys");
        waiting(&cell, OBEYING);
        let line = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let (refusal, took) = limited(&cell, &line, PATIENT, held(limit));
        if written(&cell.at("ready")).is_none() {
            unobserved(&cell, limit, took, &refusal);
            return false;
        }
        assert!(took >= Duration::from_secs(limit), "{took:?}");
        assert_eq!(
            refusal,
            format!("the command reached its {limit} s, and SIGINT ended fio")
        );
        assert_eq!(lines(&cell, "signals"), ["INT"]);
        assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
        assert_eq!(*of(&cell.record(), "spdk.overstayed_fio"), Value::Null);
        assert_eq!(*of(&cell.record(), "spdk.fio_unstopped"), Value::Null);
        assert_eq!(state_dirs(&cell), 0);
        true
    });
}

#[test]
fn an_fio_that_overstays_is_left_running_on_its_bound_drive() {
    if !alone("an_fio_that_overstays_is_left_running_on_its_bound_drive") {
        return;
    }
    bounded(|limit| {
        // The guard stands ahead of the command and of every assertion: the command leaves the
        // fio that overstays to run, on purpose, and whatever ends this attempt ends that fio
        // and its sleeper with it.
        let _reaped = Reaped;
        let cell = seated("measure-raw-overstays");
        waiting(&cell, DEAF);
        let line = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let (refusal, took) = limited(&cell, &line, BRIEF, held(limit));
        let overstayed = format!(
            "the command reached its {limit} s, and SIGINT did not end fio in 500ms; fio may run as \
             process "
        );
        if !refusal.starts_with(&overstayed) {
            unobserved(&cell, limit, took, &refusal);
            return false;
        }
        assert!(took >= Duration::from_secs(limit), "{took:?}");
        // A fio that overstays goes on to its handoff, however late its start was: it writes
        // `ready` and then takes the one SIGINT that the command sent it.
        let cutoff = Instant::now() + PATIENT;
        while lines(&cell, "signals").is_empty() && Instant::now() < cutoff {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(lines(&cell, "signals"), ["INT"]);
        assert!(written(&cell.at("ready")).is_some());
        let id = lines(&cell, "fio.pid").pop().expect("fio's process");
        let id: i32 = id.parse().expect("fio's process");
        let state = crate::process::leader_left_within(
            id.cast_unsigned(),
            Duration::from_millis(200),
            crate::process::POLL,
            &|| false,
        );
        assert_eq!(state.expect("fio's state"), crate::process::Leader::Running);
        let expected = format!(
            "the command reached its {limit} s, and SIGINT did not end fio in 500ms; fio may run as \
             process {id} on its bound drives: reboot the host ahead of the next bind"
        );
        assert_eq!(refusal, expected);
        assert_eq!(lines(&cell, "binds").len(), 1, "no release");
        let record = cell.record();
        assert_eq!(*of(&record, "exit"), Value::Integer(1));
        assert_eq!(
            *of(&record, "spdk.overstayed_fio"),
            Value::Integer(id as u64)
        );
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
        assert_eq!(state_dirs(&cell), 1);
        true
    });
}

#[test]
fn a_run_s_own_bound_and_a_signal_to_the_command_each_send_one_sigint() {
    if !alone("a_run_s_own_bound_and_a_signal_to_the_command_each_send_one_sigint") {
        return;
    }
    let one_sigint = |signal: Option<i32>, limit: u64, cause: &str| {
        let cell = seated("measure-raw-own-bound");
        let line = format!("{} --cpus 0 --limit-s 600 {POINT}", cell.drive(0));
        let asked = asked(&cell, Word::Point, "spdk", &line);
        let end = Instant::now() + Duration::from_secs(600);
        let command = admitted(&cell.host, Word::Point, &asked, end);
        let command = command.expect("the command is admitted");
        let point = asked.point.expect("a point");
        let jobs = command.jobs(Road::Spdk, point, RUNG_S).expect("the jobs");
        let own = (
            Duration::from_secs(42),
            "a run of fio reached its 42 s".to_owned(),
        );
        assert_eq!(allowed(&asked, end, &jobs), Ok(own));
        drop(command);
        let _reaped = Reaped;
        waiting(&cell, OBEYING);
        let interrupt = Interrupt::new();
        let drive = cell.at("drive0").display().to_string();
        let mut drives = [
            Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive"),
        ];
        let spdk = asked.spdk.as_ref().expect("the road through SPDK");
        let mut seats = Seats::admitted(&cell.host, spdk, &drives, &interrupt).expect("the seat");
        let stop = std::thread::scope(|scope| {
            scope.spawn(|| {
                let Some(signal) = signal else { return };
                let cutoff = Instant::now() + PATIENT;
                while !cell.at("ready").exists() && Instant::now() < cutoff {
                    std::thread::sleep(Duration::from_millis(5));
                }
                interrupt.record(signal);
            });
            let bound = || Ok((Duration::from_secs(limit), "the bound".to_owned()));
            seats.run(&mut drives, &asked.fio, &jobs, 8192, bound)
        });
        // The run counts its bound from where fio is granted its time, behind each bind, and
        // the stand-in takes a signal that came ahead of its handoff behind its mark. So a
        // fio that came to its handoff, however late, is held to the one SIGINT and to the
        // cause. A fio that left no mark at all is one that the signal ended ahead of its
        // first command: the run says so, the drive stays bound, and the attempt is run again.
        if written(&cell.at("ready")).is_none() {
            let ended = format!(
                "{cause}, and fio ended with signal: 2 (SIGINT), so its drives stay bound: reboot \
                 the host ahead of the next bind"
            );
            assert_eq!(stop.map(drop), Err(ended));
            let marks = ["starts", "signals"].map(|mark| lines(&cell, mark));
            assert!(marks.iter().all(Vec::is_empty), "{marks:?}");
            assert_eq!(lines(&cell, "order"), ["bind wc-manifest"]);
            return false;
        }
        let expected = format!("{cause}, and SIGINT ended fio");
        assert_eq!(stop.map(drop), Err(expected));
        assert_eq!(lines(&cell, "signals"), ["INT"], "{cause}");
        seats.release(&mut drives).expect("the drive goes back");
        true
    };
    assert!(one_sigint(Some(15), 600, "signal 15 arrived"));
    bounded(|limit| one_sigint(None, limit, "the bound"));
}

const SIGNALED: &str = "KESTRIKE_TEST_MEASURE_RAW_SIGNALED";

#[test]
fn a_sigterm_of_the_command_sends_fio_one_sigint_through_the_command_s_own_handlers() {
    let name = "a_sigterm_of_the_command_sends_fio_one_sigint_through_the_command_s_own_handlers";
    if started_again(SIGNALED).is_some() {
        process::install_handlers().expect("the handlers stand");
        let cell = seated("measure-raw-signaled");
        waiting(&cell, OBEYING);
        cell.write("stop", "");
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a signal");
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
    let mut seats = Seats::admitted(&cell.host, spdk, &drives, &interrupt).expect("the seat");
    let half_a_pause = Duration::from_millis(100);
    let allowed = || {
        let first = fs::metadata(cell.at("binds")).and_then(|asks| asks.modified());
        match first.map(|first| first.elapsed().unwrap_or_default() >= half_a_pause) {
            Ok(true) => Err("the end".to_owned()),
            _ => Ok((Duration::from_secs(60), "the bound".to_owned())),
        }
    };
    let ended = seats.run(&mut drives, "fio", &[], 0, allowed);
    let ended = ended.expect_err("a drive in use");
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
    // The point runs in the cell of the refusal, on the drive that the refusal left, so a
    // refusal that kept the drive fails here. `taken` asks for a cell that no refusal has
    // touched only on a refusal of the point that it discards: the bound's sentence with one of
    // its three ends of fio, where the instant at which the command asked the fixture's clock
    // behind its wait for fio and the instant at which the look found fio's line in `order`,
    // where it found one, both stand at or behind the bound's end.
    let mut refused = Some((cell, line));
    taken("the limit holds the room", || {
        refused.take().unwrap_or_else(|| {
            let mut cell = seated("measure-raw-file-limit");
            cell.host.file_size = || Ok(1_048_577);
            let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
            (cell, line)
        })
    });
}

#[test]
fn the_standard_error_of_kestrike_bind_and_of_fio_has_its_room_ahead_of_their_start() {
    let cell = taken("the point is taken", || {
        let cell = seated("measure-raw-room");
        let noted = "stat -L -c '%b %B' /dev/stderr >> \"$dir/rooms\"\n";
        cell.write("binder-behavior", noted);
        cell.write("spdk-behavior", noted);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        (cell, line)
    });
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
        (behavior, cause, line.to_owned())
    };
    let stopped: Waits = (
        "trap 'echo \"did not shutdown within 10000 milliseconds\" >&2; kill $!; exit 128' INT\n",
        "wait; wait\n",
    );
    let filled = "head -c 1048577 /dev/zero >&2\n";
    let left_bound = |behavior: Result<&str, Waits>, (cause, line): (&str, &str), limit: u64| {
        let _reaped = Reaped;
        let cell = seated("measure-raw-unstopped");
        let hold = match behavior {
            Ok(behavior) => {
                cell.write("spdk-behavior", behavior);
                0
            }
            Err(waits) => {
                waiting(&cell, waits);
                held(limit)
            }
        };
        let asked = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let (refusal, took) = limited(&cell, &asked, PATIENT, hold);
        if behavior.is_err() && written(&cell.at("ready")).is_none() {
            unobserved(&cell, limit, took, &refusal);
            return false;
        }
        let expected = format!(
            "{cause}; its standard error reads {line:?}, so its drives stay bound: reboot the host \
             ahead of the next bind"
        );
        assert_eq!(refusal, expected);
        assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "fio spdk"]);
        let record = cell.record();
        assert!(items(of(&record, "rungs")).is_empty());
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
        assert_eq!(*of(&record, "spdk.fio_unstopped"), text(line));
        assert_eq!(state_dirs(&cell), 1);
        true
    };
    for (behavior, cause, line) in [
        row("failed to start", 128),
        row("did not shutdown within", 1),
        row("Failed to write CC.SHN", 0),
        row("Failed to read the CC register", 0),
        row("Failed to read the CSTS register", 0),
        row("is still attached at shutdown", 1),
        (
            filled.to_owned(),
            ended(0),
            "the file is longer than 1048576 bytes".to_owned(),
        ),
    ] {
        left_bound(Ok(&behavior), (&cause, &line), 600);
    }
    bounded(|limit| {
        let cause = format!("the command reached its {limit} s, and SIGINT ended fio");
        left_bound(Err(stopped), (&cause, "did not shutdown within"), limit)
    });
}

#[test]
fn a_plugin_of_another_spdk_than_the_pinned_one_is_refused_ahead_of_any_act() {
    let install = include_str!("../../../../../spdk-sys/native/install.sh");
    let pinned = install
        .lines()
        .find_map(|line| line.strip_prefix("SPDK_COMMIT="));
    let stated = PLUGIN.rsplit(' ').next().expect("a commit");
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
fn an_fio_that_a_signal_ends_leaves_its_drive_bound() {
    if !alone("an_fio_that_a_signal_ends_leaves_its_drive_bound") {
        return;
    }
    let within: Waits = ("trap 'kill $!; kill -KILL $$' INT\n", "wait; wait\n");
    let killed = |behavior: Result<&str, Waits>, cause: &str, limit: u64| {
        let _reaped = Reaped;
        let cell = seated("measure-raw-killed");
        let hold = match behavior {
            Ok(behavior) => {
                cell.write("spdk-behavior", behavior);
                0
            }
            Err(waits) => {
                waiting(&cell, waits);
                held(limit)
            }
        };
        let line = format!("{} --cpus 0 --limit-s {limit} {POINT}", cell.drive(0));
        let (refusal, took) = limited(&cell, &line, PATIENT, hold);
        if behavior.is_err() && written(&cell.at("ready")).is_none() {
            unobserved(&cell, limit, took, &refusal);
            return false;
        }
        let expected = format!(
            "{cause} with signal: 9 (SIGKILL), so its drives stay bound: reboot the host ahead of \
             the next bind"
        );
        assert!(refusal.starts_with(&expected), "{refusal}");
        assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "fio spdk"]);
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
        assert_eq!(*of(&record, "spdk.fio_killed_by"), Value::Integer(9));
        assert_eq!(*of(&record, "spdk.overstayed_fio"), Value::Null);
        assert_eq!(state_dirs(&cell), 1);
        true
    };
    killed(Ok("kill -KILL $$\n"), "fio ended", 600);
    bounded(|limit| {
        let cause = format!("the command reached its {limit} s, and fio ended");
        killed(Err(within), &cause, limit)
    });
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
fn a_bind_or_a_release_whose_end_is_not_seen_is_followed_by_no_other() {
    let point = ["bind wc-manifest", "fio spdk", "bind release"];
    let unseen = |behavior: &str, order: &[&str], answer: u64| {
        let cell = seated("measure-raw-unseen");
        cell.write("binder-behavior", behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        let answer = Duration::from_secs(answer);
        asked.spdk.as_mut().expect("the road through SPDK").answer = answer;
        let begun = Instant::now();
        let refusal = done(&cell.host, Word::Point, &asked, begun).expect_err("no end");
        let took = begun.elapsed();
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("unknown"));
        let Value::Integer(id) = of(&record, "drives.0.spdk.running_bind") else {
            panic!("no process: {record:?}");
        };
        let _running = Deaf(i32::try_from(*id).expect("a process"));
        assert!(took >= answer, "{took:?}");
        let named = format!("may still move the drive as process {id}");
        assert!(refusal.contains(&named), "{refusal}");
        assert_eq!(state_dirs(&cell), 1);
        let ran = lines(&cell, "order");
        let ran: Vec<&str> = ran.iter().map(String::as_str).collect();
        assert!(order.starts_with(&ran), "{ran:?}");
        ran == order
    };
    for (behavior, order) in [
        ("[ \"$1\" = --release ] || exec sleep 1000\n", &point[..1]),
        ("[ \"$1\" = --release ] && exec sleep 1000\n", &point[..]),
    ] {
        bounded(|answer| unseen(behavior, order, answer));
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
fn a_point_that_reaches_its_limit_in_a_bind_starts_no_further_bind() {
    bounded(|limit| {
        let cell = seated("measure-raw-bind-limit");
        let drives = format!("{} {}", cell.drive(0), cell.drive(1));
        let line = format!("{drives} --cpus 0-1 --limit-s {limit} {POINT}");
        let asked = asked(&cell, Word::Point, "spdk", &line);
        let begun = Instant::now();
        // The binder of a bind waits to the attempt's own end and half a second more, by the
        // kernel's uptime, whenever it was started: an attempt then lasts its limit, and not a
        // start of the binder and the limit again. The uptime is read behind `begun` and in
        // hundredths of a second, which the hundredth more covers.
        let until = crate::chaos_harness::tests::up() + Duration::from_millis(limit * 1_000 + 510);
        cell.write("binder-behavior", &bind_until(until));
        // The event is the first bind's line in the binder's order, found ahead of the limit's
        // end on the clock of `begun`. The command's time is read on its own thread as it
        // returns, ahead of the join with the thread that looks.
        let ((ran, took), began) = seen(
            || !lines(&cell, "order").is_empty(),
            begun + Duration::from_secs(limit),
            || {
                let ran = done(&cell.host, Word::Point, &asked, begun);
                (ran, begun.elapsed())
            },
        );
        let refusal = ran.expect_err("the limit");
        let order = lines(&cell, "order");
        // No attempt holds a second bind, whether or not its first began ahead of the limit.
        assert!(
            order.is_empty() || order == ["bind wc-manifest", "bind release"],
            "{order:?}"
        );
        if !began {
            missed(&cell, limit, took, &refusal);
            return false;
        }
        assert_eq!(refusal, format!("the command reached its {limit} s"));
        assert_eq!(order, ["bind wc-manifest", "bind release"]);
        let record = cell.record();
        assert_eq!(*of(&record, "exit"), Value::Integer(1));
        assert_eq!(*of(&record, "refusal"), text(&refusal));
        true
    });
}

#[test]
fn a_failed_release_behind_a_refused_bind_is_made_once() {
    let cell = seated("measure-raw-once");
    let refusing = "lost=refused\n[[ \"$*\" == *SERIAL1* ]] && \
                    { echo 'kestrike-bind: Posture' >&2; exit 1; }\n";
    cell.write("binder-behavior", refusing);
    let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
    let refusal = ran_within(&cell, Word::Point, ("spdk", &line), BRIEF);
    let refusal = refusal.expect_err("a refused drive");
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
fn a_dangling_record_of_a_bind_keeps_its_directory() {
    let cell = seated("measure-raw-dangling");
    let dangling = "for each in \"$dir\"/run/*; do ln -sfn nowhere \"$each/mappings\"; done\n";
    cell.write("spdk-behavior", dangling);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    ran_within(&cell, Word::Point, ("spdk", &line), BRIEF).expect_err("no release");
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
    ran_within(&cell, Word::Point, ("spdk", &line), BRIEF).expect_err("another drive");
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
    let cell = taken_without("the checked fio runs", &["other"], || {
        let cell = seated("measure-raw-spdk-replaced");
        let swap = "mv \"$dir/fio\" \"$dir/checked\"\n\
                    printf '#!/bin/sh\\ntouch %s/other\\n' \"$dir\" > \"$dir/fio\"\n\
                    chmod 755 \"$dir/fio\"\n";
        let once = format!("[ \"$1\" = --release ] || {{\n{swap}}}\n");
        cell.write("binder-behavior", &once);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        (cell, line)
    });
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
        ("spdk-behavior", Err(DEAF)),
        ("spdk-behavior", Ok("kill -KILL $$\n")),
        ("spdk-behavior", Ok("echo 'failed to start' >&2\n")),
        ("binder-behavior", Ok(unseen)),
    ] {
        let cell = seated("measure-raw-again");
        match behavior {
            Ok(behavior) => cell.write(file, behavior),
            Err(waits) => waiting(&cell, waits),
        }
        let line = format!("{} --cpus 0 --limit-s 600 {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        let spdk = asked.spdk.as_mut().expect("the road through SPDK");
        (spdk.answer, spdk.grace) = (Duration::from_secs(10), BRIEF);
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
        let mut seats = Seats::admitted(&cell.host, spdk, &drives, &interrupt).expect("the seat");
        let bound = || Ok((Duration::from_secs(10), "the bound".to_owned()));
        let first = seats.run(&mut drives, &asked.fio, &jobs, 8192, bound);
        let _deaf = Deaf::of(&cell);
        first.expect_err("an unsafe end");
        let (ran, state) = (lines(&cell, "order"), seats.text() + &seats.drive_text(0));
        let second = seats.run(&mut drives, &asked.fio, &jobs, 8192, bound);
        let second = second.expect_err("no further run");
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
    bounded(|answer| {
        let cell = seated("measure-raw-two-unseen");
        let unseen = "[[ \"$*\" == *SERIAL1* ]] && \
                      { rm -r \"$dir/sys/dev/block/259:1/mq\"; exec sleep 1000; }\n";
        cell.write("binder-behavior", unseen);
        let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        let answer = Duration::from_secs(answer);
        asked.spdk.as_mut().expect("the road through SPDK").answer = answer;
        let refusal = done(&cell.host, Word::Point, &asked, Instant::now()).expect_err("no end");
        let record = cell.record();
        let running = ["drives.0.spdk.running_bind", "drives.1.spdk.running_bind"];
        let running = running.map(|path| match of(&record, path) {
            Value::Integer(id) => Some(Deaf(i32::try_from(*id).expect("a process"))),
            _ => None,
        });
        if running[0].is_some() {
            return false;
        }
        assert!(refusal.contains("may still move the drive"), "{refusal}");
        assert!(!refusal.contains("queues do not read"), "{refusal}");
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
        assert_eq!(*of(&record, "drives.1.spdk.stands"), text("unknown"));
        true
    });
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
    let ahead = |cause: &str| Err(format!("{cause} ahead of fio's end"));
    let killed = "fio ended with signal: 9 (SIGKILL), so its drives stay bound: reboot the host \
                  ahead of the next bind";
    for (script, signal, left, expected) in [
        ("exit 0", Some(15), minute, ahead("signal 15 arrived")),
        ("exit 0", None, Duration::ZERO, ahead("the bound")),
        ("exit 0", None, minute, Ok(ExitStatus::default())),
        (
            "kill -KILL $$",
            Some(15),
            Duration::ZERO,
            Err(killed.to_owned()),
        ),
    ] {
        let drives = [
            Drive::marked(&cell.host, &drive, "SERIAL0", (end, "the limit")).expect("the drive"),
        ];
        let interrupt = Interrupt::new();
        let spdk = asked.spdk.as_ref().expect("the road through SPDK");
        let mut seats = Seats::admitted(&cell.host, spdk, &drives, &interrupt).expect("the seat");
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
fn each_size_of_a_paced_point_polls_on_processors_of_its_own() {
    let cell = seated("measure-raw-apart");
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
        Value::Decimal("3.50".to_owned())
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
fn the_words_that_this_road_takes_of_kestrike_bind_stand_in_the_binder_s_sources() {
    let source = |name: &str| {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        fs::read_to_string(crates.join(name)).expect(name)
    };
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
