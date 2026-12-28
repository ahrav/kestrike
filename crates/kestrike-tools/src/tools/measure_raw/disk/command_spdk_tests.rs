use std::os::unix::process::CommandExt;
use std::time::Duration;

use super::super::super::drive::Drive;
use super::*;
use crate::process::Interrupt;

const BINDER: &str = r##"#!/bin/bash
dir=${0%/*}
echo "$*" >> "$dir/binds"
echo "bind ${1#--}" >> "$dir/order"
[ -n "$LD_PRELOAD" ] && echo "$LD_PRELOAD" >> "$dir/leaked"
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
  minor=$(cat "$state/minor")
  rm "$state/mappings"
  case $lost in
    gone) ;;
    late) (sleep 0.3; restore) > /dev/null 2>&1 & ;;
    *) restore ;;
  esac
  exit 0
fi
[ -e "$state/mappings" ] && { echo "kestrike-bind: AlreadyBound" >&2; exit 1; }
for block in "$dir"/sys/block/*; do
  read -r own < "$block/device/serial"
  [ "$own" = "$serial" ] || continue
  minor=${block: -1}
  flock -xn "$dir/drive$minor" true || { echo "kestrike-bind: identity: in-use" >&2; exit 1; }
  echo "$minor" > "$state/minor"
  {
    echo "format=4"
    echo "nvme.volume=$volume"
    echo "nvme.bdf=${moved:-$(cat "$block/device/address")}"
    echo "nvme.nsid=$(cat "$block/nsid")"
    echo "nvme.sector_size=512"
    echo "nvme.capacity=$(stat -c %s "$dir/drive$minor")"
    echo "nvme.original_driver=nvme"
    echo "nvme.original_override="
    echo "nvme.kind=$kind"
    echo "nvme.serial=$serial"
    echo "nvme.pci=1d0f:8061"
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
  echo "$LD_PRELOAD" >> "$dir/preload"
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

fn seated(label: &str) -> Cell {
    let cell = Cell::new(label);
    crate::stand_in::executable(&cell.at("binder"), BINDER);
    cell.write("behavior", ENGINE);
    for (name, text) in [("plugin.so", "an engine"), ("manifest", "kernel=made\n")] {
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

fn lines(cell: &Cell, name: &str) -> Vec<String> {
    let text = fs::read_to_string(cell.at(name)).unwrap_or_default();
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
    let plugin = sha256::hex(b"an engine");
    assert_eq!(*of(&record, "spdk.plugin_sha256"), text(&plugin));
    let returned = cell.at("dev/disk0").display().to_string();
    assert_eq!(*of(&record, "drives.0.path"), text(&returned));
    let preload = cell.at("plugin.so").display().to_string();
    assert_eq!(lines(&cell, "preload"), [preload]);
    assert!(!cell.at("leaked").exists(), "the binder saw the plugin");
    assert_eq!(state_dirs(&cell), 0);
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
    let bind = &lines(&cell, "binds")[0];
    let own = "--volume vol-0123456789abcdef0 --kind ebs --state-dir ";
    assert!(bind.contains(own), "{bind}");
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
        ("identity: kind-model kind=nvme model=unreadable", 1, false),
        ("identity: kind-pci kind=nvme pci=unreadable", 1, false),
        ("Group", 1, false),
        ("Posture", 1, false),
        ("identity: unverifiable what=rings-moving", 1, false),
        ("Wc(Kernel)", 1, false),
        ("Lock(Kind(WouldBlock))", 75, false),
        ("identity: in-use device=drive0", 1, false),
    ] {
        let cell = seated("measure-raw-refuses");
        let behavior = format!("echo 'kestrike-bind: {said}' >&2; exit {status}\n");
        cell.write("binder-behavior", &behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err(said);
        let reason = format!("exit status: {status}: kestrike-bind: {said}");
        let (told, refused) = match refuses {
            true => ("refuses the drive", text(&reason)),
            false => ("gives no answer on the drive", Value::Null),
        };
        assert_eq!(refusal, format!("kestrike-bind {told}: {reason}"));
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.refused"), refused);
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
        let asks = lines(&cell, "binds").len();
        assert_eq!(asks > 1, said.contains("in-use"), "{said}: {asks} asks");
        assert!(asks <= 6, "{asks} asks in one second");
        assert_eq!(state_dirs(&cell), 0);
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
    pages(&cell, 256);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a page too few");
    let expected = "the run needs 257 free pages of 2 MiB, and the host has 256";
    assert_eq!(refusal, expected);
    assert!(lines(&cell, "binds").is_empty() && state_dirs(&cell) == 0);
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
        ran(&cell, Word::Point, "spdk", &line).expect(said);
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
    let cell = seated("measure-raw-asks");
    let busy = "echo 'kestrike-bind: identity: in-use device=drive0' >&2; exit 1\n";
    cell.write("binder-behavior", busy);
    let line = format!("{} --cpus 0 --limit-s 1 {POINT}", cell.drive(0));
    let mut asked = asked(&cell, Word::Point, "spdk", &line);
    let spdk = asked.spdk.as_mut().expect("the road through SPDK");
    spdk.settle = Duration::from_secs(20);
    let begun = Instant::now();
    let refusal = done(&cell.host, Word::Point, &asked, begun).expect_err("a drive in use");
    assert!(refusal.contains("identity: in-use"), "{refusal}");
    assert!(
        begun.elapsed() < Duration::from_secs(10),
        "{:?}",
        begun.elapsed()
    );
}

#[test]
fn a_drive_that_does_not_come_back_is_recorded_with_its_rung_and_by_what_its_bind_left() {
    for (lost, stands, directories) in [("refused", "bound", 1), ("gone", "unheld", 0)] {
        let cell = seated("measure-raw-lost");
        cell.write("binder-behavior", &format!("lost={lost}\n"));
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a lost drive");
        let order = ["bind wc-manifest", "fio spdk", "bind release"];
        assert_eq!(lines(&cell, "order"), order);
        let bound = refusal.contains("\"SERIAL0\" stands bound in");
        assert_eq!(bound, lost == "refused", "{refusal}");
        assert_eq!(
            refusal.contains("failed: exit status: 1"),
            bound,
            "{refusal}"
        );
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
fn a_drive_with_no_block_device_is_refused_as_absent_ahead_of_any_act() {
    let cell = seated("measure-raw-absent");
    fs::remove_file(cell.at("drive0")).expect("the node goes");
    let line = format!("{} --condition fresh {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("an absent drive");
    let absent = format!("{:?}: No such file", cell.at("drive0"));
    assert!(refusal.starts_with(&absent), "{refusal}");
    assert!(lines(&cell, "order").is_empty() && !cell.at("record").exists());
}

const DEAF: &str = "trap 'echo INT >> \"$dir/signals\"' INT\n\
                    trap 'echo other >> \"$dir/signals\"' TERM HUP QUIT\n\
                    sleep 20 & for turn in 1 2 3; do wait; done\n";
const OBEYING: &str = "trap 'echo INT >> \"$dir/signals\"; exit 128' INT\n\
                       trap 'echo other >> \"$dir/signals\"' TERM HUP QUIT\n\
                       sleep 20 & for turn in 1 2 3; do wait; done\n";

struct Deaf(i32);

impl Drop for Deaf {
    fn drop(&mut self) {
        // SAFETY: `kill` takes two integers and touches no memory of the caller.
        unsafe { libc::kill(self.0, libc::SIGKILL) };
    }
}

#[test]
fn the_limit_ends_fio_by_one_sigint_and_the_drive_goes_back() {
    let cell = seated("measure-raw-obeys");
    cell.write("spdk-behavior", OBEYING);
    let line = format!("{} --cpus 0 --limit-s 2 {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a run past the limit");
    assert_eq!(refusal, "the command reached its 2 s, and SIGINT ended fio");
    assert_eq!(lines(&cell, "signals"), ["INT"]);
    assert_eq!(*of(&cell.record(), "drives.0.spdk.stands"), text("kernel"));
    assert_eq!(*of(&cell.record(), "spdk.overstayed_fio"), Value::Null);
    assert_eq!(state_dirs(&cell), 0);
}

#[test]
fn an_fio_that_overstays_is_left_running_on_its_bound_drive() {
    let cell = seated("measure-raw-overstays");
    cell.write("spdk-behavior", DEAF);
    let line = format!("{} --cpus 0 --limit-s 2 {POINT}", cell.drive(0));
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
        "the command reached its 2 s, and SIGINT did not end fio in 500ms; fio may run as process \
         {id} on its bound drives: reboot the host ahead of the next bind"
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
}

#[test]
fn a_run_s_own_bound_and_a_signal_to_the_command_each_send_one_sigint() {
    let line = |cell: &Cell| format!("{} --cpus 0 --limit-s 600 {POINT}", cell.drive(0));
    let cell = seated("measure-raw-own-bound");
    let asked = asked(&cell, Word::Point, "spdk", &line(&cell));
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
        (None, Duration::from_millis(1_500), "the bound"),
        (Some(15), Duration::from_secs(600), "signal 15 arrived"),
    ] {
        let _ = fs::remove_file(cell.at("signals"));
        let interrupt = Interrupt::new();
        let drive = cell.at("drive0").display().to_string();
        let mut drives = [Drive::marked(&cell.host, &drive, "SERIAL0", end).expect("the drive")];
        let spdk = asked.spdk.as_ref().expect("the road through SPDK");
        let mut seats = Seats::admitted(&cell.host, spdk, &drives, &interrupt).expect("the seat");
        let stop = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(1_500));
                signal
                    .into_iter()
                    .for_each(|signal| interrupt.record(signal));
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
    let in_use = "echo 'kestrike-bind: identity: in-use' >&2; exit 1\n";
    cell.write("binder-behavior", in_use);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let asked = asked(&cell, Word::Point, "spdk", &line);
    let end = Instant::now() + Duration::from_secs(60);
    let drive = cell.at("drive0").display().to_string();
    let mut drives = [Drive::marked(&cell.host, &drive, "SERIAL0", end).expect("the drive")];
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
    let ended = String::from(ended.expect_err("a drive in use"));
    assert!(ended.contains("identity: in-use"), "{ended}");
    assert_eq!(lines(&cell, "binds").len(), 1);
}

#[test]
fn an_fio_that_a_signal_ends_leaves_its_drive_bound() {
    let within = "trap 'kill -KILL $$' INT\nsleep 20 & wait; wait\n";
    for (behavior, cause) in [
        ("kill -KILL $$\n", "fio ended"),
        (within, "the command reached its 2 s, and fio ended"),
    ] {
        let cell = seated("measure-raw-killed");
        cell.write("spdk-behavior", behavior);
        let line = format!("{} --cpus 0 --limit-s 2 {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a killed fio");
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
    }
}

#[test]
fn a_bind_of_another_drive_than_the_marked_one_starts_no_fio() {
    for (behavior, cause) in [
        ("moved=0000:99:00.0\n", "bound another drive"),
        (
            "[ \"$1\" = --release ] || exit 0\n",
            "the record of the bind",
        ),
    ] {
        let cell = seated("measure-raw-moved");
        cell.write("binder-behavior", behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err(cause);
        assert!(refusal.contains(cause), "{refusal}");
        assert!(!lines(&cell, "order").contains(&"fio spdk".to_owned()));
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.refused"), Value::Null);
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
    }
}

#[test]
fn a_bind_or_a_release_whose_end_is_not_seen_is_followed_by_no_other() {
    let point = ["bind wc-manifest", "fio spdk", "bind release"];
    for (behavior, order) in [
        ("[ \"$1\" = --release ] || exec sleep 5\n", &point[..1]),
        ("[ \"$1\" = --release ] && exec sleep 5\n", &point[..]),
    ] {
        let cell = seated("measure-raw-unseen");
        cell.write("binder-behavior", behavior);
        let line = format!("{} {COMMON} {POINT}", cell.drive(0));
        let mut asked = asked(&cell, Word::Point, "spdk", &line);
        asked.spdk.as_mut().expect("the road through SPDK").answer = Duration::from_secs(1);
        let refusal = done(&cell.host, Word::Point, &asked, Instant::now()).expect_err("no end");
        assert_eq!(lines(&cell, "order"), order);
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("unknown"));
        let Value::Integer(id) = of(&record, "drives.0.spdk.running_bind") else {
            panic!("no process: {record:?}");
        };
        let named = format!("may still move the drive as process {id}");
        assert!(refusal.contains(&named), "{refusal}");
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
fn a_point_that_reaches_its_limit_in_a_bind_starts_no_further_bind() {
    let cell = seated("measure-raw-bind-limit");
    cell.write("binder-behavior", "[ \"$1\" = --release ] || sleep 3.5\n");
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    let line = format!("{drives} --cpus 0-1 --limit-s 3 {POINT}");
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("the limit");
    assert_eq!(refusal, "the command reached its 3 s");
    assert_eq!(lines(&cell, "order"), ["bind wc-manifest", "bind release"]);
}

#[test]
fn a_failed_release_behind_a_refused_bind_is_made_once() {
    let cell = seated("measure-raw-once");
    let refusing = "lost=refused\n[[ \"$*\" == *SERIAL1* ]] && \
                    { echo 'kestrike-bind: Posture' >&2; exit 1; }\n";
    cell.write("binder-behavior", refusing);
    let line = format!("{} {} {COMMON} {POINT}", cell.drive(0), cell.drive(1));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a refused drive");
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
    let cell = seated("measure-raw-rebuilt");
    let rebuilt = "echo rebuilt > \"$dir/next\"; mv \"$dir/next\" \"$dir/plugin.so\"\n";
    cell.write("spdk-behavior", rebuilt);
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("another plugin");
    assert!(
        refusal.contains("is another file than the one digested"),
        "{refusal}"
    );
    let record = cell.record();
    assert!(items(of(&record, "rungs")).is_empty());
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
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
fn a_signal_that_came_ahead_of_fio_s_end_refuses_the_run() {
    let cell = seated("measure-raw-ready");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let asked = asked(&cell, Word::Point, "spdk", &line);
    let end = Instant::now() + Duration::from_secs(600);
    let drive = cell.at("drive0").display().to_string();
    let drives = [Drive::marked(&cell.host, &drive, "SERIAL0", end).expect("the drive")];
    let interrupt = Interrupt::new();
    let spdk = asked.spdk.as_ref().expect("the road through SPDK");
    let mut seats = Seats::admitted(&cell.host, spdk, &drives, &interrupt).expect("the seat");
    let mut child = std::process::Command::new("/bin/true")
        .process_group(0)
        .spawn()
        .expect("a child");
    let (minute, poll) = (Duration::from_secs(60), crate::process::POLL);
    let left = crate::process::leader_left_within(child.id(), minute, poll, &|| false);
    assert_eq!(left.expect("its state"), crate::process::Leader::Exited);
    interrupt.record(15);
    let watched = seats.watched(&mut child, minute, "the bound".to_owned());
    let expected = "signal 15 arrived ahead of fio's end";
    assert_eq!(watched, Err(expected.to_owned()));
    assert!(seats.text().contains("\"overstayed_fio\": null"));
}

#[test]
fn each_size_of_a_paced_point_polls_on_processors_of_its_own() {
    let cell = seated("measure-raw-apart");
    cell.write("proc/self/status", "Cpus_allowed_list:\t0-5\n");
    for cpu in 2..6 {
        cell.fact(0, &format!("mq/{}/cpu{cpu}", cpu % 2), "");
    }
    let (drive, workload) = (cell.drive(0), workload());
    let shape = "--load random-read --depth 2 --queues 2 --rate 1000 --limit-s 600";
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
    let shared = seated("measure-raw-shared-queue");
    shared.write("queue-ids", "1 2 1 4 5 6\n");
    shared.write("proc/self/status", "Cpus_allowed_list:\t0-5\n");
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
    cell.write("binder-behavior", "back=disk\n");
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the sweep ends");
    let order = lines(&cell, "order");
    let mut folded: Vec<&str> = order.iter().map(String::as_str).collect();
    folded.dedup_by(|next, prior| next == prior && next.starts_with("fio "));
    let made = ["fio discard", "fio fill"];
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
    let plugin = sha256::hex(b"an engine");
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
    for (at, load, last) in [(9, "sequential-write", 21), (18, "mixed-95-5", 20)] {
        assert_eq!(*of(&ceilings[at], "load"), text(load));
        for (road, held) in [4_u64, 8].into_iter().enumerate() {
            let of = |key: &str| of(&ceilings[at], &format!("roads.{road}.{key}")).clone();
            assert_eq!(of("bytes_per_s"), Value::Integer(held * 1_000 * 4_096));
            assert_eq!(of("p99_ns"), Value::Integer(4_096 + held + last));
        }
    }
    let climbs = items(of(&record, "climbs"));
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
    assert_eq!(preload, [cell.at("plugin.so").display().to_string()]);
    assert!(!cell.at("leaked").exists(), "the binder saw the plugin");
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
    assert_eq!(*of(&record, "climbs.0.bound"), text("drive"));
    assert_eq!(*of(&record, "ceilings.0.ceiling"), Value::Null);
}

#[test]
fn short_memory_ends_a_climb_as_unsettled_with_both_counts() {
    let cell = seated("measure-raw-memory");
    pages(&cell, 256);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    let refusal = ran(&cell, Word::Sweep, "both", &line).expect_err("no road is compared");
    assert_eq!(refusal, "27 loads and sizes hold no ceiling on both roads");
    assert!(lines(&cell, "binds").is_empty());
    let record = cell.record();
    let climbs = items(of(&record, "climbs")).iter();
    let spdk: Vec<_> = climbs
        .filter(|climb| *of(climb, "road") == text("spdk"))
        .collect();
    assert_eq!(spdk.len(), 27);
    assert_eq!(*of(spdk[0], "ran_out"), text("memory"));
    assert_eq!(*of(spdk[0], "pages.needed"), Value::Integer(257));
    assert_eq!(*of(spdk[0], "pages.free"), Value::Integer(256));
    assert_eq!(*of(&record, "ceilings.0.ceiling"), Value::Null);
    let cell = seated("measure-raw-memory-later");
    pages(&cell, 257);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    let refusal = ran(&cell, Word::Sweep, "both", &line).expect_err("the pages run short");
    assert_eq!(refusal, "3 loads and sizes hold no ceiling on both roads");
    let record = cell.record();
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
    let climbs = items(of(&record, "climbs")).iter();
    let last = climbs.filter(|climb| *of(climb, "size") == Value::Integer(1 << 20));
    let last: Vec<_> = last
        .filter(|climb| *of(climb, "road") == text("spdk"))
        .collect();
    assert_eq!(*of(last[0], "bound"), text("unsettled"));
    assert_eq!(items(of(last[0], "rungs")).len(), 2);
    assert_eq!(*of(last[0], "pages.needed"), Value::Integer(258));
    let cell = seated("measure-raw-memory-point");
    pages(&cell, 259);
    let shape = "--load random-read --size 1048576 --depth 2 --queues 2 --condition fresh";
    let drives = format!("{} {}", cell.drive(0), cell.drive(1));
    let line = format!("{drives} --cpus 0-3 --limit-s 600 {shape}");
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a page short");
    assert_eq!(
        refusal,
        "the run needs 260 free pages of 2 MiB, and the host has 259"
    );
    assert!(lines(&cell, "order").is_empty() && !cell.at("record").exists());
}

#[test]
fn a_queue_s_depth_ends_within_three_quarters_and_the_climb_at_the_drive_s_queues() {
    for (sqsize, count, depth) in [
        ("127", "49", 64),
        ("95", "49", 64),
        ("63", "3", 32),
        ("1023", "49", 128),
    ] {
        let cell = seated("measure-raw-depth");
        cell.fact(0, "device/sqsize", &format!("{sqsize}\n"));
        cell.fact(0, "device/queue_count", &format!("{count}\n"));
        cell.write(
            "spdk-behavior",
            "cap=1000000\n[[ $file$name == *-8192 ]] && error=5\n",
        );
        let line = format!(
            "{} --condition fresh --cpus 0-3 --limit-s 600",
            cell.drive(0)
        );
        let refusal = ran(&cell, Word::Sweep, "spdk", &line).expect_err("the second climb's end");
        assert_eq!(refusal, "drive-0-8192: it ended with error 5 in group 0");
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
            _ => (4, "processors and depth"),
        };
        assert_eq!((most, wide), (depth, queues), "{sqsize}");
        assert_eq!(*of(climb, "ran_out"), text(ran_out));
    }
}

#[test]
fn a_sweep_on_both_roads_makes_preconditioned_ahead_of_each_road_s_writes() {
    let cell = seated("measure-raw-passes");
    let line = format!("{} --condition preconditioned {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the sweep ends");
    let order = lines(&cell, "order");
    let mut roads: Vec<&str> = order
        .iter()
        .map(|line| match line.as_str() {
            own @ ("fio pass" | "bind wc-manifest" | "bind release" | "fio spdk") => own,
            _ => "fio kernel",
        })
        .collect();
    roads.dedup_by(|next, prior| next == prior && *next != "fio pass");
    let passes = ["fio pass"; 2];
    let spdk = ["bind wc-manifest", "fio spdk", "bind release"];
    let reads = [&passes[..], &["fio kernel"], &spdk].concat();
    let writes = [&passes[..], &["fio kernel"], &passes, &spdk].concat();
    assert_eq!(roads, [&reads[..], &writes, &writes].concat());
}

#[test]
fn queues_that_spdk_names_of_one_parity_send_the_climb_to_twice_as_many() {
    for (ids, wide, bound, ceiling) in [
        ("1 3 2 4 5 6 7 8", "[48]", "drive", Value::Integer(16_000)),
        ("1 3 5 7 2 4 6 8", "8", "unsettled", Value::Null),
    ] {
        let cell = seated("measure-raw-parity");
        cell.write("proc/self/status", "Cpus_allowed_list:\t0-7\n");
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
fn a_road_is_compared_by_the_rung_that_held_and_not_by_a_burst() {
    let rung = |depth, bytes_per_s, p99_ns| Rung {
        shape: (depth, 1),
        bytes_per_s,
        p99_ns,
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
        rungs: vec![rung(1, 120, 9), rung(2, 100, 20), rung(1, 101, 10)],
    };
    let reached = |bound| climb(bound).reached().expect("a rung");
    let read = |reached: Reached| (reached.bytes_per_s, reached.p99_ns);
    assert_eq!(read(reached(Bound::Drive)), (101, 10));
    assert_eq!(read(reached(Bound::Unsettled("queues"))), (120, 9));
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
