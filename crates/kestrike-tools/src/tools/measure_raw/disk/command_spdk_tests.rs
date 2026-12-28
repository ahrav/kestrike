use std::time::Duration;

use super::super::super::drive::Drive;
use super::*;
use crate::process::Interrupt;

const BINDER: &str = r##"#!/bin/bash
dir=${0%/*}
echo "$*" >> "$dir/binds"
echo "bind ${1#--}" >> "$dir/order"
[ -n "$LD_PRELOAD" ] && echo "$LD_PRELOAD" >> "$dir/leaked"
[ -f "$dir/binder-behavior" ] && . "$dir/binder-behavior"
while [ $# -gt 0 ]; do
  case $1 in
    --state-dir) state=$2 ;;
    --serial) serial=$2 ;;
    --volume) volume=$2 ;;
  esac
  shift
done
serial=${serial:-${volume/vol-/vol}}
[ "$(stat -c %a "$state")" = 700 ] || exit 9
if [ -e "$state/mappings" ]; then
  minor=$(cat "$state/mappings")
  [ -n "$lost" ] && exit 0
  mv "$dir/bound$minor" "$dir/sys/dev/block/259:$minor"
  mv "$dir/controller$minor" "$dir/sys/class/nvme/nvme$minor"
  ln -s "../dev/block/259:$minor" "$dir/sys/block/${back:-drive}$minor"
  ln "$dir/drive$minor" "$dir/dev/${back:-drive}$minor"
  rm "$state/mappings"
  exit 0
fi
for block in "$dir"/sys/block/*; do
  read -r own < "$block/device/serial"
  [ "$own" = "$serial" ] || continue
  minor=${block: -1}
  flock -xn "$dir/drive$minor" true || { echo "kestrike-bind: identity: in-use" >&2; exit 1; }
  rm "$block" "$dir/dev/${block##*/}"
  mv "$dir/sys/dev/block/259:$minor" "$dir/bound$minor"
  mv "$dir/sys/class/nvme/nvme$minor" "$dir/controller$minor"
  echo "$minor" > "$state/mappings"
  exit 0
done
echo "kestrike-bind: identity: not-found" >&2
exit 1
"##;

const ENGINE: &str = r##"
if [[ "$*" == *--ioengine=spdk* ]]; then
  echo "fio spdk" >> "$dir/order"
  echo "$LD_PRELOAD" >> "$dir/preload"
  declare -A given
  for word in "$@"; do
    case $word in
      --name=*) name=${word#*=} ;;
      --filename=*) file=${word#*=} ;;
      --numjobs=*)
        for ((each = 0; each < ${word#*=}; each++)); do
          given[$file]=$((given[$file] + 1))
          echo "job $name: $file qid ${given[$file]}"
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
    cell.write(&format!("{pages}/free_hugepages"), &format!("{free}\n"));
    cell.write(&format!("{pages}/resv_hugepages"), "0\n");
}

fn asked(cell: &Cell, word: Word, road: &str, line: &str) -> Asked {
    let at = |name: &str| cell.at(name).display().to_string();
    let line = format!(
        "{line} --road {road} --kind nvme --plugin {} --bind {} --wc-manifest {} --allow-no-iommu \
         --fio {} --record {}",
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
fn a_sweep_on_both_roads_binds_once_a_load_and_names_the_better_road() {
    let cell = seated("measure-raw-both");
    cell.write("binder-behavior", "back=disk\n");
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the sweep ends");
    let order = lines(&cell, "order");
    let mut folded: Vec<&str> = order.iter().map(String::as_str).collect();
    folded.dedup();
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
    assert_eq!(*of(held, "device_in_flight"), Value::Integer(8));
    let given = [1, 2].map(Value::Integer).to_vec();
    assert_eq!(*of(wide, "queue_ids"), Value::Array(given));
    assert_eq!(state_dirs(&cell), 0);
    let mut preload = lines(&cell, "preload");
    preload.dedup();
    assert_eq!(preload, [cell.at("plugin.so").display().to_string()]);
    assert!(!cell.at("leaked").exists(), "the binder saw the plugin");
}

#[test]
fn a_point_on_two_drives_binds_each_in_a_directory_and_under_a_name_of_its_own() {
    let cell = seated("measure-raw-two");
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
        assert_eq!(of("rungs.#.requests_per_s"), Value::Integer(2_000));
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
    let line = format!("{drive} {COMMON} {POINT}");
    ran(&cell, Word::Point, "spdk", &line).expect("the point is taken");
    let bind = &lines(&cell, "binds")[0];
    assert!(bind.contains("--volume vol-0123456789abcdef0 "), "{bind}");
    assert!(!bind.contains("--serial"), "{bind}");
}

#[test]
fn a_drive_that_the_binder_refuses_reads_none_and_the_kernel_s_plateau_stands() {
    let cell = seated("measure-raw-none");
    let refusing = "[ \"$1\" = --release ] || { echo 'kestrike-bind: Posture' >&2; exit 1; }\n";
    cell.write("binder-behavior", refusing);
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect("the kernel's sweep ends");
    assert_eq!(lines(&cell, "binds").len(), 1);
    let record = cell.record();
    let reason = "exit status: 1: kestrike-bind: Posture";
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
fn a_binder_with_no_answer_ends_the_sweep_and_leaves_no_ceiling() {
    for (said, status) in [
        ("identity: unverifiable what=rings-moving", 1),
        ("Lock(Kind(WouldBlock))", 75),
        ("identity: in-use device=drive0", 1),
    ] {
        let cell = seated("measure-raw-no-answer");
        let busy = format!("echo 'kestrike-bind: {said}' >&2; exit {status}\n");
        cell.write("binder-behavior", &busy);
        let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
        let refusal = ran(&cell, Word::Sweep, "both", &line).expect_err(said);
        let expected = format!(
            "kestrike-bind gives no answer on the drive: exit status: {status}: \
             kestrike-bind: {said}"
        );
        assert_eq!(refusal, expected);
        let record = cell.record();
        assert_eq!(*of(&record, "drives.0.spdk.refused"), Value::Null);
        assert_eq!(*of(&record, "drives.0.spdk.stands"), text("kernel"));
        assert_eq!(*of(&record, "climbs.0.bound"), text("drive"));
        assert_eq!(*of(&record, "ceilings.0.ceiling"), Value::Null);
        let asks = lines(&cell, "binds").len();
        assert_eq!(asks > 1, said.contains("in-use"), "{said}: {asks} asks");
        assert!(asks <= 6, "{asks} asks in one second");
        assert_eq!(state_dirs(&cell), 0);
    }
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
fn a_drive_that_does_not_come_back_is_recorded_as_bound() {
    let cell = seated("measure-raw-lost");
    cell.write("binder-behavior", "lost=1\n");
    let line = format!("{} {COMMON} {POINT}", cell.drive(0));
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a lost drive");
    assert!(refusal.contains("\"SERIAL0\" stands bound in"), "{refusal}");
    let record = cell.record();
    assert_eq!(*of(&record, "exit"), Value::Integer(1));
    assert_eq!(*of(&record, "drives.0.spdk.stands"), text("bound"));
    assert_eq!(state_dirs(&cell), 1);
}

#[test]
fn a_drive_with_no_block_device_is_refused_as_absent_ahead_of_any_act() {
    let cell = seated("measure-raw-absent");
    fs::remove_file(cell.at("drive0")).expect("the node goes");
    let line = format!("{} --condition fresh {COMMON}", cell.drive(0));
    ran(&cell, Word::Sweep, "both", &line).expect_err("an absent drive");
    assert!(lines(&cell, "order").is_empty() && !cell.at("record").exists());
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
    ran(&cell, Word::Sweep, "both", &line).expect_err("the pages run short");
    let record = cell.record();
    let climbs = items(of(&record, "climbs")).iter();
    let last = climbs.filter(|climb| *of(climb, "size") == Value::Integer(1 << 20));
    let last: Vec<_> = last
        .filter(|climb| *of(climb, "road") == text("spdk"))
        .collect();
    assert_eq!(*of(last[0], "bound"), text("unsettled"));
    assert_eq!(items(of(last[0], "rungs")).len(), 2);
    assert_eq!(*of(last[0], "pages.needed"), Value::Integer(258));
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
    assert!(Path::new("/proc").join(id.to_string()).exists());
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
fn a_queue_s_depth_ends_within_three_quarters_and_the_climb_at_the_drive_s_queues() {
    for (sqsize, count, depth) in [("127", "49", 64), ("63", "3", 32), ("1023", "49", 128)] {
        let cell = seated("measure-raw-depth");
        cell.write("proc/self/status", "Cpus_allowed_list:\t0-3\n");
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
        ran(&cell, Word::Sweep, "spdk", &line).expect_err("the second climb's end");
        let record = cell.record();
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
    let cell = seated("measure-raw-queues");
    let line = format!("{} --cpus 0-3 --limit-s 600 {POINT}", cell.drive(0));
    cell.fact(0, "device/queue_count", "2\n");
    let line = line.replace("--queues 1", "--queues 2");
    let refusal = ran(&cell, Word::Point, "spdk", &line).expect_err("a queue too many");
    assert!(
        refusal.contains("takes 2 I/O queues of a drive, and one grants 1"),
        "{refusal}"
    );
    assert!(lines(&cell, "order").is_empty() && state_dirs(&cell) == 0);
}
