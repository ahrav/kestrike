use std::cell::Cell;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::super::gate::WORDS;
use super::{Asked, Owner, Ran};
use crate::hardware_host::{Clocks, System};
use crate::paths::tests::Scratch;
use crate::tools::measure_raw::processors;

const STEPPED: &str = r#"
go=${KESTRIKE_CELL_STEP%,*}; ready=${KESTRIKE_CELL_STEP#*,}
trap 'echo signalled; exit 9' TERM INT HUP
while read -r name value; do
  [ "$name" = Cpus_allowed_list: ] && echo "cpus $value"
done < /proc/self/status
ls -l /proc/$$/fd
for word in load steady saturation; do
  if [ "$FAULT" = "$KESTRIKE_CELL_ADMITTED_SERIAL $word" ]; then echo "measure: $word is refused" >&2; exit 3; fi
  eval "echo $word >&$ready"
  if ! eval "read -r held <&$go"; then echo "closed at $word"; exit 4; fi
  echo "$KESTRIKE_CELL_ADMITTED_SERIAL $held" >> "$LOG"
done
"#;

fn allowed() -> Vec<u32> {
    let status = fs::read_to_string("/proc/self/status").expect("the status reads");
    let mut lines = status.lines();
    let list = lines.find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
    processors(list.expect("the list").trim()).expect("processors")
}

fn asked(scratch: &Path, fault: &str) -> Asked {
    let cpus = allowed();
    let owner = |(at, serial): (usize, &str)| {
        let mut own: Vec<u32> = [2 * at, 2 * at + 1].map(|at| cpus[at % cpus.len()]).into();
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
    ];
    Asked {
        program: "/bin/bash".into(),
        args: vec!["-c".into(), STEPPED.into()],
        environ: environ.map(|(name, value)| (name.into(), value)).into(),
        owners: ["A", "B", "C"].into_iter().enumerate().map(owner).collect(),
        dir: scratch.join("run"),
        pages: 5,
        words: &WORDS[..3],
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
    let asked = asked(&scratch.0, "");
    let ran = asked.ran(&now_us, &free).expect("the owners run");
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
        let mode = fs::metadata(state)
            .expect("the state directory")
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o700);
    }
    assert_eq!(pipes.len(), 6, "two owners hold one pipe");
    assert!(asked.ran(&now_us, &free).is_err(), "the directory is taken");
}

#[test]
fn an_early_end_closes_the_other_gates_and_signals_no_owner() {
    let scratch = Scratch::new("measure-host-start");
    let asked = asked(&scratch.0, "B steady");
    let ran = asked.ran(&now_us, &free).expect("the owners run");
    let why = ran.refusal.as_deref();
    let own = "owner 1 ended its gate behind 1 words; the first line of owner 1's error is: \
               measure: steady is refused";
    assert_eq!(why, Some(own));
    assert_eq!(
        exits(&ran),
        [(Some(4), None), (Some(3), None), (Some(4), None)]
    );
    for at in [0, 2] {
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
    let ran = asked.ran(&now_us, &free).expect("the call ends");
    let why = ran.refusal.as_deref().expect("a refusal");
    assert!(why.starts_with("owner 0 does not start: "), "{why}");
    assert_eq!(exits(&ran), [(None, None); 3]);
}

#[test]
fn an_owner_past_the_limit_is_left_running_unsignalled_and_named() {
    let scratch = Scratch::new("measure-host-start");
    let mut asked = asked(&scratch.0, "");
    let fifo = scratch.0.join("hold");
    let hold = format!(
        "trap 'exit 9' TERM INT HUP; until [ -e {fifo:?} ]; do sleep 0.05; done; \
         echo whole >> \"$LOG\""
    );
    asked.args = vec!["-c".into(), hold.into()];
    let (first, reads) = (now_us().expect("the clock"), Cell::new(0));
    let stepped = || {
        reads.set(reads.get() + 1);
        Ok(first + if reads.get() > 3 { asked.limit_us } else { 0 })
    };
    let ran = asked.ran(&stepped, &free).expect("the call ends");
    let why = ran.refusal.as_deref();
    assert_eq!(why, Some("the command reached its limit"));
    assert_eq!(exits(&ran), [(None, None); 3]);
    for owner in &ran.owners {
        let pid = owner.pid.expect("a started owner");
        assert!(Path::new(&format!("/proc/{pid}")).exists());
    }
    fs::write(&fifo, "").expect("the owners are let go");
    let log = || fs::read_to_string(scratch.0.join("log")).unwrap_or_default();
    let whole = (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        log().matches("whole").count() == 3
    });
    assert!(whole, "an owner did not outlive the command: {:?}", log());
}

#[test]
fn an_owner_of_a_local_kind_gets_its_drive_s_serial_and_a_cache_name_of_its_own() {
    let given = |kind: Option<&str>, serials: [&str; 2]| {
        let scratch = Scratch::new("measure-host-start");
        let mut asked = asked(&scratch.0, "");
        asked.args[1] =
            "echo \"${KESTRIKE_CELL_VOLUME-unset} ${KESTRIKE_CELL_SERIAL-unset}\"".into();
        let kind = kind.map(|kind| ("KESTRIKE_CELL_KIND".into(), kind.into()));
        asked.environ.extend(kind);
        asked.owners.truncate(2);
        for (owner, serial) in asked.owners.iter_mut().zip(serials) {
            serial.clone_into(&mut owner.serial);
        }
        asked.ran(&now_us, &free).expect("the owners run");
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
    let ran = own.ran(&now_us, &opened).expect("the owner runs");
    assert_eq!((ran.refusal.as_deref(), ran.asks, asks.get()), (None, 4, 4));
    assert_eq!(exits(&ran), [(Some(0), None)]);
    let log = fs::read_to_string(scratch.0.join("log")).expect("the owner's log");
    assert_eq!(log.lines().count(), 3, "one start: {log}");
    let scratch = Scratch::new("measure-host-start");
    let own = asked(&scratch.0, "");
    let clock = Cell::new(0);
    let late = || {
        clock.set(clock.get() + 100_000_000);
        Ok(clock.get())
    };
    let stays = |_: &str| Ok(Some("process 71".to_owned()));
    let ran = own.ran(&late, &stays).expect("the wait ends");
    let why = "the drive A is held by process 71, at each of 2 asks to the last";
    assert_eq!((ran.refusal.as_deref(), ran.asks), (Some(why), 2));
    assert_eq!(exits(&ran), [(None, None); 3]);
    assert!(!own.dir.join("owner-0").exists() && !scratch.0.join("log").exists());
    let scratch = Scratch::new("measure-host-start");
    let own = asked(&scratch.0, "");
    clock.set(0);
    let unread = |_: &str| Err(std::io::Error::from_raw_os_error(libc::EACCES));
    let ran = own.ran(&late, &unread).expect("the wait ends");
    let why = ran.refusal.as_deref().expect("a refusal");
    assert!(why.starts_with("who holds A is not read: "), "{why}");
    assert_eq!(exits(&ran), [(None, None); 3]);
}
