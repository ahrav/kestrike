use std::cell::Cell;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use super::super::gate::{Act, Gate, Heard, WORDS, stepped};
use super::{Asked, Owner, Ran, Started, first_line, heard, mask};
use crate::hardware_host::{Clocks, System};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::tools::measure_raw::processors;

const STEPPED: &str = r#"
go=${KESTRIKE_CELL_STEP%,*}; ready=${KESTRIKE_CELL_STEP#*,}; own=$KESTRIKE_CELL_ADMITTED_SERIAL
trap 'echo signalled; exit 9' TERM INT HUP
until_file() { for _ in {1..400}; do [ -e "$1" ] && return; sleep 0.05; done; exit 8; }
status=$(< /proc/$$/status)
while read -r name value; do
  [ "$name" = Cpus_allowed_list: ] && echo "cpus $value"
  [ "$name" = SigIgn: ] && echo "ignored $value"
done <<< "$status"
echo "stat $(< /proc/$$/stat)"
echo "given $KESTRIKE_CELL_DEVICE $KESTRIKE_CELL_STATE $KESTRIKE_CELL_HUGEPAGES"
ls -l /proc/$$/fd
echo "gate $$ $go"
if [ "$HOLD" ]; then until_file "$HOLD"; fi
for word in ${STEPS:-load steady saturation}; do
  case "$FAULT" in
  "$own $word") echo "measure: $word is refused" >&2; exit 3;;
  "$own $word helper") sleep 8 & exit 3;;
  "$own $word deaf") eval "exec $go<&-; echo $word >&$ready"
    for _ in {1..400}; do [[ $(< "$LOG") == *"A $word"* ]] && break; sleep 0.05; done; sleep 0.5; exit 4;;
  "$own $word cut") eval "printf $word >&$ready; exec $ready>&-";;
  "$own $word mute") eval "echo $word >&$ready; exec $ready>&-"; : > "$LOG.mute";;
  "$own $word moves") mv "$RUN" "$RUN.moved"; mkdir "$RUN"; eval "echo $word >&$ready";;
  *) eval "echo $word >&$ready";;
  esac
  echo "asked $word"
  if ! eval "read -r held <&$go"; then echo "closed at $word"; exit 4; fi
  echo "$own $held" >> "$LOG"
done
if [ "$FAULT" = "$own lingers" ]; then
  (until_file "$LOG.let-go"; eval "echo refill >&$ready") &
  until_file "$LOG.ended.B"; until_file "$LOG.ended.C"
fi
eval "exec $ready>&-"
if eval "read -r held <&$go"; then echo "a word behind the last: $held"; exit 7; fi
: > "$LOG.ended.$own"
case "$FAULT" in
"$own exits") exit 5;;
"$own dies") kill -KILL $$;;
waits) until_file "$LOG.let-go";;
esac
exit 0
"#;

fn allowed() -> Vec<u32> {
    let status = fs::read_to_string("/proc/self/status").expect("the status reads");
    let mut lines = status.lines();
    let list = lines.find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
    processors(list.expect("the list").trim()).expect("processors")
}

fn asked(scratch: &Path, fault: &str) -> Asked {
    let mut cpus = allowed();
    cpus.retain(|cpu| *cpu < super::CPUS_BELOW);
    assert!(
        !cpus.is_empty(),
        "the host lets the case run on no processor below 128"
    );
    let owner = |(at, serial): (usize, &str)| {
        let mut own: Vec<u32> = [2 * at, 2 * at + 1].map(|at| cpus[at % cpus.len()]).into();
        own.sort_unstable();
        own.dedup();
        Owner {
            device: format!("/dev/made{at}"),
            serial: serial.to_owned(),
            cpus: own,
        }
    };
    let environ = [
        ("PATH", "/usr/bin:/bin".into()),
        ("FAULT", fault.into()),
        ("LOG", scratch.join("log").into_os_string()),
        ("RUN", scratch.join("run").into_os_string()),
    ];
    Asked {
        program: "/bin/bash".into(),
        args: vec!["-c".into(), STEPPED.into()],
        environ: environ.map(|(name, value)| (name.into(), value)).into(),
        owners: ["A", "B", "C"].into_iter().enumerate().map(owner).collect(),
        dir: scratch.join("run"),
        pages: 5,
        words: WORDS[..3].to_vec(),
        load_at_us: 0,
        limit_us: 60_000_000,
    }
}

fn now_us() -> std::io::Result<u64> {
    System.monotonic_ns().map(|now| now / 1_000)
}

fn free(_: &str) -> std::io::Result<Option<String>> {
    Ok(None)
}

fn ran(asked: &Asked) -> io::Result<Ran> {
    asked.ran(&now_us, &free, &Interrupt::new())
}

fn log(scratch: &Scratch) -> String {
    fs::read_to_string(scratch.0.join("log")).unwrap_or_default()
}

fn each_exists(paths: &[std::path::PathBuf]) -> bool {
    (0..400).any(|_| {
        thread::sleep(Duration::from_millis(50));
        paths.iter().all(|path| path.exists())
    })
}

fn exits(ran: &Ran) -> Vec<(Option<i32>, Option<i32>)> {
    let owners = ran.owners.iter();
    owners.map(|owner| (owner.exit, owner.signal)).collect()
}

fn said(asked: &Asked, at: usize) -> String {
    fs::read_to_string(asked.dir.join(format!("owner-{at}.out"))).expect("the output is kept")
}

#[test]
fn three_owners_are_released_phase_by_phase_on_their_own_processors_and_pipes() {
    let scratch = Scratch::new("measure-host-start");
    let bits = |mode| fs::set_permissions(&scratch.0, fs::Permissions::from_mode(mode));
    bits(0o2700).expect("a directory whose group its entries take");
    let asked = asked(&scratch.0, "");
    let ran = self::ran(&asked).expect("the owners run");
    assert_eq!(ran.refusal, None);
    assert_eq!(exits(&ran), [(Some(0), None); 3]);
    let words: Vec<_> = ran.released_us.iter().map(|(word, _)| *word).collect();
    assert_eq!(words, WORDS[..3]);
    assert!(ran.released_us.is_sorted_by_key(|(_, at)| *at));
    let log = fs::read_to_string(scratch.0.join("log")).expect("the owners' log");
    let lines: Vec<&str> = log.lines().collect();
    for (word, group) in WORDS.iter().zip(lines.chunks(3)) {
        let mut group = group.to_vec();
        group.sort_unstable();
        let each = ["A", "B", "C"].map(|serial| format!("{serial} {word}"));
        assert_eq!(group, each, "{log}");
    }
    let mut pipes = HashSet::new();
    for (at, owner) in asked.owners.iter().enumerate() {
        let out = said(&asked, at);
        let cpus = out.lines().find_map(|line| line.strip_prefix("cpus "));
        assert_eq!(
            processors(cpus.expect("the owner's processors")),
            Some(owner.cpus.clone())
        );
        let own = out.lines().filter_map(|line| line.split_once("-> pipe:"));
        let own: Vec<String> = own.map(|(_, pipe)| pipe.to_owned()).collect();
        assert_eq!(own.len(), 2, "{out}");
        pipes.extend(own);
        let state = asked.dir.join(format!("owner-{at}"));
        for made in [&asked.dir, &state] {
            let mode = fs::metadata(made)
                .expect("a directory")
                .permissions()
                .mode();
            assert_eq!(mode & 0o7777, 0o700, "{made:?}");
        }
        let given = format!("given /dev/made{at} {} 5\n", state.display());
        assert!(out.contains(&given), "{out}");
        let pid = ran.owners[at].pid.expect("a started owner").to_string();
        let stat = out.lines().find_map(|line| line.strip_prefix("stat "));
        let ids = stat
            .and_then(|stat| stat.rsplit(") ").next())
            .expect("its stat");
        let ids: Vec<&str> = ids.split(' ').skip(2).take(2).collect();
        assert_eq!(ids, [&pid, &pid], "an owner leads its own session");
        let ignored = out.lines().find_map(|line| line.strip_prefix("ignored "));
        let ignored = u64::from_str_radix(ignored.expect("its ignored signals").trim(), 16);
        let pipe = 1 << (libc::SIGPIPE - 1);
        assert_eq!(ignored.expect("a mask") & pipe, pipe, "SIGPIPE is ignored");
    }
    assert_eq!(pipes.len(), 6, "two owners hold one pipe");
    assert!(self::ran(&asked).is_err(), "the directory is taken");
}

#[test]
fn three_owners_of_a_filled_run_stop_and_go_at_its_phases_of_fills_and_close_a_gate_that_names_none()
 {
    let filled = |steps: &str, words: Vec<&'static str>| {
        let scratch = Scratch::new("measure-host-start");
        let mut asked = asked(&scratch.0, "");
        asked.words = words;
        asked.environ.push(("STEPS".into(), steps.into()));
        let ran = self::ran(&asked).expect("the owners run");
        let outs = [0, 1, 2].map(|at| said(&asked, at));
        (ran, log(&scratch), outs)
    };
    for steps in [
        "load fills-load steady saturation",
        "load fills-load fills-back steady saturation",
    ] {
        let (ran, log, _) = filled(steps, stepped(&WORDS[..3], true));
        assert_eq!(ran.refusal, None, "{steps}");
        assert_eq!(exits(&ran), [(Some(0), None); 3], "{steps}");
        let released: Vec<_> = ran.released_us.iter().map(|(word, _)| *word).collect();
        let said: Vec<&str> = steps.split(' ').collect();
        assert_eq!(released, said, "{steps}");
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 3 * said.len(), "{log}");
        for (word, group) in said.iter().zip(lines.chunks(3)) {
            let mut group = group.to_vec();
            group.sort_unstable();
            let each = ["A", "B", "C"].map(|serial| format!("{serial} {word}"));
            assert_eq!(
                group, each,
                "no owner goes on ahead of the last one's stop: {log}"
            );
        }
    }
    let (ran, log, outs) = filled("load fills-load steady saturation", WORDS[..3].to_vec());
    let why = ran.refusal.as_deref().expect("a refusal");
    let named = |owner: usize| format!("owner {owner} wrote \"fills-load\" where steady was due");
    assert!((0..3).any(|owner| why == named(owner)), "{why}");
    assert_eq!(exits(&ran), [(Some(4), None); 3], "no owner is signalled");
    let closed = ["load", "fills-load"].map(|word| format!("closed at {word}\n"));
    for out in outs {
        let at_a_stop = closed.iter().any(|closed| out.ends_with(closed));
        assert!(at_a_stop, "each owner ends at its gate: {out}");
    }
    let past_load = log.lines().filter(|line| !line.ends_with(" load"));
    assert_eq!(
        past_load.count(),
        0,
        "no owner is released past load: {log}"
    );
    assert!(ran.released_us.len() <= 1);
}

#[test]
fn an_early_end_closes_the_other_gates_and_signals_no_owner() {
    let scratch = Scratch::new("measure-host-start");
    let asked = asked(&scratch.0, "C steady");
    let ran = self::ran(&asked).expect("the owners run");
    let why = ran.refusal.as_deref();
    let own = "owner 2 ended its gate behind 1 words; the first line of owner 2's error is: \
               measure: steady is refused";
    assert_eq!(why, Some(own));
    assert_eq!(
        exits(&ran),
        [(Some(4), None), (Some(4), None), (Some(3), None)]
    );
    for at in [0, 1] {
        let out = said(&asked, at);
        assert!(out.ends_with("closed at steady\n"), "{out}");
    }
    assert_eq!(ran.released_us.len(), 1);
}

#[test]
fn a_program_that_does_not_start_leaves_no_owner_waiting() {
    let scratch = Scratch::new("measure-host-start");
    let mut asked = asked(&scratch.0, "");
    asked.program = scratch.0.join("absent").into_os_string();
    let ran = self::ran(&asked).expect("the call ends");
    let why = ran.refusal.as_deref().expect("a refusal");
    assert!(why.starts_with("owner 0 does not start: "), "{why}");
    assert_eq!(exits(&ran), [(None, None); 3]);
}

#[test]
fn an_owner_past_the_limit_is_left_running_unsignalled_and_named() {
    let scratch = Scratch::new("measure-host-start");
    let mut asked = asked(&scratch.0, "");
    let release = scratch.0.join("release");
    let hold = format!(
        "trap 'exit 9' TERM INT HUP; echo up >> \"$LOG\"; for _ in {{1..800}}; do \
         [ -e {release:?} ] && {{ echo whole >> \"$LOG\"; exit; }}; sleep 0.05; done"
    );
    asked.args = vec!["-c".into(), hold.into()];
    let up = || log(&scratch).matches("up").count() == 3;
    let stepped = || Ok(if up() { asked.limit_us } else { 0 });
    let ran = asked
        .ran(&stepped, &free, &Interrupt::new())
        .expect("the call ends");
    let why = ran.refusal.as_deref();
    assert_eq!(why, Some("the command reached its limit"));
    assert_eq!(exits(&ran), [(None, None); 3]);
    for owner in &ran.owners {
        let pid = owner.pid.expect("a started owner");
        assert!(Path::new(&format!("/proc/{pid}")).exists());
        let unread = owner.unread.as_deref();
        assert_eq!(unread, Some("it still ran at the last look"));
    }
    fs::write(&release, "").expect("the owners are let go");
    let whole = (0..200).any(|_| {
        thread::sleep(Duration::from_millis(50));
        log(&scratch).matches("whole").count() == 3
    });
    assert!(
        whole,
        "an owner did not outlive the command: {:?}",
        log(&scratch)
    );
}

#[test]
fn an_owner_of_a_local_kind_gets_its_drive_s_serial_and_a_cache_name_of_its_own() {
    let given = |kind: Option<&str>, serials: [&str; 2]| {
        let scratch = Scratch::new("measure-host-start");
        let mut asked = asked(&scratch.0, "");
        let looks = asked.limit_us / 50_000;
        asked.args[1] = format!(
            "echo \"${{KESTRIKE_CELL_VOLUME-unset}} ${{KESTRIKE_CELL_SERIAL-unset}}\"\n\
             for ((left = {looks}; left > 0; left--)); do\n\
             [ -e \"$RUN/owner-1.out\" ] && break; sleep 0.05\n\
             done"
        )
        .into();
        let kind = kind.map(|kind| ("KESTRIKE_CELL_KIND".into(), kind.into()));
        asked.environ.extend(kind);
        asked.owners.truncate(2);
        for (owner, serial) in asked.owners.iter_mut().zip(serials) {
            serial.clone_into(&mut owner.serial);
        }
        self::ran(&asked).expect("the owners run");
        [0, 1].map(|at| said(&asked, at).trim_end().to_owned())
    };
    let disks = ["AWS1443058ED4B66BB25", "AWS2255A9A263E95AE4E"];
    for kind in ["nvme", "hdd"] {
        let names = given(Some(kind), disks);
        let names = names
            .each_ref()
            .map(|line| line.split_once(' ').expect("two values"));
        assert_eq!(names.map(|(_, serial)| serial), disks, "{kind}");
        for (name, _) in names {
            let digits = name.strip_prefix("vol-").expect("a cache name");
            let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
            assert!(
                (1..=17).contains(&digits.len()) && digits.bytes().all(hex),
                "{name}"
            );
        }
        assert_ne!(names[0].0, names[1].0, "{kind}");
    }
    let volumes = ["vol0a1b2c3d4e5f60718", "vol0a1b2c3d4e5f60719"];
    let own = volumes.map(|volume| format!("{volume} unset"));
    assert_eq!(given(Some("hdd"), volumes), own);
    assert_eq!(given(None, volumes), ["unset unset"; 2]);
}

#[test]
fn a_drive_that_is_held_starts_its_owners_once_when_it_is_free_and_never_while_it_is_not() {
    let scratch = Scratch::new("measure-host-start");
    let mut own = asked(&scratch.0, "");
    own.owners.truncate(1);
    let asks = Cell::new(0);
    let opened = |device: &str| {
        assert_eq!(device, "/dev/made0");
        asks.set(asks.get() + 1);
        assert!(
            !own.dir.join("owner-0").exists(),
            "an owner started ahead of the free drive"
        );
        Ok((asks.get() < 3).then(|| "process 71".to_owned()))
    };
    let ran = own
        .ran(&now_us, &opened, &Interrupt::new())
        .expect("the owner runs");
    assert_eq!((ran.refusal.as_deref(), ran.asks, asks.get()), (None, 4, 4));
    assert_eq!(exits(&ran), [(Some(0), None)]);
    let log = fs::read_to_string(scratch.0.join("log")).expect("the owner's log");
    assert_eq!(log.lines().count(), 3, "one start: {log}");
    let scratch = Scratch::new("measure-host-start");
    let mut own = asked(&scratch.0, "");
    own.owners.truncate(2);
    let asks = Cell::new(0);
    let second = |device: &str| {
        if device == "/dev/made0" {
            asks.set(asks.get() + 1);
            return Ok(None);
        }
        let started = [0, 1].map(|at| own.dir.join(format!("owner-{at}")).exists());
        assert_eq!(
            started,
            [false; 2],
            "an owner started at ask {}",
            asks.get()
        );
        Ok([1, 3]
            .contains(&asks.get())
            .then(|| "process 72".to_owned()))
    };
    let ran = own
        .ran(&now_us, &second, &Interrupt::new())
        .expect("the owners run");
    assert_eq!((ran.refusal.as_deref(), ran.asks, asks.get()), (None, 5, 5));
    assert_eq!(exits(&ran), [(Some(0), None); 2]);
    let scratch = Scratch::new("measure-host-start");
    let own = asked(&scratch.0, "");
    let clock = Cell::new(0);
    let late = || {
        clock.set(clock.get() + 100_000_000);
        Ok(clock.get())
    };
    let stays = |_: &str| Ok(Some("process 71".to_owned()));
    let ran = own
        .ran(&late, &stays, &Interrupt::new())
        .expect("the wait ends");
    let why = "the drive A is held by process 71, at each of 2 asks to the last";
    assert_eq!((ran.refusal.as_deref(), ran.asks), (Some(why), 2));
    assert_eq!(exits(&ran), [(None, None); 3]);
    assert!(!own.dir.join("owner-0").exists() && !scratch.0.join("log").exists());
    let scratch = Scratch::new("measure-host-start");
    let own = asked(&scratch.0, "");
    clock.set(0);
    let unread = |_: &str| Err(std::io::Error::from_raw_os_error(libc::EACCES));
    let ran = own
        .ran(&late, &unread, &Interrupt::new())
        .expect("the wait ends");
    let why = ran.refusal.as_deref().expect("a refusal");
    assert!(why.starts_with("who holds A is not read: "), "{why}");
    assert_eq!(exits(&ran), [(None, None); 3]);
}

#[test]
fn each_processor_below_128_sets_its_own_bit_and_another_is_refused() {
    let set = mask(&[0, 63, 64, 127]).expect("a mask");
    assert_eq!(set[..2], [1 | 1 << 63, 1 | 1 << 63]);
    assert!(set[2..].iter().all(|word| *word == 0));
    assert!(mask(&[0, 128]).is_err());
}

#[test]
fn an_owner_that_the_kernel_gives_fewer_processors_does_not_start_and_closes_the_gates() {
    let scratch = Scratch::new("measure-host-start");
    let mut asked = asked(&scratch.0, "");
    let possible = fs::read_to_string("/sys/devices/system/cpu/possible").expect("the host's list");
    let possible = processors(possible.trim()).expect("processors");
    let absent = (0..super::CPUS_BELOW).find(|cpu| !possible.contains(cpu));
    let own = &mut asked.owners[1].cpus;
    match absent {
        Some(absent) => own.push(absent),
        None => own.clear(),
    }
    let start = Instant::now();
    let ran = self::ran(&asked).expect("the call ends");
    assert!(
        start.elapsed() < Duration::from_secs(30),
        "the limit ended it"
    );
    let why = ran.refusal.as_deref().expect("a refusal");
    assert!(
        why.starts_with("owner 1 does not start: Invalid argument"),
        "{why}"
    );
    assert_eq!(exits(&ran), [(Some(4), None), (None, None), (None, None)]);
    assert!(said(&asked, 0).ends_with("closed at load\n"));
    let pids = ran.owners.iter().map(|owner| owner.pid.is_some());
    assert_eq!(pids.collect::<Vec<_>>(), [true, false, false]);
    assert!(!asked.dir.join("owner-2").exists());
}

#[test]
fn an_owner_that_fails_behind_its_last_word_is_the_refusal() {
    for (fault, end, how) in [
        ("B exits", (Some(5), None), "exit Some(5), signal None"),
        ("B dies", (None, Some(9)), "exit None, signal Some(9)"),
    ] {
        let scratch = Scratch::new("measure-host-start");
        let asked = asked(&scratch.0, fault);
        let ran = self::ran(&asked).expect("the owners run");
        let why = format!("owner 1 of B ended with {how}");
        assert_eq!(ran.refusal, Some(why));
        assert_eq!(exits(&ran), [(Some(0), None), end, (Some(0), None)]);
        assert_eq!(ran.released_us.len(), 3);
    }
}

const ALONE: &str = "KESTRIKE_START_CASE_ALONE";

fn alone() -> bool {
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let own = thread::current()
        .name()
        .expect("the case's name")
        .to_owned();
    let child = Command::new(std::env::current_exe().expect("this executable"))
        .args(["--exact", &own, "--nocapture"])
        .env(ALONE, "1")
        .output()
        .expect("the child starts");
    let said = String::from_utf8_lossy(&child.stdout);
    let passed = child.status.success() && said.contains("1 passed");
    assert!(
        passed,
        "the case alone, with no fork of another that holds its pipes: {child:?}"
    );
    false
}

#[test]
fn a_gate_s_fault_opens_no_phase_and_closes_the_gates_of_the_others() {
    if !alone() {
        return;
    }
    let deaf = "owner 1 takes no word steady behind 1 others: Broken pipe (os error 32)";
    let cut = "owner 2 wrote \"saturation\" with no line feed";
    let helper = "owner 2 exited and left its gate open";
    for (fault, why, words, closed) in [
        ("B steady deaf", deaf, 1, [(0, "saturation"), (2, "steady")]),
        (
            "C saturation cut",
            cut,
            2,
            [(0, "saturation"), (1, "saturation")],
        ),
        ("C steady helper", helper, 1, [(0, "steady"), (1, "steady")]),
    ] {
        let scratch = Scratch::new("measure-host-start");
        let asked = asked(&scratch.0, fault);
        let start = Instant::now();
        let ran = self::ran(&asked).expect("the call ends");
        assert!(start.elapsed() < Duration::from_secs(7), "{fault}");
        assert_eq!(ran.refusal.as_deref(), Some(why));
        assert_eq!(ran.released_us.len(), words, "{fault}");
        for (at, closed) in closed {
            let out = said(&asked, at);
            assert!(
                out.ends_with(&format!("closed at {closed}\n")),
                "{fault}: {out}"
            );
            assert_eq!(exits(&ran)[at], (Some(4), None), "{fault}");
        }
    }
}

#[test]
fn an_owner_that_exits_0_and_leaves_its_gate_open_in_a_helper_is_a_fault() {
    let scratch = Scratch::new("measure-host-start");
    let asked = asked(&scratch.0, "A lingers");
    let ran = self::ran(&asked).expect("the owners run");
    fs::write(scratch.0.join("log.let-go"), "").expect("the helper is let go");
    assert_eq!(exits(&ran), [(Some(0), None); 3]);
    assert_eq!(ran.released_us.len(), 3);
    let why = ran.refusal.as_deref();
    assert_eq!(why, Some("owner 0 exited and left its gate open"));
}

fn child(program: &str) -> Started {
    let mut command = Command::new(program);
    let child = command.stdin(Stdio::piped()).stdout(Stdio::null()).spawn();
    let (child, go) = (child.expect("a child"), None);
    Started { child, go }
}

#[test]
fn an_exited_owner_s_gate_has_one_deadline_whatever_the_others_say_meanwhile() {
    let scratch = Scratch::new("measure-host-start");
    let asked = asked(&scratch.0, "");
    let mut gate = Gate::new(1, &asked.words, 0);
    let mut started = [child("/bin/true")];
    started[0].child.wait().expect("the owner exits");
    let ((said, hears), looks) = (mpsc::channel(), AtomicUsize::new(0));
    let looked = |_: &mut Gate| {
        looks.fetch_add(1, Ordering::SeqCst);
        0
    };
    let behind = || looks.load(Ordering::SeqCst) > 1;
    let (why, freed) = thread::scope(|scope| {
        let others = scope.spawn(|| {
            (0..2_000).any(|_| {
                said.send((0, Heard::Took)).expect("the starter hears");
                thread::sleep(Duration::from_millis(10));
                behind()
            })
        });
        let why = asked.stepped(&mut gate, &mut started, &looked, (&hears, 0));
        (why, others.join().expect("the others end"))
    });
    assert_eq!(
        why.as_deref(),
        Some("owner 0 exited and left its gate open")
    );
    assert!(freed, "the wait ended while the others still spoke");
}

#[test]
fn a_signal_that_arrives_in_the_wait_for_an_exited_owner_s_gate_sends_no_word_behind_it() {
    let scratch = Scratch::new("measure-host-start");
    let mut asked = asked(&scratch.0, "");
    asked.words = WORDS[..1].to_vec();
    let mut gate = Gate::new(2, &asked.words, 0);
    for at in [0, 1] {
        gate.heard(at, Heard::Word("load".to_owned()));
    }
    assert_eq!(gate.act(0), Act::Send(0, "load"));
    gate.heard(0, Heard::Took);
    let (go, words) = mpsc::channel();
    let mut started = [child("/bin/true"), child("/bin/cat")];
    started[0].child.wait().expect("the first owner exits");
    started[1].go = Some(go);
    let ((said, hears), looks) = (mpsc::channel(), Cell::new(0));
    let looked = |gate: &mut Gate| {
        looks.set(looks.get() + 1);
        match looks.get() {
            1 => said.send((0, Heard::End)).expect("the first gate's end"),
            2 => gate.close("signal 15 arrived".to_owned()),
            _ => {
                gate.heard(1, Heard::Took);
                gate.heard(1, Heard::End);
            }
        }
        0
    };
    let why = asked.stepped(&mut gate, &mut started, &looked, (&hears, 60_000_000));
    drop(started[1].child.stdin.take());
    started[1].child.wait().expect("the second owner exits");
    assert_eq!(why.as_deref(), Some("signal 15 arrived"));
    assert!(words.try_recv().is_err(), "the second owner got no word");
}

#[test]
fn an_end_that_is_queued_behind_the_last_word_awaited_opens_no_phase() {
    let scratch = Scratch::new("measure-host-start");
    let mut asked = asked(&scratch.0, "A load mute");
    asked.owners.truncate(1);
    let (mute, held) = (scratch.0.join("log.mute"), Cell::new(false));
    let clock = || {
        if asked.dir.join("owner-0.out").exists() && !held.replace(true) {
            assert!(each_exists(std::slice::from_ref(&mute)), "its gate's end");
            thread::sleep(Duration::from_millis(300));
        }
        now_us()
    };
    let ran = asked.ran(&clock, &free, &Interrupt::new());
    let ran = ran.expect("the call ends");
    let why = "owner 0 ended its gate behind 1 words";
    assert_eq!(ran.refusal.as_deref(), Some(why));
    assert_eq!((ran.released_us.len(), log(&scratch).as_str()), (0, ""));
}

#[test]
fn a_signal_to_the_starter_closes_the_gates_or_is_named_behind_them_and_reaches_no_owner() {
    let scratch = Scratch::new("measure-host-start");
    let own = asked(&scratch.0, "");
    let interrupt = Interrupt::new();
    let clock = || {
        if log(&scratch).matches("load").count() == 3 {
            interrupt.record(libc::SIGTERM);
        }
        now_us()
    };
    let ran = own.ran(&clock, &free, &interrupt).expect("the call ends");
    assert_eq!(ran.refusal.as_deref(), Some("signal 15 arrived"));
    assert_eq!(exits(&ran), [(Some(4), None); 3]);
    assert!((0..3).all(|at| !said(&own, at).contains("signalled")));
    let scratch = Scratch::new("measure-host-start");
    let own = asked(&scratch.0, "waits");
    let interrupt = Interrupt::new();
    let ended = ["A", "B", "C"].map(|own| scratch.0.join(format!("log.ended.{own}")));
    let ran = thread::scope(|scope| {
        scope.spawn(|| {
            assert!(each_exists(&ended), "the gates' ends");
            thread::sleep(Duration::from_millis(300));
            interrupt.record(libc::SIGTERM);
            fs::write(scratch.0.join("log.let-go"), "").expect("the owners are let go");
        });
        own.ran(&now_us, &free, &interrupt).expect("the owners run")
    });
    assert_eq!(exits(&ran), [(Some(0), None); 3]);
    assert_eq!(ran.released_us.len(), 3);
    assert_eq!(ran.refusal.as_deref(), Some("signal 15 arrived"));
}

#[test]
fn no_owner_gets_load_ahead_of_the_instant_asked_and_an_instant_past_the_end_starts_none() {
    let scratch = Scratch::new("measure-host-start");
    let mut own = asked(&scratch.0, "");
    (own.load_at_us, own.limit_us) = (50_000_000, 60_000_000);
    let ready = |at: usize| {
        let out = fs::read_to_string(own.dir.join(format!("owner-{at}.out")));
        out.is_ok_and(|out| out.contains("asked load"))
    };
    let looks = Cell::new(0);
    let clock = || {
        if (0..3).all(ready) {
            looks.set(looks.get() + 1);
        }
        if looks.get() < 5 {
            assert_eq!(log(&scratch), "", "an owner got load ahead of its instant");
            return Ok(1_000);
        }
        Ok(50_000_000)
    };
    let ran = own.ran(&clock, &free, &Interrupt::new());
    let ran = ran.expect("the owners run");
    assert_eq!(
        (ran.refusal.as_deref(), exits(&ran)),
        (None, vec![(Some(0), None); 3])
    );
    assert_eq!(ran.released_us[0], ("load", 50_000_000));
    let scratch = Scratch::new("measure-host-start");
    let mut own = asked(&scratch.0, "");
    own.program = scratch.0.join("absent").into_os_string();
    own.load_at_us = 60_001_000;
    let still = || Ok(1_000);
    let refused = own.ran(&still, &free, &Interrupt::new()).err();
    let refused = refused
        .expect("an instant at the command's end")
        .to_string();
    assert!(
        refused.starts_with("--load-at-us 60001000 is no instant"),
        "{refused}"
    );
    assert!(!own.dir.exists());
    own.load_at_us -= 1;
    assert!(own.ran(&still, &free, &Interrupt::new()).is_ok());
}

#[test]
fn an_exit_that_a_failed_clock_leaves_unread_names_the_clock_and_a_read_one_does_not() {
    let scratch = Scratch::new("measure-host-start");
    let asked = asked(&scratch.0, "");
    let fault = || Err(io::Error::from_raw_os_error(libc::EINVAL));
    let started = |seconds: &str| Started {
        child: Command::new("sleep").arg(seconds).spawn().expect("a child"),
        go: None,
    };
    let mut runs = started("30");
    let ended = asked.ended(0, Some(&mut runs), fault());
    let _ = runs.child.kill().and_then(|()| runs.child.wait());
    let why = "it still ran, and the monotonic clock is not read: Invalid argument (os error 22)";
    assert_eq!((ended.exit, ended.unread.as_deref()), (None, Some(why)));
    let mut whole = started("0");
    whole.child.wait().expect("its end");
    let ended = asked.ended(0, Some(&mut whole), fault());
    assert_eq!((ended.exit, ended.unread), (Some(0), None));
}

#[test]
fn a_clock_that_fails_behind_the_owners_starts_closes_their_gates() {
    let scratch = Scratch::new("measure-host-start");
    let asked = asked(&scratch.0, "");
    let failed = Cell::new(false);
    let clock = || {
        if asked.dir.join("owner-2.out").exists() && !failed.replace(true) {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        now_us()
    };
    let ran = asked.ran(&clock, &free, &Interrupt::new());
    let ran = ran.expect("the call ends");
    let why = "the monotonic clock is not read: Invalid argument (os error 22)";
    assert_eq!(ran.refusal.as_deref(), Some(why));
    assert_eq!(
        (exits(&ran), ran.released_us.len()),
        (vec![(Some(4), None); 3], 0)
    );
}

#[test]
fn a_run_whose_directory_another_took_the_place_of_is_refused() {
    let scratch = Scratch::new("measure-host-start");
    let asked = asked(&scratch.0, "A steady moves");
    let ran = self::ran(&asked).expect("the owners run");
    let why = format!("{:?} names another directory now", asked.dir);
    assert_eq!(ran.refusal, Some(why));
}

fn passed(hears: &Receiver<(usize, Heard)>) -> String {
    let heard = hears.recv_timeout(Duration::from_secs(20));
    match heard.expect("the reader's word").1 {
        Heard::Word(word) => word,
        Heard::Fault(why) | Heard::Untaken(why) => format!("fault: {why}"),
        Heard::Took => "took".to_owned(),
        Heard::End => "end".to_owned(),
    }
}

#[test]
fn a_reader_passes_on_one_word_past_the_phases_and_ends_no_gate_of_an_owner_that_writes_on() {
    let (said, hears) = mpsc::channel();
    let read = |text: &[u8]| {
        let (ready, mut writer) = io::pipe().expect("a pipe");
        let said = said.clone();
        let reader = thread::spawn(move || heard(0, ready, 3, &said));
        writer.write_all(text).expect("the text");
        (writer, reader)
    };
    let (mut writer, reader) = read(&b"load\n".repeat(20_000));
    for _ in 0..4 {
        assert_eq!(passed(&hears), "load");
    }
    writer.write_all(b"load\n").expect("the pipe is read on");
    assert!(hears.try_recv().is_err());
    drop(writer);
    assert_eq!(passed(&hears), "end");
    reader.join().expect("the reader ends");
    let (writer, _) = read(&[b'a'; 100]);
    let cut = passed(&hears);
    assert_eq!(
        cut,
        format!("fault: wrote {:?} with no line feed", "a".repeat(64))
    );
    drop(writer);
}

fn locked(pipe: File) -> UnixStream {
    let (near, far) = UnixStream::pair().expect("a pair");
    let (tell, told) = mpsc::channel();
    thread::spawn(move || {
        let _ = tell.send(File::open("/proc/thread-self/stat"));
        let none = std::ptr::null_mut();
        // SAFETY: The closure owns both descriptors, and `splice` accepts null offsets for a socket and a pipe.
        unsafe { libc::splice(near.as_raw_fd(), none, pipe.as_raw_fd(), none, 1, 0) };
    });
    let stat = told.recv().expect("the thread").expect("its stat");
    let sleeps = |_: i32| {
        use std::os::unix::fs::FileExt;
        thread::sleep(Duration::from_millis(5));
        let mut text = [0; 512];
        let read = stat.read_at(&mut text, 0).expect("the splice waits");
        let text = String::from_utf8_lossy(&text[..read]);
        text.rsplit(") ")
            .next()
            .is_some_and(|rest| rest.starts_with('S'))
    };
    assert!((0..2_000).any(sleeps), "the splice holds the pipe's lock");
    far
}

fn ran_with_the_first_pipe_locked(fault: &str) -> (Scratch, Asked, Ran, UnixStream) {
    let scratch = Scratch::new("measure-host-start");
    let mut asked = asked(&scratch.0, fault);
    let hold = scratch.0.join("hold");
    asked.environ.push(("HOLD".into(), hold.clone().into()));
    asked.limit_us = 4_000_000;
    let lock = Cell::new(None);
    let clock = || {
        let gate = |at: usize| {
            let out = fs::read_to_string(asked.dir.join(format!("owner-{at}.out"))).ok()?;
            let gate = out.lines().find_map(|line| line.strip_prefix("gate "))?;
            gate.split_once(' ')
                .map(|(pid, go)| (pid.to_owned(), go.to_owned()))
        };
        let up = !hold.exists() && (0..3).all(|at| gate(at).is_some());
        if let Some((pid, go)) = gate(0).filter(|_| up) {
            let pipe = OpenOptions::new()
                .write(true)
                .open(format!("/proc/{pid}/fd/{go}"));
            lock.set(Some(locked(pipe.expect("the owner's pipe"))));
            fs::write(&hold, "").expect("the owners go on");
        }
        now_us()
    };
    let start = Instant::now();
    let ran = asked.ran(&clock, &free, &Interrupt::new());
    let ran = ran.expect("the call ends");
    let far = lock.take().expect("the lock was held");
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "the lock held the command"
    );
    (scratch, asked, ran, far)
}

#[test]
fn an_owner_whose_pipe_is_locked_delays_no_other_gate_and_not_the_end() {
    if !alone() {
        return;
    }
    let (_scratch, asked, ran, mut far) = ran_with_the_first_pipe_locked("B load");
    assert_eq!(
        exits(&ran),
        [(None, None), (Some(3), None), (Some(4), None)]
    );
    assert!(said(&asked, 2).ends_with("closed at load\n"));
    let why = ran.refusal.expect("a refusal");
    assert!(
        why.starts_with("owner 1 ended its gate behind 0 words"),
        "{why}"
    );
    far.set_read_timeout(Some(Duration::from_millis(1)))
        .expect("a bound");
    assert!(far.read(&mut [0]).is_err(), "the lock is held to the end");
}

#[test]
fn a_word_that_the_first_owner_s_locked_pipe_does_not_take_reaches_no_owner_behind_it() {
    if !alone() {
        return;
    }
    let (scratch, _asked, ran, mut far) = ran_with_the_first_pipe_locked("");
    assert_eq!(ran.released_us.len(), 0, "no phase opens");
    assert_eq!(log(&scratch), "", "no owner took load");
    assert_eq!(exits(&ran)[0], (None, None));
    let why = ran.refusal.expect("a refusal");
    assert!(why.starts_with("the command reached its limit"), "{why}");
    far.set_read_timeout(Some(Duration::from_millis(1)))
        .expect("a bound");
    assert!(far.read(&mut [0]).is_err(), "the lock is held to the end");
}

#[test]
fn an_error_file_that_is_a_pipe_with_no_writer_gives_no_line_and_a_long_one_its_first() {
    let scratch = Scratch::new("measure-host-start-line");
    let (pipe, long) = (scratch.0.join("pipe"), scratch.0.join("long"));
    let made = Command::new("mkfifo").arg(&pipe).status();
    assert!(made.expect("mkfifo runs").success());
    let (tell, told) = mpsc::channel();
    thread::spawn(move || tell.send(first_line(&pipe)));
    assert_eq!(told.recv_timeout(Duration::from_secs(20)), Ok(None));
    fs::write(&long, format!("\n why\n{}", "x".repeat(5_000))).expect("a long file");
    assert_eq!(first_line(&long).as_deref(), Some(" why"));
    let far = scratch.0.join("far");
    for (blank, line) in [(1_022, Some("wh")), (1_024, None)] {
        fs::write(&far, format!("{}\nwhy\n", " ".repeat(blank - 1))).expect("a late line");
        assert_eq!(first_line(&far).as_deref(), line, "{blank} bytes ahead");
    }
}
