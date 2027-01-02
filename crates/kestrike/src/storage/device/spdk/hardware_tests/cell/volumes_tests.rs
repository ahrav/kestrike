//! The starter releases each phase when every `ebs` owner process reaches it. Each process serves a simulated volume of its own.

super::binding::head_form! {
use std::cell::Cell;
use std::io::{BufRead, BufReader, PipeWriter, Write, pipe};
use std::os::fd::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::binding::spawn_quiet;
use super::counted::{asked, said};
use super::loads::{Ask, Beside, ROW, Tenure, clock};
use super::measure::{handed_closed, taken};
use super::owner_tests::Scratch;
use super::shipped_ebs_tests::{HITS, KEYS, ground, lived_beside, load_drawn};
use super::shipped_tests::BOOT;
use crate::storage::CpuSet;

const UNIT_DIR: &str = "KESTRIKE_VOLUMES_UNIT_DIR";
const UNIT_SEED: &str = "KESTRIKE_VOLUMES_UNIT_SEED";
const LEAVES_EARLY: &str = "KESTRIKE_VOLUMES_LEAVES_EARLY";
const STAYS: &str = "KESTRIKE_VOLUMES_STAYS";
const STEP: &str = "KESTRIKE_CELL_STEP";
const CASES: &str = "storage::device::spdk::hardware_tests::cell::volumes_tests";
const WORDS: [&str; 3] = ["lay", "hits", "hits"];
const WAIT: Duration = Duration::from_secs(120);

fn on_processors_of_its_own(unit: usize) {
    let mut set = CpuSet::current().expect("the unit's processors");
    let permitted: Vec<usize> = set.cpus().collect();
    let above = unit % permitted.len().saturating_sub(2).max(1);
    for processor in permitted.into_iter().rev().take(above) {
        set.remove(processor);
    }
    set.apply_current().expect("the unit takes its processors");
}

fn ran_as_a_unit() -> bool {
    let Some(dir) = std::env::var_os(UNIT_DIR).map(PathBuf::from) else {
        return false;
    };
    let pair = std::env::var(STEP).expect("the pipes' numbers");
    let (go, ready) = pair.split_once(',').expect("two numbers");
    let handed = (go.parse().unwrap(), ready.parse().unwrap());
    let mut step = taken(handed).expect("the ends of two pipes");
    // SAFETY: the starter left both descriptors open in this process for its unit alone, and `taken` holds copies.
    unsafe { handed_closed(handed) };
    if std::env::var_os(STAYS).is_some() {
        println!("the unit closes its pipes and stays");
        drop(step);
        // It ends at last, so a starter that waits for it with no bound reads an exit where a failure is owed.
        std::thread::sleep(WAIT);
        return true;
    }
    let words = [("OWNER", "product"), ("SINCE_TRIM_BYTES", "0")];
    let turned = asked(&|name| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let word = words.iter().find(|(named, _)| *named == short);
        word.map(|(_, word)| (*word).into())
    });
    let turned = turned.expect("the words read").expect("an owner is named");
    let seed = std::env::var(UNIT_SEED).ok().and_then(|seed| seed.parse().ok());
    let seed: u64 = seed.expect("the unit's seed");
    on_processors_of_its_own(seed as usize - 1);
    let (mut ground, mut load) = (ground(), load_drawn(seed));
    let early = std::env::var_os(LEAVES_EARLY).is_some();
    let lives: [&[Ask<'_>]; 2] = [&[Ask::Standing, HITS], &[HITS]];
    for (life, asks) in (1..).zip(lives) {
        let asks = if early { &asks[..1] } else { asks };
        let answers = dir.join(format!("life-{life}"));
        std::fs::create_dir(&answers).unwrap();
        let beside = Beside {
            step: Some(&mut step),
            // No limit of this unit's own ends its wait at a gate: the starter releases no unit ahead of the
            // slowest one's word, and the starter's end closes the gate.
            limit_ns: u64::MAX,
            answers: Some(&answers),
        };
        let lived = lived_beside(&mut ground, (&mut load, asks, beside), None);
        let whole = lived.cut.is_none();
        let tenure = Tenure {
            report: Ok(lived.report),
            phases: lived.phases,
            cut: lived.cut,
        };
        let record = said(&turned, (life, None, BOOT), tenure);
        std::fs::write(dir.join(format!("record-{life}")), record.to_string()).unwrap();
        if !whole || early {
            break;
        }
    }
    true
}

struct Unit {
    dir: PathBuf,
    child: Child,
    go: Option<PipeWriter>,
    said: Receiver<String>,
    /// What the drop's reap gave, for a case that holds how the process ended.
    end: Rc<Cell<Option<std::io::Result<Option<ExitStatus>>>>>,
}

impl Unit {
    fn started(case: &str, root: &Path, at: usize, flag: Option<&str>) -> Self {
        let dir = root.join(format!("unit-{at}"));
        std::fs::create_dir(&dir).unwrap();
        let ((go_in, go), (ready, ready_in)) = (pipe().unwrap(), pipe().unwrap());
        let ends_in = [go_in.as_raw_fd(), ready_in.as_raw_fd()];
        let mut command = Command::new(std::env::current_exe().unwrap());
        let case = format!("{CASES}::{case}");
        command.args(["--exact", &case, "--nocapture", "--test-threads=1"]);
        command.env(UNIT_DIR, &dir).env(UNIT_SEED, (at + 1).to_string());
        command.env(STEP, format!("{},{}", ends_in[0], ends_in[1]));
        // A flag that stands in the starter's own environment turns no unit.
        command.env_remove(LEAVES_EARLY).env_remove(STAYS);
        if let Some(flag) = flag {
            command.env(flag, "1");
        }
        let out = std::fs::File::create(dir.join("out")).unwrap();
        command.stdin(Stdio::null()).stderr(out.try_clone().unwrap());
        let (tell, said) = channel();
        let end = Rc::default();
        // SAFETY: between the fork and the exec the closure calls `fcntl` alone, which is async-signal-safe, on two descriptors that this function holds open across the spawn.
        unsafe {
            command.pre_exec(move || {
                for end in ends_in {
                    if libc::fcntl(end, libc::F_SETFD, 0) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        let mut quiet = spawn_quiet();
        let child = super::binding::spawned(&mut quiet, command.stdout(out)).unwrap();
        // The unit owns its process ahead of the reader's start, so a thread that cannot start leaves no process.
        let unit = Self {
            dir,
            child,
            go: Some(go),
            said,
            end,
        };
        drop(quiet);
        drop((go_in, ready_in));
        std::thread::spawn(move || {
            for line in BufReader::new(ready).lines() {
                if !line.is_ok_and(|line| tell.send(line).is_ok()) {
                    break;
                }
            }
        });
        unit
    }

    fn word(&self) -> Option<String> {
        match self.said.recv_timeout(WAIT) {
            Ok(word) => Some(word),
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => panic!("{}: silent", self.dir.display()),
        }
    }

    fn left(&self) -> String {
        let cut = |life| {
            let read = std::fs::read(self.dir.join(format!("record-{life}"))).ok()?;
            let record: Value = serde_json::from_slice(&read).ok()?;
            Some(format!("life {life} cut: {}", record["cut"]))
        };
        let cuts: Vec<String> = (1..=2).filter_map(cut).collect();
        let out = std::fs::read_to_string(self.dir.join("out"));
        format!("{}: {cuts:?} {}", self.dir.display(), out.unwrap_or_default())
    }

    /// The status of the unit's process, or `None` where it stays past `bound`.
    fn reaped(&mut self, bound: Duration) -> std::io::Result<Option<ExitStatus>> {
        let begun = Instant::now();
        loop {
            let status = self.child.try_wait()?;
            if status.is_some() || begun.elapsed() >= bound {
                return Ok(status);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The exit of the unit's process, which ends inside `bound`. A unit's closed pipes say nothing of its end.
    fn exited(&mut self, bound: Duration) -> ExitStatus {
        let status = self.reaped(bound).unwrap();
        status.unwrap_or_else(|| panic!("the unit's process stays: {}", self.left()))
    }

    fn release(&mut self, word: &str) {
        let go = self.go.as_mut().expect("an open gate");
        if let Err(error) = go.write_all(format!("{word}\n").as_bytes()) {
            let status = self.exited(WAIT);
            panic!("{word}: {error}: the unit ended, {status:?}: {}", self.left());
        }
    }

    fn ended(mut self) -> (ExitStatus, Vec<Value>) {
        self.go = None;
        assert_eq!(self.word(), None, "{}", self.dir.display());
        let status = self.exited(WAIT);
        let lives = (1..=2).map_while(|life| {
            let read = std::fs::read(self.dir.join(format!("record-{life}")));
            read.ok().map(|read| serde_json::from_slice(&read).unwrap())
        });
        (status, lives.collect())
    }
}

/// No unit outlives its starter, also where an assertion of the starter fails. A process that is still at work is
/// ended by a signal, then reaped, and the unit's pipes close behind that, since the close of a pipe can wait on the
/// process that uses it. Where the signal or the reap fails, the drop says so and waits for nothing.
impl Drop for Unit {
    fn drop(&mut self) {
        let end = self.child.kill().and_then(|()| self.reaped(WAIT));
        if !matches!(end, Ok(Some(_))) {
            let dir = self.dir.display();
            let _ = writeln!(std::io::stderr(), "{dir}: the unit's process is not ended: {end:?}");
        }
        self.end.set(Some(end));
    }
}

/// The words of the failure that `run` ends by.
fn failed<T>(run: impl FnOnce() -> T) -> String {
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    let failure = ended.map(drop).expect_err("the run fails");
    *failure.downcast::<String>().unwrap()
}

fn answers_ended_ns(dir: &Path, life: u64, index: usize, phase: &str) -> Vec<u64> {
    let file = dir.join(format!("life-{life}/cell-answers-{index}-{phase}"));
    let rows = std::fs::read(file).unwrap();
    let end = |row: &[u8]| u64::from_le_bytes(row[24..32].try_into().unwrap());
    rows.chunks(ROW).map(end).collect()
}

fn volumes_are_served_together(case: &str, count: usize) {
    let scratch = Scratch::new();
    let mut units: Vec<Unit> = (0..count)
        .map(|at| Unit::started(case, scratch.path(), at, None))
        .collect();
    let mut released = Vec::new();
    for word in WORDS {
        for unit in &units {
            let said = unit.word();
            assert_eq!(said.as_deref(), Some(word), "{}", unit.left());
        }
        released.push(clock().unwrap());
        units.iter_mut().for_each(|unit| unit.release(word));
    }
    let dirs: Vec<PathBuf> = units.iter().map(|unit| unit.dir.clone()).collect();
    let mut ended = 0;
    for (unit, dir) in units.into_iter().zip(&dirs) {
        let (status, lives) = unit.ended();
        let out = || std::fs::read_to_string(dir.join("out")).unwrap();
        assert!(status.success(), "{}: {status}: {}", dir.display(), out());
        let read = |life: &Value| (life["exit"].clone(), life["cut"].clone(), life["start"].clone());
        let stood: Vec<_> = lives.iter().map(read).collect();
        let owed = |start: &str| (0.into(), Value::Null, start.into());
        assert_eq!(stood, [owed("fresh"), owed("warm")], "{lives:?}");
        let phases = lives.iter().flat_map(|life| life["phases"].as_array().unwrap());
        let phases: Vec<&Value> = phases.collect();
        let named: Vec<&str> = phases.iter().filter_map(|phase| phase["phase"].as_str()).collect();
        assert_eq!(named, WORDS);
        for (phase, released) in phases.iter().zip(&released) {
            let begin = phase["begin_ns"].as_u64().unwrap();
            assert!(begin >= *released, "a phase began ahead of its release: {phase}");
        }
        let hits = Value::from(4 * KEYS);
        assert_eq!((&phases[1]["ended"], &phases[2]["ended"]), (&hits, &hits));
        let hits = answers_ended_ns(dir, 1, 2, "hits");
        assert!(hits.iter().all(|end| *end >= released[1] && *end <= released[2]));
        ended += hits.len();
    }
    assert_eq!(ended as u64, count as u64 * 4 * KEYS, "each volume's own hits, once");
}

#[test]
fn two_owners_on_two_volumes_begin_each_phase_behind_one_release_and_end_whole() {
    if !ran_as_a_unit() {
        let case = "two_owners_on_two_volumes_begin_each_phase_behind_one_release_and_end_whole";
        volumes_are_served_together(case, 2);
    }
}

#[test]
fn three_owners_on_three_volumes_begin_each_phase_behind_one_release_and_end_whole() {
    if !ran_as_a_unit() {
        let case = "three_owners_on_three_volumes_begin_each_phase_behind_one_release_and_end_whole";
        volumes_are_served_together(case, 3);
    }
}

#[test]
fn twenty_two_owners_on_as_many_volumes_begin_each_phase_behind_one_release_and_end_whole() {
    if !ran_as_a_unit() {
        let case = "twenty_two_owners_on_as_many_volumes_begin_each_phase_behind_one_release_and_end_whole";
        volumes_are_served_together(case, 22);
    }
}

#[test]
fn an_owner_that_closes_its_pipes_and_stays_fails_its_starter_inside_the_bound_and_is_ended() {
    if ran_as_a_unit() {
        return;
    }
    let case =
        "an_owner_that_closes_its_pipes_and_stays_fails_its_starter_inside_the_bound_and_is_ended";
    let scratch = Scratch::new();
    let mut unit = Unit::started(case, scratch.path(), 0, Some(STAYS));
    assert_eq!(unit.word(), None, "{}", unit.left());
    let end = Rc::clone(&unit.end);
    let told = failed(move || unit.exited(Duration::from_millis(200)));
    for words in [
        "the unit's process stays: ",
        "/unit-0: ",
        "the unit closes its pipes and stays",
    ] {
        assert!(told.contains(words), "no {words:?} in {told}");
    }
    // The unit's own end is an exit, so a drop that waits for it reads no signal here.
    let end = end.take().expect("the failed starter drops its unit");
    let status = end.unwrap().expect("the drop reaps the unit's process");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "the drop ends the process: {status}");
}

#[test]
fn an_owner_that_leaves_ahead_of_a_phase_ends_the_others_by_their_own_clean_stop() {
    if ran_as_a_unit() {
        return;
    }
    let case = "an_owner_that_leaves_ahead_of_a_phase_ends_the_others_by_their_own_clean_stop";
    let scratch = Scratch::new();
    let mut units: Vec<Unit> = (0..3)
        .map(|at| Unit::started(case, scratch.path(), at, (at == 1).then_some(LEAVES_EARLY)))
        .collect();
    for unit in &mut units {
        assert_eq!(unit.word().as_deref(), Some("lay"));
        unit.release("lay");
    }
    let stood: Vec<Option<String>> = units.iter().map(Unit::word).collect();
    assert_eq!(stood, [Some("hits".to_owned()), None, Some("hits".to_owned())]);
    // The unit's process alone held the read end of its gate, so a release behind its end meets a broken pipe.
    units[1].exited(WAIT);
    // Unit 0 ends by its closed gate, which cuts its life. The gate it is given then has no reader either.
    units[0].go = None;
    units[0].exited(WAIT);
    units[0].go = Some(pipe().unwrap().1);
    for (at, cut) in [(1, "null"), (0, r#"\"hits: the gate: step\""#)] {
        let told = failed(|| units[at].release("hits"));
        for words in [
            "hits: Broken pipe",
            "unix_wait_status(0)",
            &format!("/unit-{at}: "),
            &format!("life 1 cut: {cut}"),
            "test result: ok. 1 passed",
        ] {
            assert!(told.contains(words), "no {words:?} in {told}");
        }
    }
    for (at, unit) in units.into_iter().enumerate() {
        let (status, lives) = unit.ended();
        assert!(status.success(), "unit {at}: {status}");
        let [life] = &lives[..] else {
            panic!("unit {at} left {} lives", lives.len());
        };
        assert_eq!(life["closed_cleanly"], true, "unit {at}: {life}");
        let cut = match at {
            1 => Value::Null,
            _ => "hits: the gate: step".into(),
        };
        let exit = i32::from(at != 1);
        assert_eq!((&life["cut"], &life["exit"]), (&cut, &exit.into()), "unit {at}");
    }
}
}
